use crate::{
    media::{self, MediaInfo, hidden_command},
    player::Player,
};
use anyhow::{Context, Result, ensure};
use eframe::egui::{self, Color32, Vec2};
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
};

#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize,serde::Deserialize)]
pub struct Fx {
    pub crop: [u32; 4],
    pub rot: usize,
    pub flip: [bool; 2],
    pub speed: f64,
    pub join: Vec<PathBuf>,
}
impl Default for Fx {
    fn default() -> Self {
        Self {
            crop: [0; 4],
            rot: 0,
            flip: [false; 2],
            speed: 1.,
            join: vec![],
        }
    }
}
fn pixels(m: &MediaInfo) -> (u32, u32) {
    if (m.rotation.abs() % 180. - 90.).abs() < 1. {
        (m.height, m.width)
    } else {
        (m.width, m.height)
    }
}
impl Fx {
    fn rect(&self, m: &MediaInfo) -> (u32, u32, u32, u32) {
        let (w, h) = pixels(m);
        let [l, r, t, b] = self.crop;
        let l = l.min(w.saturating_sub(2)) & !1;
        let t = t.min(h.saturating_sub(2)) & !1;
        (
            (w - l).saturating_sub(r).max(2) & !1,
            (h - t).saturating_sub(b).max(2) & !1,
            l,
            t,
        )
    }
    pub fn geometry(&self, m: &MediaInfo) -> (f64, f64) {
        let (mut a, mut b) = m.display_dimensions();
        if self.crop != [0; 4] {
            let (w, h, _, _) = self.rect(m);
            let (x, y) = pixels(m);
            a *= w as f64 / x.max(1) as f64;
            b *= h as f64 / y.max(1) as f64;
        }
        if self.rot % 2 == 1 { (b, a) } else { (a, b) }
    }
    pub fn filters(&self, m: &MediaInfo) -> String {
        let mut s = String::new();
        if self.crop != [0; 4] {
            let (w, h, x, y) = self.rect(m);
            s = format!("crop={w}:{h}:{x}:{y},");
        }
        s += ["", "transpose=clock,", "hflip,vflip,", "transpose=cclock,"][self.rot];
        if self.flip[0] {
            s += "hflip,"
        }
        if self.flip[1] {
            s += "vflip,"
        }
        s
    }
}
struct Data {
    info: MediaInfo,
    frames: Vec<u8>,
    wave: Vec<f32>,
    bars: [u32; 4],
}
// The bundled LGPL runtime omits cropdetect. Measure the unpadded frame,
// ignoring isolated compression artifacts and fades to black. Never upscale
// during analysis, and keep the preview buffer below 640 x 640 RGB pixels.
fn sample_borders(frame:&image::RgbImage,w:u32,h:u32)->Option<[u32;4]>{
    let (a,b)=frame.dimensions();
    let mut cols=vec![0u32;a as usize];
    let mut rows=vec![0u32;b as usize];
    for (x,y,p) in frame.enumerate_pixels(){
        if p.0.iter().any(|&v|v>18){cols[x as usize]+=1;rows[y as usize]+=1;}
    }
    let edges=|levels:&[u32],other:u32,length:u32|->Option<(u32,u32)>{
        let first=levels.iter().position(|&n|n>other/100)?;
        let last=levels.iter().rposition(|&n|n>other/100)?;
        if last-first+1<=levels.len()/3{return None;}
        let scale=|v:usize| ((v as u64*length as u64/levels.len() as u64) as u32)&!1;
        Some((scale(first),scale(levels.len()-1-last)))
    };
    let (l,r)=edges(&cols,b,w)?;
    let (t,d)=edges(&rows,a,h)?;
    Some([l,r,t,d])
}

fn analyze(path: &Path) -> Result<Data> {
    let exe = media::find_ffmpeg().context(crate::settings::text("Нет FFmpeg"))?;
    let info = media::probe_media(
        path,
        &media::find_ffprobe(Some(&exe)).context(crate::settings::text("Нет ffprobe"))?,
    )?;
    let mut frames = vec![];
    let mut bars = [u32::MAX; 4];
    let (w, h) = pixels(&info);
    let factor=(640./w.max(h).max(1) as f64).min(1.);
    let (sw,sh)=((w as f64*factor).round().max(1.) as u32,(h as f64*factor).round().max(1.) as u32);
    let fallback=format!("scale={sw}:{sh}:flags=neighbor,format=rgb24");
    let mut native=true;
    for i in 0..10 {
        let t = (i as f64 + 0.35) * info.video_duration / 10.;
        let fetch=|filter:&str|hidden_command(&exe).args(["-nostdin","-v","info","-ss",&format!("{t:.6}"),"-i"]).arg(path)
            .args(["-an","-vf",filter,"-frames:v","1","-c:v","rawvideo","-threads","1","-f","rawvideo","-"]).output();
        let mut out=if native {fetch("cropdetect=24:2:0:skip=0,scale=128:72:force_original_aspect_ratio=decrease,pad=128:72:(ow-iw)/2:(oh-ih)/2,format=rgb24")?}else{fetch(&fallback)?};
        if native && !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("cropdetect"){
            native=false;
            out=fetch(&fallback)?;
        }
        ensure!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr).lines().rev().take(4).collect::<Vec<_>>().join(" "));
        if !native {
            let mut canvas=image::RgbImage::new(128,72);
            if let Some(frame)=image::RgbImage::from_raw(sw,sh,out.stdout){
                if let Some(measured)=sample_borders(&frame,w,h){
                    for (dst,n) in bars.iter_mut().zip(measured){*dst=(*dst).min(n);}
                }
                let scale=(128./sw as f64).min(72./sh as f64);
                let a=(sw as f64*scale).round().clamp(1.,128.) as u32;
                let b=(sh as f64*scale).round().clamp(1.,72.) as u32;
                let thumb=image::imageops::thumbnail(&frame,a,b);
                image::imageops::replace(&mut canvas,&thumb,((128-a)/2) as i64,((72-b)/2) as i64);
            }
            frames.extend(canvas.into_raw());
            continue;
        }
        let log = String::from_utf8_lossy(&out.stderr);
        if let Some((_, crop)) = log.rsplit_once("crop=") {
            let v: Vec<u32> = crop
                .split_whitespace()
                .next()
                .unwrap_or("")
                .split(':')
                .filter_map(|s| s.parse().ok())
                .collect();
            if let [a, b, x, y] = v[..]
                && a > w / 3
                && b > h / 3
                && a + x <= w
                && b + y <= h
            {
                for (dst, n) in bars.iter_mut().zip([x, w - a - x, y, h - b - y]) {
                    *dst = (*dst).min(n & !1);
                }
            }
        }
        if out.stdout.len() == 128 * 72 * 3 {
            frames.extend(out.stdout)
        } else {
            frames.resize(frames.len() + 128 * 72 * 3, 0);
        }
    }
    if bars[0] == u32::MAX {
        bars = [0; 4];
    }
    let mut wave = Vec::new();
    if info.has_audio() {
        let out = hidden_command(exe)
            .args(["-nostdin", "-v", "error", "-i"])
            .arg(path)
            .args([
                "-map",
                "0:a:0",
                "-vn",
                "-ac",
                "1",
                "-ar",
                "8000",
                "-c:a",
                "pcm_s16le",
                "-f",
                "s16le",
                "-",
            ])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        let mut child = out;
        crate::performance::child(&child);
        use std::io::Read;
        let mut pipe = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut buf = [0u8; 16384];
        let mut n = 0usize;
        wave.resize(1024, 0f32);
        loop {
            let count = pipe.read(&mut buf)?;
            if count == 0 {
                break;
            }
            for pair in buf[..count].chunks_exact(2) {
                let i = (n as f64 * 1024. / (8000. * info.video_duration)) as usize;
                if i < 1024 {
                    wave[i] = wave[i]
                        .max(i16::from_le_bytes([pair[0], pair[1]]).unsigned_abs() as f32 / 32768.);
                }
                n += 1;
            }
        }
        if !child.wait()?.success() {
            wave.clear();
        }
    }
    Ok(Data {
        info,
        frames,
        wave,
        bars,
    })
}
#[derive(Default)]
pub struct Studio {
    pub fx: Fx,
    pub marks: Vec<f64>,
    pub split: bool,
    rx: Option<mpsc::Receiver<Result<Data>>>,
    data: Option<Data>,
    images: Vec<egui::TextureHandle>,
    error: String,
}
impl Studio {
    pub fn ui(&mut self, ui: &mut egui::Ui, path: &Path, player: &mut Player) {
        let (pos, dur) = player.cursor();
        if let Some(rx) = &self.rx
            && let Ok(result) = rx.try_recv()
        {
            self.rx = None;
            match result {
                Ok(d) => {
                    self.images = d
                        .frames
                        .chunks_exact(128 * 72 * 3)
                        .enumerate()
                        .map(|(i, f)| {
                            ui.ctx().load_texture(
                                format!("strip{i}"),
                                egui::ColorImage::from_rgb([128, 72], f),
                                egui::TextureOptions::LINEAR,
                            )
                        })
                        .collect();
                    self.data = Some(d);
                }
                Err(e) => self.error = e.to_string(),
            }
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.strong(crate::settings::text("Таймлайн исходника"));
            if self.rx.is_some() {
                ui.spinner();
                ui.label(crate::settings::text("Анализ кадров и звука…"));
            } else if self.data.is_none() && ui.button(crate::settings::text("Построить ленту и звуковую волну")).clicked()
            {
                let (tx, rx) = mpsc::channel();
                self.rx = Some(rx);
                let p = path.to_owned();
                std::thread::spawn(move || {
                    let _ = tx.send(analyze(&p));
                });
            }
            if dur > 0. {
                for (n, title) in [(-1., crate::settings::text("−1 кадр")), (1., crate::settings::text("+1 кадр"))] {
                    if ui.button(title).clicked() {
                        let fps = self
                            .data
                            .as_ref()
                            .map(|d| d.info.fps)
                            .unwrap_or(player.source_fps)
                            .max(1.);
                        player.pause();
                        player.jump(((pos * fps).round() + n).max(0.) / fps);
                    }
                }
                if ui.button(crate::settings::text("Метка разделения")).clicked() && pos > 0.01 && pos < dur - 0.01
                {
                    self.marks.push(pos);
                    self.marks.sort_by(f64::total_cmp);
                    self.marks.dedup_by(|a, b| (*a - *b).abs() < 0.01);
                }
            }
        });
        if !self.error.is_empty() {
            ui.label(&self.error);
        }
        if dur > 0. {
            let (r, response) = ui.allocate_exact_size(
                Vec2::new(
                    ui.available_width(),
                    if self.images.is_empty() { 24. } else { 110. },
                ),
                egui::Sense::click_and_drag(),
            );
            let paint = ui.painter();
            paint.rect_filled(r, 3., Color32::from_gray(22));
            for (i, im) in self.images.iter().enumerate() {
                let w = r.width() / 10.;
                paint.image(
                    im.id(),
                    egui::Rect::from_min_size(
                        r.min + egui::vec2(w * i as f32, 0.),
                        egui::vec2(w, 66.),
                    ),
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                    Color32::WHITE,
                );
            }
            if let Some(d) = &self.data {
                for (i, amp) in d.wave.iter().enumerate() {
                    let x = r.left() + r.width() * i as f32 / 1024.;
                    let y = r.bottom() - 22.;
                    paint.vline(
                        x,
                        y - 20. * amp..=y + 20. * amp,
                        (1., Color32::from_rgb(70, 167, 184)),
                    );
                }
            }
            for t in self.marks.iter().chain([&pos]) {
                paint.vline(
                    r.left() + r.width() * (t / dur) as f32,
                    r.y_range(),
                    (
                        2.,
                        if *t == pos {
                            Color32::WHITE
                        } else {
                            Color32::GOLD
                        },
                    ),
                );
            }
            if (response.clicked() || response.drag_stopped())
                && let Some(p) = response.interact_pointer_pos()
            {
                player.jump(((p.x - r.left()) / r.width()).clamp(0., 1.) as f64 * dur);
            }
        }
        if !self.marks.is_empty() {
            ui.horizontal_wrapped(|ui| {
                self.marks
                    .retain(|t| !ui.button(format!("{} ×", crate::edit::stamp(*t))).clicked());
                if ui
                    .add_enabled(
                        self.fx.join.is_empty(),
                        egui::Button::new(crate::settings::text("Добавить части в очередь")),
                    )
                    .clicked()
                {
                    self.split = true;
                }
            });
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.strong(crate::settings::text("Обрезка краёв, пиксели"));
            for (i, l) in [crate::settings::text("Слева"), crate::settings::text("Справа"), crate::settings::text("Сверху"), crate::settings::text("Снизу")].iter().enumerate()
            {
                ui.label(*l);
                ui.add(
                    egui::DragValue::new(&mut self.fx.crop[i])
                        .range(0..=16384)
                        .speed(2.),
                );
            }
            if let Some(d) = &self.data {
                if ui.button(crate::settings::text("Убрать чёрные полосы")).clicked() {
                    self.fx.crop = d.bars;
                }
            } else {
                ui.weak(crate::settings::text("Для автообрезки постройте ленту"));
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(crate::settings::text("Поворот"));
            for i in 0..4 {
                ui.selectable_value(&mut self.fx.rot, i, format!("{}°", 90 * i));
            }
            ui.checkbox(&mut self.fx.flip[0], crate::settings::text("По горизонтали"));
            ui.checkbox(&mut self.fx.flip[1], crate::settings::text("По вертикали"));
            ui.label(crate::settings::text("Скорость"));
            ui.add(
                egui::Slider::new(&mut self.fx.speed, 0.5..=2.)
                    .step_by(0.05)
                    .suffix("×"),
            );
            if ui.button(crate::settings::text("Сбросить изображение и скорость")).clicked() {
                self.fx = Fx {
                    join: self.fx.join.clone(),
                    ..Default::default()
                };
            }
        });
        if let Some(d) = &self.data {
            let (w, h) = self.fx.geometry(&d.info);
            ui.weak(crate::local_format!("Кадр после обрезки и поворота   {w:.0} × {h:.0}   ·   Изменения применяются при экспорте","{nwb_part0}   {w:.0} × {h:.0}   {nwb_part4}",[nwb_part0="Frame after crop and rotation",nwb_part4="·   Changes apply on export"]));
        }
        ui.horizontal_wrapped(|ui| {
            ui.strong(crate::settings::text("Объединение"));
            if ui.button(crate::settings::text("Добавить ролики после основного")).clicked()
                && let Some(paths) = rfd::FileDialog::new()
                    .add_filter(crate::settings::text("Видео"), &["mp4", "mkv", "mov", "webm", "avi", "m4v", "ts"])
                    .pick_files()
            {
                self.fx.join.extend(paths);
            }
            ui.weak(crate::settings::text("В очередь добавляется основной ролик со списком склейки"));
        });
        let mut action = None;
        for (i, p) in self.fx.join.iter().enumerate() {
            ui.horizontal(|ui| {
                if i > 0 && ui.button(crate::settings::text("Выше")).clicked() {
                    action = Some((i, true));
                }
                if ui.button(crate::settings::text("Убрать")).clicked() {
                    action = Some((i, false));
                }
                ui.label(format!("{}   {}", i + 2, p.display()));
            });
        }
        if let Some((i, up)) = action {
            if up {
                self.fx.join.swap(i, i - 1);
            } else {
                self.fx.join.remove(i);
            }
        }
    }
}
#[test]
#[ignore]
fn bars_wave(){
let dir=tempfile::tempdir().unwrap();let path=dir.path().join("input.mp4");
let exe=media::find_ffmpeg().unwrap();
assert!(hidden_command(&exe).args(["-v","error","-f","lavfi","-i","testsrc2=size=320x160:rate=25,pad=320:224:0:32","-f","lavfi","-i","sine","-t","2","-c:v","mpeg4","-c:a","aac"]).arg(&path).status().unwrap().success());
let d=analyze(&path).unwrap();assert_eq!(d.frames.len(),128*72*3*10);assert!(d.wave.iter().any(|a|*a>0.01));assert_eq!(d.bars,[0,0,32,32]);
}

#[test]
fn detect_letterbox_and_ignore_black_frames(){
    let mut image=image::RgbImage::new(128,72);
    assert_eq!(sample_borders(&image,1280,720),None);
    for y in 8..64 {for x in 2..126 {image.put_pixel(x,y,image::Rgb([100,100,100]));}}
    assert_eq!(sample_borders(&image,1280,720),Some([20,20,80,80]));
}
