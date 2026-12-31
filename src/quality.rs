use crate::{
    media::{self, hidden_command},
    models::Preset,
};
use anyhow::{Context, Result, ensure};
use eframe::egui;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

const MODES: [&str; 6] = [
    "Максимальное качество",
    "Оптимальный",
    "Экономичный",
    "Под размер",
    "Свой SSIM",
    "Свой VMAF",
];
#[derive(Clone, Copy, Debug, PartialEq)]
struct Goal {
    mode: usize,
    resize: bool,
    mb: f64,
    ssim: f64,
    vmaf: f64,
}
impl Default for Goal {
    fn default() -> Self {
        Self {
            mode: 1,
            resize: false,
            mb: 500.,
            ssim: 0.96,
            vmaf: 93.,
        }
    }
}
impl Goal {
    fn threshold(self) -> f64 {
        [0.985, 0.975, 0.92, self.mb * 1048576., self.ssim, self.vmaf][self.mode]
    }
    fn probe_ceiling(self, p: &Preset) -> i32 {
        let limits = crate::cq::limits(p);
        // For AV1, use the two highest bands to keep Optimal at CQ 36.
        let max_output = match (self.mode, p.codec.starts_with("av1_")) {
            (0, true) => limits[3],
            (1, true) | (0, false) => limits[2],
            (1, false) => limits[1],
            _ => return 51,
        };
        i32::from(max_output)
    }
    fn next_probe(self, low: i32, high: i32, passed: bool) -> Option<i32> {
        // Keep a measured passing CQ if only one potentially better step remains.
        if low > high || (self.mode <= 2 && passed && low == high) {
            return None;
        }
        Some(if low == 1 && high >= 26 { 26 } else { (low + high) / 2 })
    }
    fn scenes(self, complete: bool, times: &[f64], mut sample: impl FnMut(usize, f64) -> Result<f64>) -> Result<f64> {
        let mut worst = f64::INFINITY;
        let mut sum = 0.;
        for (index, &fraction) in times.iter().enumerate() {
            let score = sample(index, fraction)?;
            ensure!(score.is_finite(), "Invalid quality measurement");
            if !complete && self.mode <= 2 && !self.pass(score, 0) {
                return Ok(score);
            }
            worst = worst.min(score);
            sum += score;
        }
        Ok(if self.mode <= 2 { worst } else { sum / times.len() as f64 })
    }
    fn pass(self, score: f64, size: u64) -> bool {
        if self.mode == 3 {
            size as f64 <= self.threshold()
        } else {
            score >= self.threshold()
        }
    }
}
fn improves(previous: Option<(i32, f64)>, cq: i32, score: f64) -> bool {
    previous.is_none_or(|(q, s)| score > s || (score == s && cq > q))
}
struct Row {
    p: Preset,
    score: f64,
    estimate: Option<media::SizeEstimate>,
    pass: bool,
}
enum Event {
    Status(String),
    Done(Result<Vec<Row>>),
}
#[derive(Default)]
pub struct Auto {
    pub open: bool,
    pub status: String,
    pub matched: std::collections::HashMap<String,u8>,
    pub warnings: std::collections::HashMap<String,String>,
    pub attempted: String,
    quick_requested:bool, quick_running:bool,
    goal: Goal,
    rows: Vec<Row>,
    key: String,
    rx: Option<mpsc::Receiver<Event>>,
    stop: Arc<AtomicBool>,
}
fn stamp(path: &Path) -> Option<(u64,std::time::SystemTime)> {
    let m = path.metadata().ok()?;
    Some((m.len(),m.modified().ok()?))
}
fn video_key(path: &Path, p: &Preset) -> String {
    format!("{path:?}|{:?}|{:?}",stamp(path),(&p.codec,&p.nvenc_preset,p.improve,
        p.copy_source_params,&p.resolution_mode,p.width,p.height,&p.fps_mode,p.fps))
}
pub fn signature(path:&Path,p:&Preset)->String{
    format!("{}|{}",video_key(path,p),p.quality_mode)
}

// Store only completed SSIM measurements, never frames or temporary files.
// All three profiles search the same curve using different thresholds.
type Scores = std::collections::VecDeque<((String,u8),f64)>;
static SCORES: std::sync::Mutex<Scores> = std::sync::Mutex::new(Scores::new());
pub fn reset_scores() {
    SCORES.lock().unwrap().clear();
}
fn measured(key: &(String,u8), compute: impl FnOnce() -> Result<f64>) -> Result<f64> {
    if let Some((_,score)) = SCORES.lock().unwrap().iter().find(|(k,_)| k==key) {
        return Ok(*score);
    }
    let score = compute()?;
    let mut scores = SCORES.lock().unwrap();
    if scores.len() >= 256 { scores.pop_front(); }
    scores.push_back((key.clone(),score));
    Ok(score)
}

pub fn optimal(path:&Path,p:&Preset,stop:&AtomicBool)->Result<u8>{
    let (tx,_)=mpsc::channel();
    let rows=search(path.to_owned(),p.clone(),Goal{mode:p.quality_mode.min(2),..Default::default()},&tx,stop)?;
    rows.first().map(|r|r.p.cq).context(crate::settings::pick("Автоподбор не достиг цели. Укажите CQ вручную.","Auto quality target not reached. Choose CQ manually."))
}
impl Drop for Auto {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
fn levels(short: u32, enabled: bool) -> Vec<u32> {
    let mut out = vec![short];
    if enabled {
        out.extend(
            [2160, 1440, 1080, 720, 480]
                .into_iter()
                .filter(|&v| v < short),
        );
    }
    out
}
fn metric(
    exe: &Path,
    src: &Path,
    clip: &Path,
    t: f64,
    w: u32,
    h: u32,
    fps: f64,
    vmaf: bool,
    stop: &AtomicBool,
) -> Result<f64> {
    let filter = if vmaf { "libvmaf=model=path=vmaf_v0.6.1.json:shortest=1" } else { "ssim=shortest=1" };
    let g = metric_graph("0:V:0","1:V:0",w,h,fps,filter);
    let mut cmd = hidden_command(exe);
    // NWB_EXTERNAL_VMAF
    if vmaf {
        let folder = clip.parent().context("Missing sample directory")?;
        std::fs::write(folder.join("vmaf_v0.6.1.json"), include_bytes!("../scripts/vmaf_v0.6.1.json"))?;
        cmd.current_dir(folder);
    }
    cmd.args([
        "-nostdin",
        "-hide_banner",
        "-nostats",
        "-ss",
        &format!("{t:.9}"),
        "-t",
        "3",
        "-i",
    ])
    .arg(src)
    .arg("-i")
    .arg(clip)
    .args([
        "-filter_complex",
        &g,
        "-map",
        "[out]",
        "-an",
        "-c:v",
        "rawvideo",
        "-f",
        "null",
        "-",
    ]);
    read_metric(&mut cmd,filter,vmaf,stop)
}

fn metric_graph(reference:&str,encoded:&str,w:u32,h:u32,fps:f64,filter:&str)->String {
    format!(
        "[{reference}]setpts=PTS-STARTPTS,scale={w}:{h}:flags=lanczos,setsar=1,fps={fps:.6},format=yuv420p,settb=AVTB[a];[{encoded}]setpts=PTS-STARTPTS,scale={w}:{h}:flags=lanczos,setsar=1,fps={fps:.6},format=yuv420p,settb=AVTB[b];[b][a]{filter}[out]"
    )
}

fn loopback(exe:&Path,path:&Path,base:&Preset,timeline:&media::Timeline,t:f64,
            dir:&Path,w:u32,h:u32,fps:f64,stop:&AtomicBool)->Result<f64> {
    let (args, reference) = media::loopback_args(exe,timeline,path,base,t,dir,stop)?;
    let filter = "ssim=shortest=1";
    let graph = metric_graph(&format!("{reference}:V:0"),"dec:0",w,h,fps,filter);
    let mut cmd = hidden_command(exe);
    cmd.args(["-nostdin","-nostats"]).args(args).args(["-filter_complex",&graph,
        "-map","[out]","-an","-c:v","rawvideo","-threads:v","1","-f","null","-"]);
    read_metric(&mut cmd,filter,false,stop)
}

fn read_metric(cmd:&mut std::process::Command,filter:&str,vmaf:bool,stop:&AtomicBool)->Result<f64> {
    let out = media::output_interruptible(cmd, Some(stop))?;
    let log = String::from_utf8_lossy(&out.stderr);
    ensure!(
        out.status.success(),
        "{}",crate::local_format!("Ошибка {filter}. Проверьте комплект FFmpeg 4.5. {}","{filter} {nwb_part2} {}",[nwb_part2="error. Check FFmpeg."],
        log.lines().rev().take(4).collect::<Vec<_>>().join(" ")
    ));
    let token = if vmaf { "VMAF score:" } else { "All:" };
    let value = log
        .rsplit_once(token)
        .and_then(|(_, s)| s.split_whitespace().next())
        .context(crate::settings::text("Не удалось измерить качество"))?
        .parse::<f64>()?;
    ensure!(value.is_finite(), crate::settings::text("Нет оценки качества"));
    Ok(value)
}
fn search(
    path: PathBuf,
    original: Preset,
    goal: Goal,
    tx: &mpsc::Sender<Event>,
    stop: &AtomicBool,
) -> Result<Vec<Row>> {
    let exe = media::engine(&original).context(crate::settings::text("Нет FFmpeg"))?;
    let probe = media::find_ffprobe(Some(&exe)).context(crate::settings::text("Нет ffprobe"))?;
    let dir = tempfile::tempdir()?;
    let clip = dir.path().join("sample.mp4");
    let mut base = original.clone();
    // Audio does not participate in the picture metric.
    base.audio_plan = Some(Vec::new());
    base.track = None; base.extra_tracks.clear();
    base.cuts.clear();
    base.fx = Default::default();
    base.watermarks.clear();
    base.preview_enabled = false;
    base.intro_enabled = false;
    base.outro_enabled = false;
    let timeline = media::Timeline::new(&path,&base,&probe,Some(stop))?;
    let info = &timeline.main;
    let (w, h, fps) = media::selected_output_params(&original, info);
    let mut results = vec![];
    ensure!(!goal.resize || w.min(h)>=480, crate::settings::text("Текущая короткая сторона меньше 480. Выберите «Только CQ» или задайте не менее 480p."));
    let mut refp = base.clone();
    refp.resolution_mode = "source".into();
    let (rw, rh, _) = media::selected_output_params(&refp, info);
    let builtin = goal.mode <= 2;
    let mut inline = builtin && !info.legacy_rotation && info.rotation.abs() < 0.001;
    for side in levels(w.min(h), goal.resize) {
        let mut p = original.clone();
        if side < w.min(h) {
            p.resolution_mode = format!("{side}p");
        }
        let cache = if builtin && stamp(&path).is_some() {
            Some(format!("{}|{exe:?}|{:?}|{rw}x{rh}",video_key(&path,&p),stamp(&exe)))
        } else { None };
        let ceiling = goal.probe_ceiling(&p);
        let mut low = 1i32;
        let mut high = ceiling;
        let mut best = None;
        let mut last = None;
        // A rejected probe may have skipped its second scene. Only revisit
        // candidates whose first score could still beat the best complete one.
        let mut rejected: Vec<(i32, f64)> = Vec::new();
        let mut fallback: Option<(i32, f64)> = None;
        loop {
            let (cq, complete) = if let Some(q) = goal.next_probe(low, high, best.is_some()) {
                (q, false)
            } else if best.is_none() {
                let Some((q, bound)) = rejected.pop() else { break };
                if !improves(fallback, q, bound) { continue; }
                (q, true)
            } else { break };
            ensure!(!stop.load(Ordering::Relaxed), crate::settings::text("Подбор отменён"));
            p.cq = cq as u8;
            let _ = tx.send(Event::Status(crate::local_format!("Проверка   {side}p   ·   CQ {cq}","{nwb_part0}   {side}{nwb_part2} {cq}",[nwb_part0="Testing",nwb_part2="p   ·   CQ"])));
            let mut score = 0.;
            let mut size = None;
            if goal.mode == 3 {
                size = Some(media::estimate_output_size(&exe, &probe, &path, &p, stop)?);
            } else {
                base.cq = p.cq;
                base.resolution_mode = p.resolution_mode.clone();
                let times: &[f64] = if info.video_duration <= 6. { &[0.] } else { &[0.18, 0.68] };
                score = goal.scenes(complete, times, |index, fraction| {
                    ensure!(!stop.load(Ordering::Relaxed), crate::settings::text("Подбор отменён"));
                    let mut measure = || -> Result<f64> {
                        let t = fraction * (info.video_duration - 3.).max(0.);
                        if inline {
                            match loopback(&exe,&path,&base,&timeline,t,dir.path(),rw,rh,fps,stop) {
                                Ok(value) => return Ok(value),
                                Err(e) if stop.load(Ordering::Relaxed) => return Err(e),
                                // Older FFmpeg or an unsupported loopback decoder.
                                Err(_) => inline = false,
                            }
                        }
                        media::encode_sample(&exe,&probe,&timeline,&path,&base,t,3.,&clip,stop)?;
                        metric(&exe,&path,&clip,t,rw,rh,fps,goal.mode==5,stop)
                    };
                    if let Some(key) = &cache {
                        measured(&(format!("{key}|scene={index}"),p.cq), measure)
                    } else { measure() }
                })?;
            }
            let pass = goal.pass(score, size.as_ref().map_or(0, |x| x.bytes));
            let value = (p.clone(), score, size);
            if complete {
                if improves(fallback, cq, score) {
                    fallback = Some((cq, score));
                    last = Some(value);
                }
                continue;
            }
            if pass {
                best = Some(value);
                if cq == ceiling && goal.mode != 3 {
                    break;
                }
            } else {
                if builtin && original.auto_cq && !goal.resize { rejected.push((cq, score)); }
                last = Some(value);
            }
            if pass == (goal.mode == 3) {
                high = cq - 1;
            } else {
                low = cq + 1;
            }
        }
        let pass = best.is_some();
        let (p, score, size) = best.or(last).context(crate::settings::text("Нет проб"))?;
        // Quick mode has a single candidate. Conversion estimates its size
        // independently after applying CQ. Queue jobs need only the CQ.
        let estimate = match size {
            None if original.auto_cq && !goal.resize && goal.mode <= 2 => None,
            None => Some(media::estimate_output_size(&exe, &probe, &path, &p, stop)?),
            value => value,
        };
        results.push(Row {
            p,
            estimate,
            score,
            pass,
        });
    }
    Ok(results)
}
impl Auto {
    fn result_key(&self,path:&Path,p:&Preset)->String{
        if p.auto_cq{return signature(path,p);}
        format!("{path:?}{:?}{:?}{:?}{:?}{:?}",self.goal,(&p.fx,&p.audio_plan),p.cuts,p.track.as_ref().map(Arc::as_ptr),serde_json::to_string(p))
    }
    pub fn close(&mut self){
        self.open=false;
        self.quick_requested=false;
        self.quick_running=false;
        self.attempted.clear();
        self.stop.store(true,Ordering::Relaxed);
    }
    pub fn quick(&mut self,mode:usize){
        self.open=true;
        self.goal=Goal{mode:mode.min(2),..Default::default()};
        self.rows.clear();
        self.status.clear();
        self.quick_requested=true;
        self.quick_running=false;
    }
    pub fn busy(&self) -> bool {
        self.rx.is_some()
    }
    pub fn poll(&mut self) {
        if let Some(rx) = &self.rx {
            loop {
                match rx.try_recv() {
                    Ok(Event::Status(s)) => {self.status = s; continue;},
                    Ok(Event::Done(r)) => {
                        self.rx = None;
                        self.status.clear();
                        if self.stop.load(Ordering::Relaxed) {
                            self.status = crate::settings::text("Подбор отменён").into();
                        } else {
                            match r {
                                Ok(rows) => self.rows = rows,
                                Err(e) => self.status = format!("{e:#}"),
                            }
                        }
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.rx = None;
                        self.status = crate::settings::text("Анализ остановлен").into();
                    }
                    _ => break,
                }
                break;
            }
        }
    }
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        path: &Path,
        p: &Preset,
        ready: bool,
    ) -> Option<Preset> {
        let mut automatic=false;
        let mut apply = None;
        let compact=p.auto_cq;
        ui.scope(|ui|{
 if !compact{
 ui.visuals_mut().override_text_color = Some(crate::palette::ink()); ui.strong(path.file_name().unwrap_or_default().to_string_lossy());
 ui.add_enabled_ui(!self.busy() && !self.quick_requested,|ui|{
 ui.horizontal_wrapped(|ui|{ui.selectable_value(&mut self.goal.resize,false,crate::settings::text("Только CQ"));ui.selectable_value(&mut self.goal.resize,true,crate::settings::text("CQ и разрешение до 480p"));});
 ui.horizontal_wrapped(|ui|{
 egui::ComboBox::from_id_salt("goal").selected_text(crate::settings::text(MODES[self.goal.mode])).show_ui(ui,|ui|{ui.visuals_mut().override_text_color=Some(crate::palette::ink());for(i,s)in MODES.iter().enumerate(){ui.selectable_value(&mut self.goal.mode,i,crate::settings::text(s));}});
 match self.goal.mode{
 3=>{ui.add(egui::DragValue::new(&mut self.goal.mb).range(1.0..=1000000.).suffix(crate::settings::text(" МБ")));},
 4=>{ui.add(egui::Slider::new(&mut self.goal.ssim,0.7..=1.0).fixed_decimals(3));},
 5=>{ui.add(egui::Slider::new(&mut self.goal.vmaf,50.0..=100.));},
 _=>{ui.label(format!("SSIM ≥ {:.3}",self.goal.threshold()));}
 }
 });
 });
 ui.label(crate::cq::hint());
 ui.label(crate::settings::text("Расчёт веса по прикидкам, не точный показатель"));
 }
 let key=self.result_key(path,p);
 if self.key!=key{if !self.rows.is_empty(){self.status.clear();} self.rows.clear();if self.busy(){self.stop.store(true,Ordering::Relaxed);}}
 if self.busy(){ui.horizontal(|ui|{ui.spinner();if ui.button(crate::settings::text("Отменить")).clicked(){self.stop.store(true,Ordering::Relaxed);}});}
 else if (self.quick_requested && ready) || (!compact && ui.add_enabled(ready,egui::Button::new(crate::settings::text("Подобрать"))).clicked()){
 self.quick_running=std::mem::take(&mut self.quick_requested);
 self.key=key;self.rows.clear();self.stop=Arc::default();let stop=self.stop.clone();
 let goal=self.goal;let p=p.clone();let path=path.to_owned();let(tx,rx)=mpsc::channel();self.rx=Some(rx);
 std::thread::spawn(move||{let r=search(path,p,goal,&tx,&stop);let _=tx.send(Event::Done(r));});
 }
 if !self.status.is_empty(){ui.label(&self.status);}
 let recommended=if self.goal.mode==3 {self.rows.iter().position(|v|v.pass)}else{self.rows.iter().enumerate().filter(|(_,r)|r.pass).min_by_key(|(_,r)|r.estimate.as_ref().map(|e|e.bytes)).map(|(i,_)|i)};
 if self.quick_running && !self.busy(){
    self.quick_running=false;
    if compact && self.rows.len() == 1 && recommended.is_none() {
        let row = &self.rows[0];
        automatic = true;
        apply = Some(row.p.clone());
        self.status = format!("{} · SSIM {:.4} / {:.3} · CQ {}",
            crate::settings::pick("Цель не достигнута, выбрана лучшая проба","Target missed, using best sample"),
            row.score, self.goal.threshold(), row.p.cq);
        self.warnings.insert(signature(path,p), self.status.clone());
    } else if let Some(i)=recommended{
        automatic=true;
        apply=Some(self.rows[i].p.clone());
        self.status=format!("{} CQ {}",crate::settings::pick("Авто применило","Auto applied"),self.rows[i].p.cq);
    }
 }
 if compact{return;}
 for(i,r)in self.rows.iter().enumerate(){ui.horizontal_wrapped(|ui|{
 let Some(e)=&r.estimate else{return};
 ui.label(format!("{} × {}   CQ {}   ≈ {}   {:+.1}%",e.width,e.height,r.p.cq,media::size_text(e.bytes),100.*(e.bytes as f64/e.original_bytes.max(1) as f64-1.)));
 if self.goal.mode!=3 {
     ui.label(format!("{} {:.4}",if self.goal.mode==5{"VMAF"}else{"SSIM"},r.score));
 }
 if !r.pass{ui.label(crate::settings::text("Цель не достигнута"));}else if ui.button(if Some(i)==recommended{crate::settings::text("Применить рекомендованный")}else{crate::settings::text("Применить")}).clicked(){apply=Some(r.p.clone());}
 });}
 });
        if automatic && let Some(chosen)=&apply{
            let mut updated=p.clone();
            updated.cq=chosen.cq;
            updated.resolution_mode=chosen.resolution_mode.clone();
            self.key=self.result_key(path,&updated);
        }
        self.open = automatic || apply.is_none();
        if !self.open {self.quick_requested=false;self.quick_running=false;
            self.stop.store(true, Ordering::Relaxed);
        }
        apply
    }
}
#[test]
fn quality_fallback_checks_both_scenes_and_keeps_profile() {
    let goal = Goal { mode: 0, ..Default::default() };
    let score = goal.scenes(true, &[0.,1.], |i,_| Ok([0.984,0.971][i])).unwrap();
    assert_eq!(score, 0.971);
    assert!(improves(Some((1, score)), 6, 0.981));
    assert!(!improves(Some((6, 0.981)), 1, 0.981));
    let p = Preset { auto_cq:true, quality_mode:0, cq:6, ..Default::default() };
    let path = Path::new("quality.mp4");
    let mut auto = Auto::default();
    auto.quick(0);
    auto.quick_requested=false;
    auto.quick_running=true;
    auto.key=signature(path,&p);
    auto.rows.push(Row { p:p.clone(),score,estimate:None,pass:false });
    let mut choice=None;
    let mut output=egui::Context::default().run_ui(Default::default(),|ui|{
        if choice.is_none(){ choice=auto.ui(ui,path,&p,true); }
    });
    output.textures_delta.clear();
    let chosen=choice.unwrap();
    assert!(chosen.auto_cq && chosen.quality_mode==0 && chosen.cq==6);
    assert!(auto.warnings.contains_key(&signature(path,&p)));
}
#[test]
fn scene_thresholds_and_search_bounds() -> Result<()> {
    let goal = Goal::default();
    let scores = [0.990, 0.960];
    assert_eq!(goal.scenes(false, &[0.,1.], |i,_| Ok(scores[i]))?, 0.960);
    assert_eq!(goal.scenes(false, &[0.,1.], |i,_| { assert_eq!(i,0); Ok(0.960) })?, 0.960);
    let custom = Goal { mode: 4, ..goal };
    assert!((custom.scenes(false, &[0.,1.], |i,_| Ok(scores[i]))? - 0.975).abs() < 1e-8);
    for mode in 0..=5 {
        let g = Goal { mode, ..goal };
        for codec in crate::hardware::CODECS {
            let cap = g.probe_ceiling(&Preset { codec: codec.into(), ..Default::default() });
            for boundary in 0..=52 {
                let (mut lo, mut hi, mut best, mut count) = (1, cap, None, 0);
                while let Some(q) = g.next_probe(lo, hi, best.is_some()) {
                    count += 1;
                    assert!(count <= 6 && (lo..=hi).contains(&q));
                    let pass = if mode == 3 { q >= boundary } else { q <= boundary };
                    if pass { best = Some(q); }
                    if pass == (mode == 3) { hi = q-1; } else { lo = q+1; }
                }
                if mode == 3 {
                    assert_eq!(best, (boundary <= cap).then_some(boundary.max(1)));
                } else {
                    let delta = boundary.min(cap) - best.unwrap_or(0);
                    assert_eq!(best.is_some(), boundary > 0);
                    assert!(delta == 0 || (mode <= 2 && delta == 1));
                }
            }
        }
    }
    Ok(())
}
#[test]
fn optimal_threshold_and_profile_limits() {
    let optimal = Goal::default();
    assert!(!optimal.pass(0.9749, 0));
    assert!(optimal.pass(0.975, 0));
    for codec in crate::hardware::CODECS {
        let p = Preset { codec: codec.into(), ..Default::default() };
        let (quality, balanced) = if codec.starts_with("av1_") { (30, 36) } else { (28, 32) };
        for mode in 0..=5 {
            let goal = Goal { mode, ..optimal };
            let last = goal.probe_ceiling(&p) as u8;
            if mode >= 2 {
                assert_eq!(last, 51);
                continue;
            }
            let limit = if mode == 0 { quality } else { balanced };
            assert_eq!(last, limit, "{codec}");
        }
    }
}

#[test]
fn floor() {
    assert_eq!(levels(1080, true), [1080, 720, 480]);
    assert_eq!(levels(360, true), [360]);
    assert_eq!(levels(1440, false), [1440]);
}
#[test]
#[ignore]
fn identical_ssim(){
let dir=tempfile::tempdir().unwrap();let path=dir.path().join("input.mp4");
let exe=media::find_ffmpeg().unwrap();
assert!(hidden_command(&exe).args(["-v","error","-f","lavfi","-i","testsrc2=size=480x640:rate=25","-t","2","-c:v","mpeg4"]).arg(&path).status().unwrap().success());
let s=metric(&exe,&path,&path,0.,480,640,25.,false,&AtomicBool::new(false)).unwrap();assert!(s>0.999);
}
#[test]
#[ignore]
fn automatic_search(){
 let dir=tempfile::tempdir().unwrap();let path=dir.path().join("auto.mp4");
 let exe=media::find_ffmpeg().unwrap();
 assert!(hidden_command(&exe).args(["-v","error","-f","lavfi","-i","testsrc2=size=512x640:rate=12","-t","1","-c:v","mpeg4"]).arg(&path).status().unwrap().success());
 let p=Preset{codec:"libx264".into(),..Default::default()};
 let(tx,_rx)=mpsc::channel();let stop=AtomicBool::new(false);
 let rows=search(path.clone(),p.clone(),Goal{resize:true,mode:4,ssim:0.87,..Default::default()},&tx,&stop).unwrap();
 assert_eq!(rows.len(),2);assert!(rows[0].pass);assert_eq!(rows[1].estimate.as_ref().unwrap().width,480);
 let rows=search(path,p,Goal{mode:3,mb:1.,..Default::default()},&tx,&stop).unwrap();
 assert_eq!(rows.len(),1);assert!(rows[0].pass);assert!(rows[0].estimate.as_ref().unwrap().bytes<=1048576);
}

#[test]
#[ignore]
fn quick_applies_optimal_cq_without_resizing(){
    let dir=tempfile::tempdir().unwrap();
    let path=dir.path().join("quick.mp4");
    let exe=media::find_ffmpeg().unwrap();
    assert!(hidden_command(&exe).args(["-v","error","-f","lavfi","-i","testsrc2=size=512x640:rate=12","-t","1","-c:v","mpeg4"]).arg(&path).status().unwrap().success());
    let p=Preset{codec:"libx264".into(),auto_cq:true,..Default::default()};
    let mut auto=Auto::default();
    auto.goal.resize=true;
    auto.goal.mode=3;
    auto.quick(1);
    assert_eq!(auto.goal.mode,1);
    assert!(!auto.goal.resize);
    let ctx=egui::Context::default();
    let mut choice=None;
    for _ in 0..3000 {
        auto.poll();
        let mut output=ctx.run_ui(Default::default(),|ui|{
            if auto.open {choice=auto.ui(ui,&path,&p,true);}
        });output.textures_delta.clear();
        if !auto.open || !auto.busy(){break}
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let chosen=choice.expect(&auto.status);
    assert_eq!(chosen.resolution_mode,p.resolution_mode);
    assert!((1..=51).contains(&chosen.cq));
    let mut updated=p.clone();
    updated.cq=chosen.cq;
    let mut out=ctx.run_ui(Default::default(),|ui|{assert!(auto.ui(ui,&path,&updated,true).is_none());});
    out.textures_delta.clear();
    assert!(auto.open);
    assert!(auto.rows[0].estimate.is_none());
}

#[test]
#[ignore = "FFmpeg with libx264"]
fn quick_matches_full_search_on_two_windows() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("two-windows.mp4");
    let exe = media::find_ffmpeg().unwrap();
    assert!(hidden_command(&exe).args(["-v","error","-f","lavfi","-i",
        "testsrc2=size=480x270:rate=12","-t","8","-c:v","mpeg4"]).arg(&path).status()?.success());
    let mut p = Preset { codec: "libx264".into(), auto_cq: true, ..Default::default() };
    let (tx, _) = mpsc::channel();
    let stop = AtomicBool::new(false);
    let quick = search(path.clone(),p.clone(),Goal::default(),&tx,&stop)?;
    p.auto_cq = false;
    let full = search(path,p,Goal::default(),&tx,&stop)?;
    assert!(quick[0].pass && full[0].pass);
    assert!(quick[0].score >= 0.975 && quick[0].p.cq <= 32);
    assert_eq!(quick[0].p.cq, full[0].p.cq);
    assert_eq!(quick[0].score, full[0].score);
    assert!(quick[0].estimate.is_none() && full[0].estimate.is_some());
    Ok(())
}

#[test]
fn profile_measurements_are_shared_only_for_matching_video() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("input.mp4");
    std::fs::write(&path, b"one")?;
    let mut p = Preset::default();
    let key = (video_key(&path,&p), 26);
    assert_eq!(measured(&key,|| Ok(0.962))?,0.962);
    for codec in ["hevc_qsv", "hevc_amf", "hevc_vaapi"] {
        let other = Preset { codec: codec.into(), ..p.clone() };
        assert_ne!(key.0, video_key(&path, &other));
    }
    p.quality_mode=2;
    assert_eq!(measured(&(video_key(&path,&p),26),|| panic!("duplicate probe"))?,0.962);
    p.improve=true;
    assert_ne!(key.0,video_key(&path,&p));
    p.improve=false;
    std::fs::write(&path,b"two clips")?;
    assert_ne!(key.0,video_key(&path,&p));
    let key=(video_key(&path,&p),26);
    assert!(measured(&key,|| anyhow::bail!("cancelled")).is_err());
    assert_eq!(measured(&key,|| Ok(0.91))?,0.91);
    Ok(())
}

#[test]
#[ignore = "FFmpeg 7+ with MPEG-4 and SSIM"]
fn loopback_agrees_with_mp4_probe() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("input.mp4");
    let sample = dir.path().join("probe.mp4");
    let exe = media::find_ffmpeg().unwrap();
    let probe = media::find_ffprobe(Some(&exe)).unwrap();
    assert!(hidden_command(&exe).args(["-v","error","-f","lavfi","-i",
        "testsrc2=size=480x270:rate=24","-t","6","-c:v","mpeg4","-q:v","3"]).arg(&path).status()?.success());
    let p=Preset{codec:"mpeg4".into(),audio_plan:Some(vec![]),..Default::default()};
    let stop=AtomicBool::new(false);
    let timeline=media::Timeline::new(&path,&p,&probe,Some(&stop))?;
    let score=loopback(&exe,&path,&p,&timeline,1.25,dir.path(),480,270,24.,&stop)?;
    assert!(!sample.exists());
    media::encode_sample(&exe,&probe,&timeline,&path,&p,1.25,3.,&sample,&stop)?;
    let legacy=metric(&exe,&path,&sample,1.25,480,270,24.,false,&stop)?;
    assert!((score-legacy).abs()<0.0001,"{score} vs {legacy}");
    Ok(())
}
