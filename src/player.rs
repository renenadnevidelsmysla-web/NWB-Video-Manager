use crate::media::*;
use anyhow::{Context, Result, bail};
use eframe::egui;
use std::{
    io::Read,
    path::PathBuf,
    process::{Child, ChildStdout, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

pub(crate) fn shortcuts(ui:&egui::Ui)->bool {
    ui.is_enabled() && !ui.ctx().egui_wants_keyboard_input() &&
        ui.memory(|m| m.is_above_modal_layer(ui.layer_id())) && !egui::Popup::is_any_open(ui.ctx())
}

#[derive(Default)]
struct ProbeCache {
    // Shared only by sessions for the current video. Avoid retrying a failed
    // CUDA setup on every seek (e.g. unsupported codec on older GPUs).
    cuda_failed: AtomicBool,
    entry: Mutex<Option<(PathBuf,u64,std::time::SystemTime,Arc<MediaInfo>)>>,
}
impl ProbeCache {
    fn get(&self,source:&std::path::Path,probe:&std::path::Path,stop:&AtomicBool)->Result<Arc<MediaInfo>>{
        let stamp=source.metadata().ok().and_then(|m|Some((m.len(),m.modified().ok()?)));
        if let Some((size,time))=stamp && let Some((p,n,t,info))=&*self.entry.lock().unwrap()
            && p==source && size==*n && time==*t {return Ok(info.clone());}
        let info=Arc::new(probe_media_interruptible(source,probe,Some(stop))?);
        if let Some((size,time))=stamp && !stop.load(Ordering::Acquire){
            self.cuda_failed.store(false, Ordering::Relaxed);
            *self.entry.lock().unwrap()=Some((source.to_owned(),size,time,info.clone()));
        }
        Ok(info)
    }
}

#[derive(Default)]
struct Display {
    summary:Arc<String>,
    source_fps:f64,
    jump: Option<f64>,
    chapters:Arc<Vec<(f64,String)>>,
    duration: f64,
    position: f64,
    audio: bool,
    status: String,
    frame: Option<egui::ColorImage>,
    finished: bool,
}

// A single replaceable frame keeps memory bounded if the UI stalls.
#[derive(Default)]
struct Session {
    repaint: Option<egui::Context>,
    target: Option<(u32,u32)>,
    #[cfg(test)]
    decoded: std::sync::atomic::AtomicUsize,
    probe:Arc<ProbeCache>,
    audition:Vec<crate::audio::Track>,
    fx:crate::studio::Fx,
    skips: Mutex<Vec<crate::edit::Span>>,
    volume: AtomicU8,
    display: Mutex<Display>,
    stop: AtomicBool,
    children: Mutex<Vec<Child>>,
}
impl Session {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }
    fn pipe(&self, cmd: &mut Command) -> Result<ChildStdout> {
        let mut list = self.children.lock().unwrap();
        if self.stopped() {
            bail!("Остановлено")
        }
        let mut child = cmd
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?;
        crate::performance::child(&child);
        let output = child.stdout.take().unwrap();
        if self.stopped() {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Остановлено");
        }
        list.push(child);
        Ok(output)
    }
    fn kill(&self) {
        for mut c in self.children.lock().unwrap().drain(..) {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
    fn cancel(&self) {
        self.stop.store(true, Ordering::Release);
        // The decoder thread reaps processes. Never wait for a driver to
        // tear down a CUDA context on the UI thread during a seek.
        if let Ok(mut children) = self.children.try_lock() {
            for c in children.iter_mut() { let _ = c.kill(); }
        }
    }
}

struct Sound {
    _stream: rodio::OutputStream,
    sink: rodio::Sink,
    pipe: ChildStdout,
}
fn audio_command(cmd:&mut Command, path:&std::path::Path, tracks:&[crate::audio::Track],start:f64,speed:f64){
    cmd.args(["-nostdin","-v","error"]);
    let tempo=if speed==1.{String::new()}else{format!(",atempo={speed}")};
    if tracks.is_empty(){
        cmd.args(["-ss",&format!("{start:.9}"),"-i"]).arg(path)
            .args(["-map","0:a:0","-af",&format!("aresample=48000:async=1:first_pts=0{tempo}")]);
    }else{
        let mut graph=Vec::new();
        let mut pads=String::new();
        for (i,t) in tracks.iter().enumerate(){
            let (seek,delay)=t.timing(start);
            cmd.args(["-ss",&format!("{seek:.9}"),"-vn","-i"]).arg(t.file.as_deref().unwrap_or(path));
            let lag=if delay>0{format!(",adelay={}:all=1",(delay as f64/speed).round() as i64)}else{String::new()};
            graph.push(format!("[{i}:a:{}]{}aresample=48000:async=1:first_pts=0,aformat=sample_fmts=fltp:channel_layouts=stereo{tempo}{lag}[p{i}]",t.number,t.filters(0)));
            pads+=&format!("[p{i}]");
        }
        let output=if tracks.len()>1{
            graph.push(format!("{pads}amix=inputs={}:duration=longest:normalize=0,alimiter=limit=0.98:level=0:latency=1[mixed]",tracks.len()));
            "[mixed]"
        }else{"[p0]"};
        cmd.args(["-filter_complex",&graph.join(";"),"-map",output]);
    }
    cmd.args(["-vn","-ac","2","-ar","48000","-c:a","pcm_s16le","-f","s16le","pipe:1"]);
}

impl Sound {
    fn open(session: &Session, cmd: &mut Command) -> Result<Self> {
        let (stream, handle) = rodio::OutputStream::try_default()?;
        let sink = rodio::Sink::try_new(&handle)?;
        let pipe = session.pipe(cmd)?;
        Ok(Self {
            _stream: stream,
            sink,
            pipe,
        })
    }
    // 20 ms of stereo PCM, independent of the video frame rate.
    fn next(&mut self, session: &Session) -> bool {
        let mut bytes = [0u8; 3840];
        let mut used = 0;
        while used < bytes.len() {
            match self.pipe.read(&mut bytes[used..]) {
                Ok(0) | Err(_) => break,
                Ok(n) => used += n,
            }
        }
        if used < 4 {
            return false;
        }
        while self.sink.len() >= 3 && !session.stopped() {
            thread::sleep(Duration::from_millis(3));
        }
        let data: Vec<i16> = bytes[..used / 4 * 4]
            .chunks_exact(2)
            .map(|p| i16::from_le_bytes([p[0], p[1]]))
            .collect();
        self.sink
            .set_volume(session.volume.load(Ordering::Relaxed) as f32 / 100.);
        self.sink
            .append(rodio::buffer::SamplesBuffer::new(2, 48000, data));
        true
    }
}

#[derive(Clone)]
pub struct Reference {
    pub source: PathBuf,
    pub start: f64,
    pub rotation: String,
    pub manual: bool,
    pub fps: f64,
}
// Feed PCM on its own sample clock. A short lead absorbs scheduling jitter
// without making fractional frame rates accumulate audio drift.
fn pace(s: &Session, clock: Instant, due: Duration, sound: &mut Option<Sound>,
        fed: &mut Duration, audio_error: &mut bool) {
    let block = Duration::from_millis(20);
    while !s.stopped() {
        let now = clock.elapsed();
        if let Some(a) = sound.as_mut() {
            if *fed <= now.min(due) + block {
                if a.next(s) {
                    *fed += block;
                } else {
                    *audio_error = fed.is_zero();
                    *sound = None;
                }
                continue;
            }
        }
        if now >= due { break; }
        thread::sleep((due - now).min(block));
    }
}

fn preview_bounds(width: f32, height: f32, scale: f32) -> (u32,u32) {
    let bound = |v: f32, max: u32| ((v * scale).ceil() as u32).clamp(2, max) & !1;
    (bound(width,960), bound(height,540))
}

fn decode(
    s: &Session,
    path: PathBuf,
    mut start: f64,
    audible: bool,
    still: bool,
    overlay: Option<crate::subtitles::Overlay>,
    reference: Option<Reference>,
) -> Result<()> {
    let exe = find_ffmpeg().context(crate::settings::text("Нет FFmpeg"))?;
    let probe = find_ffprobe(Some(&exe)).context(crate::settings::text("Нет ffprobe"))?;
    let info=s.probe.get(&path,&probe,&s.stop)?;
    let fx=&s.fx;
    let fps = if info.fps.is_finite() && info.fps > 0. { info.fps } else { 30. };
    let rate = rate_arg(fps);
    let (tw, th) = s.target.unwrap_or((960,540));
    let (w, h) = if *fx!=Default::default(){
        let (a,b)=fx.geometry(&info);let k=(tw as f64/a).min(th as f64/b);
        (((a*k/2.).round() as u32).max(1)*2,((b*k/2.).round()as u32).max(1)*2)
    }else if reference.is_some() {
        fit_dimensions(&info, 1920, 1080)
    } else {
        fit_dimensions(&info, tw, th)
    };
    let (render_w, render_h) = if let Some((_, _, mode, short)) = &overlay {
        let canvas = crate::models::Preset {
            resolution_mode: mode.clone(),
            width: *short,
            height: *short,
            ..Default::default()
        };
        let (rw, rh, _) = selected_output_params(&canvas, &info);
        (rw, rh)
    } else {
        (w, h)
    };
    let duration = info.video_duration;
    {
        let mut d = s.display.lock().unwrap();
        d.summary=Arc::new(format!("{} × {}   ·   {:.2} fps   ·   {}   ·   {}",info.width,info.height,info.fps,info.video_codec.to_uppercase(),info.pix_fmt));
        d.chapters=Arc::new(info.chapters.clone());d.source_fps=info.fps;d.duration = duration;
        d.audio = info.has_audio()||!s.audition.is_empty();
    }
    let temp = if overlay.is_some() {
        Some(tempfile::tempdir()?)
    } else {
        None
    };
    let mut sound = None;
    let mut audio_error = false;
    for gpu in [true, false] {
        if s.stopped() {
            return Ok(());
        }
        if gpu && (s.probe.cuda_failed.load(Ordering::Relaxed) || !fx.filters(&info).is_empty()
            || reference.is_some() || !cuda_scale_eligible(&info)) {
            continue;
        }
        let input = |cuda: bool| {
            let mut cmd = hidden_command(&exe);
            cmd.args(["-nostdin", "-v", "error", "-ss"])
                .arg(format!("{start:.6}"));
            if cuda {
                cmd.args(["-hwaccel", "cuda", "-hwaccel_output_format", "cuda"]);
            }
            if info.legacy_rotation {
                cmd.arg("-noautorotate");
            }
            cmd.arg("-i").arg(&path);
            cmd
        };
        let filter = if gpu {
            let fmt = if matches!(info.pix_fmt.as_str(), "yuv420p10le" | "p010le") {
                "p010le"
            } else {
                "nv12"
            };
            format!(
                "scale_cuda={render_w}:{render_h}:format={fmt}:interp_algo=bilinear,hwdownload,format={fmt},setsar=1"
            )
        } else {
            format!(
                "{}{}scale={render_w}:{render_h}:flags=bilinear,setsar=1",
                info.legacy_rotation_filter(), fx.filters(&info)
            )
        };
        // Rawvideo carries no timestamps. Normalize VFR to the source mean
        // cadence, keeping NTSC fractions. Speed is handled by the player clock.
        let filter = if still { filter } else {
            format!("{filter},fps={rate}:round=near")
        };
        let filter = if let (Some((track, style, _, _)), Some(dir)) = (&overlay, &temp) {
            let mut layers=Vec::new();
            for (i,t) in track.iter().enumerate(){
                let folder=dir.path().join(i.to_string());
                std::fs::create_dir_all(&folder)?;
                layers.push(t.filter(&folder,style,info.video_duration,start)?);
            }
            let sub=layers.join(",");
            format!("{filter},settb=AVTB,{sub},scale={w}:{h}:flags=bilinear,setsar=1")
        } else {
            filter
        };
        let mut cmd = if reference.is_some() {
            let mut c = hidden_command(&exe);
            c.args(["-nostdin", "-v", "error", "-i"]).arg(&path);
            c
        } else {
            input(gpu)
        };
        let mut w = w;
        if let Some(r) = &reference {
            cmd.arg("-ss").arg(format!("{:.9}", r.start));
            if r.manual {
                cmd.arg("-noautorotate");
            }
            cmd.arg("-i").arg(&r.source);
            let graph = format!(
                "[1:V:0]setpts=PTS-STARTPTS,{}scale={w}:{h}:flags=lanczos,setsar=1,fps={},trim=start={start:.9},setpts=PTS-STARTPTS,fps={rate}:round=near,format=rgb24[a];[0:V:0]setpts=PTS-STARTPTS,trim=start={start:.9},setpts=PTS-STARTPTS,scale={w}:{h}:flags=lanczos,setsar=1,fps={rate}:round=near,format=rgb24[b];[a][b]hstack=shortest=1[out]",
                r.rotation, r.fps
            );
            cmd.args(["-filter_complex", &graph, "-map", "[out]", "-an"]);
            w *= 2;
        } else {
            cmd.args(["-map", "0:V:0", "-an", "-vf", &filter]);
        }
        if still { cmd.args(["-frames:v", "1"]); }
        let mut pipe = s.pipe(cmd.args([
            "-fps_mode", "passthrough",
            "-pix_fmt",
            "rgb24",
            "-threads:v",
            "1",
            "-c:v",
            "rawvideo",
            "-f",
            "rawvideo",
            "pipe:1",
        ]))?;
        let mut pixels = vec![0; w as usize * h as usize * 3];
        let mut count = 0u64;
        let mut clock = Instant::now();
        let mut fed = Duration::ZERO;
        let mut last_presented = Duration::ZERO;
        let step = 1. / (fps * fx.speed.clamp(0.5, 2.));
        while pipe.read_exact(&mut pixels).is_ok() {
            if s.stopped() {
                return Ok(());
            }
            if !still {
                let t = start + count as f64 / fps;
                let jump = s
                    .skips
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|&&(a, b)| a <= t && t < b)
                    .map(|p| p.1);
                if let Some(target) = jump {
                    s.display.lock().unwrap().jump = Some(target);
                    return Ok(());
                }
            }
            if count == 0 && audible && (info.has_audio()||!s.audition.is_empty()) && !still {
                let mut cmd=hidden_command(&exe);
                audio_command(&mut cmd,&path,&s.audition,start,s.fx.speed);
                sound = Sound::open(s, &mut cmd).ok();
                audio_error = sound.is_none();
            }
            #[cfg(test)]
            s.decoded.fetch_add(1, Ordering::Relaxed);
            if count == 0 {
                // Initial audio pipe startup can take longer than a frame.
                pace(s, Instant::now(), Duration::ZERO, &mut sound, &mut fed, &mut audio_error);
                clock = Instant::now();
            }
            let elapsed = Duration::from_secs_f64(count as f64 * step);
            let position = start + count as f64 / fps;
            count += 1;
            // Do not spend CPU time expanding stale RGB frames when behind.
            // Still publish regularly under sustained overload.
            // Recover from a long stall (driver startup, suspend or slow IO)
            // without treating the entire rest of the video as late.
            if clock.elapsed() > elapsed + Duration::from_millis(150) {
                clock = Instant::now() - elapsed;
                last_presented = Duration::ZERO;
            }
            let now = clock.elapsed();
            if !still && count > 1 && now > elapsed + Duration::from_secs_f64(step)
                && now.saturating_sub(last_presented) < Duration::from_millis(50)
                && position + 1. / fps < duration {
                pace(s, clock, elapsed, &mut sound, &mut fed, &mut audio_error);
                continue;
            }
            let frame = egui::ColorImage::from_rgb([w as usize, h as usize], &pixels);
            pace(s, clock, elapsed, &mut sound, &mut fed, &mut audio_error);
            if s.stopped() { return Ok(()); }
            last_presented = clock.elapsed();
            let mut d = s.display.lock().unwrap();
            d.frame = Some(frame);
            d.position = position;
            d.status.clear();
            if audio_error {
                d.status.push_str(crate::settings::text("Звук недоступен"));
            }
            drop(d);
            if let Some(ctx) = &s.repaint { ctx.request_repaint(); }
            if still {
                return Ok(());
            }
        }
        if s.stopped() {
            return Ok(());
        }
        let next = start + count as f64 / fps;
        if count > 0 && (!gpu || next + 0.12 >= duration) {
            let end = Duration::from_secs_f64(count as f64 * step);
            pace(s, clock, end, &mut sound, &mut fed, &mut audio_error);
            if let Some(a) = sound.as_ref() {
                while !a.sink.empty() && !s.stopped() {
                    thread::sleep(Duration::from_millis(4));
                }
            }
            if duration > 0. && next + 0.12 >= duration {
                s.display.lock().unwrap().position = duration;
            }
            return Ok(());
        }
        if gpu && count == 0 && !s.stopped() && start + 0.12 < duration {
            s.probe.cuda_failed.store(true, Ordering::Relaxed);
        }
        s.kill();
        sound = None;
        start = next;
    }
    bail!(crate::settings::text("Нет кадров. Проверьте файл и комплект FFmpeg 4.4"))
}

#[derive(Default)]
pub struct Player {
    repaint: Option<egui::Context>,
    target: Option<(u32,u32)>,
    probe:Arc<ProbeCache>,
    summary:Arc<String>,
    audition:Vec<crate::audio::Track>,
    fx:crate::studio::Fx,
    pub source_fps:f64,
    pub reference: Option<Reference>,
    pub zoom: f32,
    pub split: Option<f32>,
    pub pan: [f32; 2],
    skips: Vec<crate::edit::Span>,
    overlay: Option<crate::subtitles::Overlay>,
    source: Option<PathBuf>,
    session: Option<Arc<Session>>,
    texture: Option<egui::TextureHandle>,
    playing: bool,
    volume: Option<u8>,
    audible: bool,
    audio: bool,
    chapters:Arc<Vec<(f64,String)>>,
    duration: f64,
    pos: f64,
    drag: Option<f64>,
    status: String,
}
impl Drop for Player {
    fn drop(&mut self) {
        self.stop();
    }
}
fn time(t: f64) -> String {
    let t = t as u64;
    format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
}
impl Player {
    fn stop(&mut self) {
        if let Some(s) = self.session.take() {
            s.cancel();
        }
    }
    pub fn running(&self)->bool { self.playing }
    pub fn advance_window(&mut self){
        self.pause();
        self.pos=0.;
        self.drag=None;
        self.playing=true;
    }
    pub fn pause(&mut self) {
        self.stop();
        self.playing = false;
    }
    pub fn audition(&mut self,track:Vec<crate::audio::Track>,play:bool){
        if self.audition!=track||play{
            self.audition=track;
            if play{self.playing=true;self.audible=true;if self.pos>=self.duration{self.pos=0.;}}
            if self.playing{self.start();}
        }
    }
    pub fn effects(&mut self,mut fx:crate::studio::Fx){
        fx.join.clear();
        if self.fx!=fx{
            self.fx=fx;
            if self.source.is_some() && self.pos<self.duration{self.start();}
        }
    }
    pub fn set_skips(&mut self, spans: &[crate::edit::Span]) {
        if self.skips != spans {
            self.skips = spans.to_vec();
            if let Some(session) = &self.session {
                *session.skips.lock().unwrap() = self.skips.clone();
            }
        }
    }
    pub fn cursor(&self) -> (f64, f64) {
        (
            self.drag.unwrap_or(self.pos).min(self.duration),
            self.duration,
        )
    }
    pub fn jump(&mut self, t: f64) {
        self.drag = None;
        self.pos = t.clamp(0., self.duration);
        if self.pos >= self.duration {
            self.pause();
            self.texture = None;
            self.status = crate::settings::text("Конец видео").into();
        } else {
            self.start();
        }
    }
    pub fn skip_to(&mut self, t: f64) {
        if self.playing && self.drag.is_none() {
            self.jump(t);
        }
    }
    fn start(&mut self) {
        self.stop();
        let Some(path) = self.source.clone() else {
            return;
        };
        let s = Arc::new(Session{repaint:self.repaint.clone(),target:self.target,probe:self.probe.clone(),audition:self.audition.clone(),fx:self.fx.clone(),..Default::default()});
        s.volume
            .store(self.volume.unwrap_or(100), Ordering::Relaxed);
        *s.skips.lock().unwrap() = self.skips.clone();
        self.session = Some(s.clone());
        let (pos, audible, still) = (self.pos, self.audible, !self.playing);
        let overlay = self.overlay.clone();
        let reference = self.reference.clone();
        self.status = crate::settings::text("Загрузка…").into();
        thread::spawn(move || {
            let result = decode(&s, path, pos, audible, still, overlay, reference);
            s.kill();
            let mut d = s.display.lock().unwrap();
            if let Err(e) = result {
                d.status = e.to_string();
            }
            d.finished = true;
            drop(d);
            if let Some(ctx) = &s.repaint { ctx.request_repaint(); }
        });
    }
    pub fn show(&mut self, ui: &mut egui::Ui, path: Option<&PathBuf>, width: f32) {
        self.show_track(ui, path, width, None);
    }
    pub fn show_track(
        &mut self,
        ui: &mut egui::Ui,
        path: Option<&PathBuf>,
        width: f32,
        overlay: Option<crate::subtitles::Overlay>,
    ) {
        self.render_player(ui,path,width,width*9./16.,overlay);
    }
    pub fn show_audio_inline(&mut self,ui:&mut egui::Ui,path:&PathBuf){
        let w=ui.available_width().min(760.);
        self.render_player(ui,Some(path),w,w*9./16.,None);
    }
    pub fn show_audio(&mut self,ui:&mut egui::Ui,path:&PathBuf){
        let (width,height)=audio_bounds(ui.available_width(),ui.available_height());
        egui::ScrollArea::vertical().id_salt("audio_player_controls").auto_shrink([false,true]).show(ui,|ui|{
            ui.set_width(width);
            self.render_player(ui,Some(path),width,height,None);
        });
    }
    fn render_player(&mut self,ui:&mut egui::Ui,path:Option<&PathBuf>,width:f32,height:f32,overlay:Option<crate::subtitles::Overlay>){
        let target = Some(preview_bounds(width, height, ui.ctx().pixels_per_point()));
        self.target = target;
        if self.repaint.is_none() { self.repaint = Some(ui.ctx().clone()); }
        if self.source.as_ref() != path {
            let volume = self.volume;
            let audition=self.audition.clone();let fx=self.fx.clone();let skips = std::mem::take(&mut self.skips);
            let reference = self.reference.take();
            let view = (self.split, self.zoom, self.pan);
            let resume = reference.is_some() && self.source.is_some();
            let state = (self.pos, self.playing, self.audible);
            *self = Self::default();
            self.target = target;
            self.repaint = Some(ui.ctx().clone());
            self.reference = reference;
            (self.split, self.zoom, self.pan) = view;
            self.audition=audition;self.fx=fx;self.skips = skips;
            self.volume = volume;
            self.overlay = overlay;
            self.source = path.cloned();
            self.playing = path.is_some();
            if resume {
                (self.pos, self.playing, self.audible) = state;
            }
            self.start();
        } else if self.overlay != overlay && !ui.ctx().input(|i| i.pointer.primary_down()) {
            self.overlay = overlay;
            self.texture = None;
            if self.pos >= self.duration {
                self.pos = 0.;
            }
            self.start();
        }
        if let Some(s) = self.session.clone() {
            let mut d = s.display.lock().unwrap();
            if d.duration > 0. {
                self.summary=d.summary.clone();
                self.chapters=d.chapters.clone();self.duration = d.duration;self.source_fps=d.source_fps;
            }
            self.audio = d.audio;
            if d.frame.is_some() || !d.status.is_empty() {
                self.status = d.status.clone();
            }
            if let Some(frame) = d.frame.take() {
                if let Some(t) = &mut self.texture {
                    t.set(frame, egui::TextureOptions::LINEAR);
                } else {
                    self.texture = Some(ui.ctx().load_texture(
                        "player",
                        frame,
                        egui::TextureOptions::LINEAR,
                    ));
                }
                self.pos = d.position;
            }
            if let Some(t) = d.jump.take() {
                drop(d);
                self.jump(t);
                ui.ctx().request_repaint();
            } else if d.finished {
                self.playing = false;
                self.session = None;
                if self.duration > 0. && d.position >= self.duration {
                    self.pos = self.duration;
                }
            }
        }

        let (r, response) = ui.allocate_exact_size(
            egui::vec2(width,height),
            if self.reference.is_some() {
                egui::Sense::click_and_drag()
            } else {
                egui::Sense::click()
            },
        );
        ui.painter().rect_filled(r, 5., egui::Color32::BLACK);
        if let Some(t) = &self.texture {
            if self.reference.is_some() {
                let size = t.resolution_vec2() * egui::vec2(0.5, 1.);
                let fit = size * (width / size.x).min(r.height() / size.y);
                let rect = egui::Rect::from_center_size(r.center(), fit);
                if let Some(p) = response.interact_pointer_pos() {
                    self.split = Some(((p.x - rect.left()) / fit.x).clamp(0., 1.));
                }
                let x = rect.left() + fit.x * self.split.unwrap_or(0.5);
                let z = 1. / self.zoom.max(1.);
                let u = (1. - z) * (self.pan[0] + 1.) * 0.25;
                let v = (1. - z) * (self.pan[1] + 1.) * 0.5;
                for i in [0, 1] {
                    let mut clip = rect;
                    if i == 0 {
                        clip.max.x = x
                    } else {
                        clip.min.x = x
                    }
                    let uv = egui::Rect::from_min_size(
                        egui::pos2(u + i as f32 * 0.5, v),
                        egui::vec2(z * 0.5, z),
                    );
                    ui.painter()
                        .with_clip_rect(clip)
                        .image(t.id(), rect, uv, egui::Color32::WHITE);
                }
                ui.painter()
                    .vline(x, rect.y_range(), (2., egui::Color32::WHITE));
            } else {
                let size = t.resolution_vec2();
                let fit = size * (width / size.x).min(r.height() / size.y);
                ui.painter().image(
                    t.id(),
                    egui::Rect::from_center_size(r.center(), fit),
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                    egui::Color32::WHITE,
                );
            }
        } else {
            ui.painter().text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                if path.is_none() {
                    crate::settings::text("Добавьте видео")
                } else {
                    "NWB VIDEO"
                },
                egui::FontId::proportional(17.*crate::settings::font_scale(ui)),
                egui::Color32::GRAY,
            );
        }
        let keys=shortcuts(ui) && path.is_some() && self.duration>0. && self.drag.is_none();
        let ctx=ui.ctx().clone();
        let pressed=|key| keys && ctx.input_mut(|i|i.consume_key(egui::Modifiers::NONE,key));
        if keys {
            for (key,step) in [(egui::Key::ArrowLeft,-5.),(egui::Key::ArrowRight,5.)]{
                if pressed(key){self.jump(self.pos+step);}
            }
            for (key,step) in [(egui::Key::Comma,-1.),(egui::Key::Period,1.)]{
                if pressed(key){
                    let fps=self.source_fps.max(1.);
                    self.pause();
                    self.jump(((self.pos*fps).round()+step)/fps);
                }
            }
        }
        let mut seek = self.drag.unwrap_or(self.pos);
        ui.scope(|ui| {
            ui.spacing_mut().slider_width = width;
            let bar = ui.add_enabled(
                self.duration > 0.,
                egui::Slider::new(&mut seek, 0.0..=self.duration.max(0.001)).show_value(false),
            );
            for (start,_) in self.chapters.iter(){
                let x=bar.rect.left()+bar.rect.width()*(*start/self.duration.max(0.001)).clamp(0.,1.) as f32;
                ui.painter().vline(x,bar.rect.bottom()-5.0..=bar.rect.bottom(),egui::Stroke::new(2.,crate::palette::ink()));
            }
            if self.duration>0. && bar.hovered() && let Some(p)=bar.hover_pos(){
                let t=((p.x-bar.rect.left())/bar.rect.width()).clamp(0.,1.) as f64*self.duration;
                let title=self.chapters.iter().rev().find(|(start,_)|*start<=t).map_or("",|(_,title)|title.as_str());
                bar.clone().on_hover_text(format!("{}  {title}",crate::edit::stamp(t)));
            }
            if bar.changed() {
                self.drag = Some(seek);
            }
            if !bar.dragged()
                && let Some(target) = self.drag.take()
            {
                self.jump(target);
            }
        });
        ui.horizontal_wrapped(|ui| {
            if path.is_some()
                && (ui
                    .button(if self.playing {
                        crate::settings::text("Пауза")
                    } else {
                        crate::settings::text("Играть")
                    })
                    .clicked()
                    || pressed(egui::Key::Space) || (self.reference.is_none() && response.clicked()))
            {
                if self.playing {
                    self.pause();
                } else {
                    if self.pos >= self.duration {
                        self.pos = 0.;
                    }
                    self.playing = true;
                    self.start();
                }
            }
            if ui
                .add_enabled(
                    self.audio,
                    egui::Button::new(if self.audible {
                        crate::settings::text("Выкл. звук")
                    } else {
                        crate::settings::text("Вкл. звук")
                    }),
                )
                .clicked() || (self.audio && pressed(egui::Key::M))
            {
                self.audible = !self.audible;
                if self.playing {
                    self.start();
                }
            }
            ui.monospace(format!("{} / {}", time(seek), time(self.duration))).on_hover_text(crate::settings::pick(
                "Пробел — пауза · ← → — 5 с · , . — кадр · M — звук",
                "Space — play / pause · ← → — 5 s · , . — step · M — mute"));

            if !self.chapters.is_empty(){
                let mut target=None;
                ui.menu_button(crate::settings::pick("Главы","Chapters"),|ui|{
                    egui::ScrollArea::vertical().max_height(250.).show(ui,|ui|{
                        let current=self.chapters.partition_point(|(start,_)|*start<=seek);
                        for (i,(start,title)) in self.chapters.iter().enumerate(){
                            if ui.selectable_label(current==i+1,format!("{}  {}. {}",time(*start),i+1,title)).clicked(){
                                target=Some(*start);ui.close();
                            }
                        }
                    });
                });
                if let Some(t)=target{self.jump(t);}
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(crate::settings::text("Громкость"));
            ui.spacing_mut().slider_width = (width - 160.).clamp(110., 265.);
            let volume = self.volume.get_or_insert(100);
            if ui
                .add(egui::Slider::new(volume, 0..=100).suffix("%"))
                .changed()
            {
                if let Some(s) = &self.session {
                    s.volume.store(*volume, Ordering::Relaxed);
                }
            }
        });
        if !self.summary.is_empty() && self.reference.is_none(){
            ui.add(egui::Label::new(egui::RichText::new(self.summary.as_str()).small().color(crate::palette::current().accent)).truncate()).on_hover_text(self.summary.as_str());
        }
        if !self.status.is_empty() {
            ui.weak(&self.status);
        }
    }
}

#[test]
#[ignore = "requires FFmpeg and ffprobe"]
fn player_smoke() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("портрет.mp4");
    let status = hidden_command(find_ffmpeg().unwrap())
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=180x320:rate=25",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-t",
            "0.8",
            "-c:v",
            "mpeg4",
            "-c:a",
            "aac",
        ])
        .arg(&path)
        .status()?;
    assert!(status.success());
    for still in [true, false] {
        let session = Session::default();
        let result = decode(&session, path.clone(), 0.32, false, still, None, None);
        session.kill();
        result?;
        let d = session.display.lock().unwrap();
        assert_eq!(d.frame.as_ref().unwrap().resolution(), [304, 540]);
        assert!(d.audio);
        assert!((d.position - if still { 0.32 } else { 0.8 }).abs() < 0.05);
        eprintln!("{} @ {}", d.status, d.position);
    }
    let skip = Session::default();
    skip.skips.lock().unwrap().push((0.08, 0.44));
    let run = decode(&skip, path.clone(), 0., false, false, None, None);
    skip.kill();
    run?;
    assert_eq!(skip.display.lock().unwrap().jump, Some(0.44));
    let sub = dir.path().join("preview.srt");
    std::fs::write(&sub, "1\n00:00:00,280 --> 00:00:00,640\nTEST\n")?;
    let track = crate::subtitles::Track::load(&sub)?;
    let preview = |pos, enabled: bool| -> Result<_> {
        let session = Session::default();
        let mut reference = track.clone();
        if !enabled {
            Arc::make_mut(&mut reference).text = "1\n00:00:00,120 --> 00:00:00,180\nTEST\n".into();
        }
        let overlay = Some((vec![reference], Default::default(), "source".into(), 180));
        let result = decode(&session, path.clone(), pos, false, true, overlay, None);
        session.kill();
        result?;
        let image = session.display.lock().unwrap().frame.take().unwrap();
        Ok(image.pixels().to_vec())
    };
    for (pos, visible) in [(0.04, false), (0.4, true), (0.72, false)] {
        assert_eq!(preview(pos, true)? != preview(pos, false)?, visible);
    }
    Ok(())
}

#[test]
#[ignore = "requires FFmpeg and ffprobe"]
fn compare_smoke() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("проба.mp4");
    let sample = dir.path().join("sample.mp4");
    assert!(
        hidden_command(find_ffmpeg().unwrap())
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=25",
                "-t",
                "6",
                "-c:v",
                "mpeg4",
                "-q:v",
                "2"
            ])
            .arg(&src)
            .status()?
            .success()
    );
    let p = crate::models::Preset {
        codec: "mpeg4".into(),
        preview_enabled: false,
        ..Default::default()
    };
    let (reference, bytes, saving) =
        crate::media::compare_clip(&src, &p, 0.6, 5., &sample, &AtomicBool::new(false))?;
    assert!(bytes > 0 && saving.is_finite());
    for pos in [0., 1.24, 4.6] {
        let s = Session::default();
        let result = decode(
            &s,
            sample.clone(),
            pos,
            false,
            true,
            None,
            Some(reference.clone()),
        );
        s.kill();
        result?;
        let d = s.display.lock().unwrap();
        let frame = d.frame.as_ref().unwrap();
        let [w, h] = frame.resolution();
        assert_eq!(w * 9, h * 32);
        let mut diff = 0usize;
        for row in frame.pixels().chunks_exact(w) {
            for (a, b) in row.iter().zip(&row[w / 2..]) {
                diff += a.r().abs_diff(b.r()) as usize;
            }
        }
        assert!(diff * 2 / (w * h) < 8);
    }
    Ok(())
}

fn audio_bounds(available:f32, height:f32)->(f32,f32){
    let width=available.min(760.).min((height-118.).max(90.)*16./9.);
    (width,width*9./16.)
}
#[test]
fn audio_seek_reaches_right_edge(){
    use egui::{Event,Modifiers,PointerButton,RawInput,Shape};
    for (window,h) in [(960.,420.),(2000.,810.)]{
        let (w,video_h)=audio_bounds(window,h);
        assert!(w<=760. && w<window && (w/video_h-16./9.).abs()<0.001);
        let ctx=egui::Context::default();
        let mut player=Player::default();
        player.duration=100.;
        let mut draw=|events:Vec<Event>|{
            let mut out=ctx.run_ui(RawInput{
                screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(window,h))),
                events,..Default::default()
            },|ui|player.render_player(ui,None,w,video_h,None));out.textures_delta.clear();out
        };
        let _=draw(vec![]);let frame=draw(vec![]);
        let rail=frame.shapes.iter().find_map(|s|match &s.shape{
            Shape::Rect(r) if r.rect.width()>w*0.9 && r.rect.height()<25. && r.rect.top()>video_h=>Some(r.rect),
            _=>None
        }).expect("full-width seek bar");
        let pos=egui::pos2(rail.right()-18.,rail.center().y);
        for pressed in [true,false]{
            let _=draw(vec![Event::PointerMoved(pos),Event::PointerButton{pos,button:PointerButton::Primary,pressed,modifiers:Modifiers::default()}]);
        }
        assert!(player.pos>95.,"{} at {w}",player.pos);
    }
}

#[test]
#[ignore]
fn preview_tracks_and_limiter() {
    use crate::audio::{Track,probe};
    let temp=tempfile::tempdir().unwrap();
    let path=temp.path().join("two.mka");
    let exe=find_ffmpeg().unwrap();
    assert!(hidden_command(&exe).args(["-v","error","-f","lavfi","-i","sine=frequency=440:duration=2","-f","lavfi","-i","sine=frequency=880:duration=2","-map","0:a","-map","1:a","-c:a","aac"]).arg(&path).status().unwrap().success());
    let mut tracks=probe(&path,false).unwrap();
    let render=|rows:&[Track]|{
        let mut cmd=hidden_command(&exe);
        audio_command(&mut cmd,&path,rows,0.25,1.);
        let out=cmd.output().unwrap();
        assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));
        assert!(out.stdout.len()>48000*4);
        out.stdout.chunks_exact(4).map(|p|i16::from_le_bytes([p[0],p[1]]) as f64/32768.).collect::<Vec<_>>()
    };
    let tone=|v:&[f64],hz:f64|{
        let phase=std::f64::consts::TAU*hz/48000.;
        let mut a=0.;let mut b=0.;
        for(i,x)in v[12000..36000].iter().enumerate(){
            a+=x*(phase*i as f64).cos(); b+=x*(phase*i as f64).sin();
        }
        a.hypot(b)/12000.
    };
    let main=render(&[]);
    assert!(tone(&main,440.)>0.04 && tone(&main,880.)<0.001);
    let mix=render(&tracks);
    assert!(tone(&mix,440.)>0.04 && tone(&mix,880.)>0.04);
    tracks[1].gain=20.;
    tracks[1].ceiling_db=Some(-12);
    let limited=render(&tracks[1..]);
    let peak=limited.iter().map(|x|x.abs()).fold(0.,f64::max);
    assert!(peak>0.1 && peak<0.253,"{peak}");
    tracks[1].noise_db=Some(12);
    tracks[1].delay=500;
    tracks[1].file=Some(path.clone());
    let edited=render(&tracks);
    assert!(tone(&edited,440.)>0.04);
}

#[test]
fn audio_scroll_from_bottom_keeps_preview_fixed(){
    use egui::{Event,RawInput,Shape};
    for width in [700.,900.,1280.,2048.]{
        let ctx=egui::Context::default();
        let path=PathBuf::from("layout.mp4");
        let mut p=Player::default();
        p.source=Some(path.clone());
        let mut draw=|events|{
            let mut first=0.;
            let mut out=ctx.run_ui(RawInput{
                screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(width,650.))),
                events,..Default::default()
            },|ui|{
                crate::audio::layout(ui,&mut p,|ui,_|{
                    first=ui.cursor().top();
                    for i in 0..50 {ui.label(format!("Дорожка {i}"));ui.add_space(28.);}
                    path.clone()
                });
            });
            out.textures_delta.clear();
            let video=out.shapes.iter().find_map(|s|match &s.shape{
                Shape::Rect(r) if r.fill==egui::Color32::BLACK && r.rect.width()>300.=>Some(r.rect),
                _=>None,
            });
            (first,video)
        };
        let pos=egui::pos2(100.,590.);
        for _ in 0..3{draw(vec![Event::PointerMoved(pos)]);}
        let before=draw(vec![]);
        draw(vec![Event::MouseWheel{source:egui::MouseWheelSource::Wheel,unit:egui::MouseWheelUnit::Point,delta:egui::vec2(0.,-180.),phase:egui::TouchPhase::Move,modifiers:Default::default()}]);
        for _ in 0..5{draw(vec![]);}
        let after=draw(vec![]);
        assert!(after.0<before.0-10.,"{width}: {before:?} {after:?}");
        if width>=850. {
            let video=before.1.unwrap();
            assert!(video.left()>width*0.5 && video.top()<20. && video.right()<=width+0.5,"{width} {video:?}");
            assert_eq!(before.1,after.1);
        }
    }
}

#[test]
fn preview_pixels_follow_viewport() {
    assert_eq!(preview_bounds(480.,270.,1.), (480,270));
    assert_eq!(preview_bounds(480.,270.,2.), (960,540));
    assert_eq!(preview_bounds(1920.,1080.,1.), (960,540));
}

#[test]
#[ignore = "requires FFmpeg and ffprobe"]
fn preview_native_rates() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for (rate, frames) in [("24000/1001",12),("60000/1001",30),("60",30),("120",60)] {
        let path = dir.path().join(format!("{frames}-{}.mp4",rate.len()));
        assert!(hidden_command(find_ffmpeg().unwrap())
            .args(["-v","error","-f","lavfi","-i",&format!("testsrc2=size=640x360:rate={rate}"),
                "-frames:v",&frames.to_string(),"-c:v","mpeg4"])
            .arg(&path).status()?.success());
        let session = Session {target: Some((320,180)), ..Default::default()};
        let result = decode(&session, path, 0., false, false, None, None);
        session.kill();
        result?;
        assert_eq!(session.decoded.load(Ordering::Relaxed), frames, "{rate}");
        let d = session.display.lock().unwrap();
        assert_eq!(d.frame.as_ref().unwrap().resolution(), [320,180]);
        assert!((d.position - 0.5).abs() < 0.01);
    }
    Ok(())
}
