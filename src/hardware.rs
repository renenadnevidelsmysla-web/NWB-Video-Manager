use crate::{media::*, models::Preset};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::Duration;
#[cfg(target_os="linux")]
pub const CODECS: [&str; 15] = ["hevc_nvenc","av1_nvenc","hevc_qsv","av1_qsv","hevc_amf","av1_amf","hevc_vaapi","av1_vaapi","h264_vaapi","h264_nvenc","h264_qsv","h264_amf","libx264","libvpx-vp9","libvvenc"];
pub fn va_device()->String {
    std::env::var("NWB_VAAPI_DEVICE").ok().filter(|v|!v.is_empty()).unwrap_or_else(||"/dev/dri/renderD128".into())
}
#[cfg(not(target_os="linux"))]
pub const CODECS: [&str; 12] = [
    "hevc_nvenc",
    "av1_nvenc",
    "hevc_qsv",
    "av1_qsv",
    "hevc_amf",
    "av1_amf","h264_nvenc","h264_qsv","h264_amf","libx264","libvpx-vp9","libvvenc",
];
pub fn cpu(c:&str)->bool{matches!(c,"libx264"|"libvpx-vp9"|"libvvenc")}
pub fn experimental(c:&str)->bool{cpu(c)||c.starts_with("h264_")}
pub fn label(c: &str) -> String {
    if cpu(c){return match c{"libx264"=>"H.264 · x264 CPU","libvpx-vp9"=>"VP9 · libvpx CPU",_=>"H.266 / VVC · VVenC CPU"}.into()}
    format!(
        "{} · {}",
        if c.starts_with("h264"){ "H.264" } else if c.starts_with("av1") { "AV1" } else { "H.265" },
        if c.ends_with("vaapi") { "VA-API" } else if c.ends_with("qsv") {
            "Intel QSV"
        } else if c.ends_with("amf") {
            "AMD AMF"
        } else {
            "NVIDIA NVENC"
        }
    )
}
pub fn extras(c:&str)->Vec<&'static str>{
    if c.ends_with("_nvenc"){
        let mut flags=vec!["-multipass","fullres","-rc-lookahead","24","-spatial-aq","1","-temporal-aq","1"];
        if !c.starts_with("av1"){
            flags.extend(["-bf:v:0","0","-weighted_pred","1"]);
        }else{
            flags.extend(["-bf:v:0","3","-b_adapt","1"]);
        }
        flags
    }else if c.ends_with("_qsv"){
        vec!["-adaptive_i","1","-adaptive_b","1","-bf:v:0","3"]
    }else if c.ends_with("_amf"){
        vec!["-preanalysis","1"]
    }else{match c{
        "libx264"=>vec!["-x264-params","bframes=4:b-adapt=2:weightp=2:weightb=1:rc-lookahead=40:aq-mode=3"],
        "libvpx-vp9"=>vec!["-lag-in-frames","25","-auto-alt-ref","1"],
        _=>vec![],
    }}
}
#[test]
fn compression_tools_do_not_conflict(){
    for c in ["h264_nvenc","hevc_nvenc","av1_nvenc"]{
        let p=Preset{codec:c.into(),improve:true,..Default::default()};
        let a=options(&p,"yuv420p");
        assert!(a.iter().any(|s|s=="fullres"));
        assert_eq!(a.iter().any(|s|s=="-weighted_pred"),!c.starts_with("av1"));
        assert_eq!(a.iter().any(|s|s=="-b_adapt"),c.starts_with("av1"));
        assert!(!options(&Preset{codec:c.into(),..Default::default()},"yuv420p").iter().any(|a|a=="-weighted_pred"));
    }
}
pub fn options(p: &Preset, fmt: &str) -> Vec<String> {
    let c = p.codec.as_str();
    let n = (1..=7)
        .find(|n| p.nvenc_preset == format!("p{n}"))
        .unwrap_or(5);
    let q = p.cq.clamp(p.min_cq(),51);
    let mut a = vec![
        "-c:v:0".to_owned(),
        c.into(),
        "-pix_fmt:v:0".into(),
        fmt.into(),
    ];
    if p.improve{a.extend(extras(c).into_iter().map(str::to_owned));}
    if c=="libvvenc"{a.extend(["-qp:v:0".into(),q.to_string(),"-preset:v:0".into(),((n-1)*4/6).to_string()]);return a;}
    if c=="libvpx-vp9"{a.extend(["-crf:v:0".into(),q.to_string(),"-b:v:0".into(),"0".into(),"-row-mt".into(),"1".into(),"-cpu-used".into(),(7-n).to_string()]);return a;}
    if c=="libx264"{a.extend(["-crf".into(),q.to_string(),"-preset".into(),["ultrafast","superfast","veryfast","faster","fast","medium","slow"][n-1].into()]);return a;}
    if c.ends_with("_vaapi") {
        a[3]="vaapi".into();
        a.extend(["-rc_mode:v:0".into(),"CQP".into(),if c=="av1_vaapi"{"-global_quality:v:0"}else{"-qp:v:0"}.into(),if c=="av1_vaapi"{(q as u16*5).to_string()}else{q.to_string()}]);
    } else if c.ends_with("_qsv") {
        a.extend([
            "-preset:v:0".into(),
            [
                "veryfast", "faster", "fast", "medium", "slow", "slower", "veryslow",
            ][n - 1]
                .into(),
            "-global_quality:v:0".into(),
            q.max(1).to_string(),
            "-b:v:0".into(),
            "0".into(),
        ]);
    } else if c.ends_with("_amf") {
        let qp = if c == "av1_amf" {
            q as u16 * 5
        } else {
            q as u16
        };
        a.extend([
            "-quality:v:0".into(),
            [
                "speed", "speed", "balanced", "balanced", "balanced", "quality", "quality",
            ][n - 1]
                .into(),
            "-rc:v:0".into(),
            "cqp".into(),
            "-qp_i:v:0".into(),
            qp.to_string(),
            "-qp_p:v:0".into(),
            qp.to_string(),
        ]);
    } else if c.ends_with("_nvenc") {
        a.extend([
            "-preset:v:0".into(),
            format!("p{n}"),
            "-rc:v:0".into(),
            "vbr".into(),
            "-cq:v:0".into(),
            q.to_string(),
            "-b:v:0".into(),
            "0".into(),
        ]);
    }
    a
}
// A pending probe must never be treated as a successful (empty) diagnostic.
enum Probe {
    Checked(usize, bool, String),
    Finished,
}
fn probe_order(preferred: &str) -> Vec<usize> {
    let mut order: Vec<_> = (0..CODECS.len()).collect();
    order.sort_by_key(|&i| CODECS[i] != preferred);
    order
}
type Checks = Vec<[String; 2]>;
#[derive(Default)]
pub struct Hardware {
    rx: Option<mpsc::Receiver<Probe>>,
    checks: Checks,
    stop: Arc<AtomicBool>,
    pub report: bool,
    pub experiments:bool,
}
impl Drop for Hardware {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
impl Hardware {
    pub fn busy(&self) -> bool {
        self.rx.is_some()
    }
    pub fn ok(&self, c: &str, ten: bool) -> bool {
        CODECS
            .iter()
            .position(|v| *v == c)
            .and_then(|i| self.checks.get(i))
            .is_some_and(|row| row[ten as usize].is_empty())
    }
    pub fn poll(&mut self) -> bool {
        if let Some(rx) = &self.rx {
            loop {
                match rx.try_recv() {
                    Ok(Probe::Checked(i, ten, msg)) => self.checks[i][ten as usize] = msg,
                    Ok(Probe::Finished) => {
                        self.rx = None;
                        return true;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.rx = None;
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                }
            }
        }
        false
    }
    pub fn scan(&mut self, preferred: &str) {
        if self.busy() {
            return;
        }
        self.checks = vec![["…".into(), "…".into()]; CODECS.len()];
        let order = probe_order(preferred);
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let experiments=self.experiments || cfg!(test);
        let stop = self.stop.clone();
        std::thread::spawn(move || {
            let exe = find_ffmpeg();
            let list = exe
                .as_ref()
                .and_then(|e| {
                    output_interruptible(
                        hidden_command(e).args(["-hide_banner", "-encoders"]),
                        Some(&stop),
                    )
                    .ok()
                })
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
            let check = |c: &str, ten: bool| -> String {
                if experimental(c) && !experiments{return "Disabled".into();}
                let alt=if experimental(c){engine(&Preset{codec:c.into(),..Default::default()})}else{None};
                let Some(exe) = alt.as_ref().or(exe.as_ref()) else {
                    return crate::settings::text("Комплект FFmpeg не найден").into();
                };
                if stop.load(Ordering::Relaxed) {
                    return "Остановлено".into();
                }
                if !experimental(c) && list
                    .as_ref()
                    .is_some_and(|names| !names.split_whitespace().any(|name| name == c))
                {
                    return crate::settings::text("Нет в сборке FFmpeg").into();
                }
                let fmt = if c=="libvvenc" || (ten && cpu(c)) {"yuv420p10le"}else if cpu(c){"yuv420p"}else if ten {
                    "p010le"
                } else if c.ends_with("nvenc") {
                    "yuv420p"
                } else {
                    "nv12"
                };
                let p = Preset {
                    codec: c.into(),
                    cq: 28,
                    ..Default::default()
                };
                let mut cmd = hidden_command(exe);
                if c.ends_with("_vaapi") { cmd.arg("-vaapi_device").arg(va_device()); }
                cmd.args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("testsrc2=size={}:rate=30,format={fmt}{}",if cpu(c){"320x180"}else{"1280x720"},if c.ends_with("_vaapi"){",hwupload"}else{""}),
                    "-frames:v",
                    "4",
                    "-an",
                ])
                .args(options(&p, &format!("+{fmt}")))
                .args(["-f", "null", "-"]);
                let timeout = Arc::new(AtomicBool::new(false));
                let flag = timeout.clone();
                let (done, wait) = mpsc::channel::<()>();
                let cancel = stop.clone();
                std::thread::spawn(move || {
                    for _ in 0..100 {
                        if wait.recv_timeout(Duration::from_millis(100)).is_ok() {
                            return;
                        }
                        if cancel.load(Ordering::Relaxed) {
                            break;
                        }
                    }
                    flag.store(true, Ordering::Relaxed);
                });
                let result = output_interruptible(&mut cmd, Some(&timeout));
                let _ = done.send(());
                match result {
                    Ok(o) if o.status.success() => String::new(),
                    Ok(o) => {
                        let e = String::from_utf8_lossy(&o.stderr);
                        if e.contains("Driver does not support the required nvenc API version") {
                            let hint = if crate::settings::english() {
                                "NVENC API mismatch. Use a compatible FFmpeg build (Pascal: API 13.0, driver 580)."
                            } else {
                                "Версии NVENC несовместимы. Нужна совместимая сборка FFmpeg (Pascal — API 13.0, драйвер 580)."
                            };
                            format!("{} {}", hint, e.lines().find(|l| l.contains("Required:")).unwrap_or(""))
                        } else if e.contains("Unknown encoder") {
                            crate::settings::text("Нет в сборке FFmpeg").into()
                        } else {
                            crate::local_format!("Сбой запуска • {}","{nwb_part0} {}",[nwb_part0="Launch failed •"],
                                e.chars().take(360).collect::<String>()
                            )
                        }
                    }
                    Err(e) => {
                        if timeout.load(Ordering::Relaxed) {
                            crate::settings::text("Истекло время проверки").into()
                        } else {
                            e.to_string()
                        }
                    }
                }
            };
            for i in order {
                for ten in [false, true] {
                    if stop.load(Ordering::Relaxed) { return; }
                    let msg = check(CODECS[i], ten);
                    if tx.send(Probe::Checked(i, ten, msg)).is_err() { return; }
                }
            }
            let _ = tx.send(Probe::Finished);
        });
    }
    pub fn ui(&mut self, ui: &mut eframe::egui::Ui) {
        ui.label(crate::settings::text("Проба кодирования 1280 × 720 • 30 к/с"));
        if self.busy() {
            ui.spinner();
            return;
        }
        eframe::egui::Grid::new("capabilities")
            .striped(true)
            .show(ui, |ui| {
                ui.label(crate::settings::text("Кодировщик"));
                ui.label(crate::settings::text("8 бит"));
                ui.label(crate::settings::text("10 бит"));
                ui.end_row();
                for (c, row) in CODECS.iter().zip(&self.checks) {
                    if experimental(c) && !self.experiments{continue;}
                    ui.label(label(c));
                    for msg in row {
                        if msg.is_empty() {
                            ui.label(crate::settings::text("Доступен"));
                        } else {
                            ui.weak(if msg.starts_with(crate::settings::text("Сбой")) {
                                crate::settings::text("Недоступен")
                            } else {
                                msg
                            })
                            .on_hover_text(msg);
                        }
                    }
                    ui.end_row();
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_encoder_ready_before_scan_finishes() {
        let i = probe_order("hevc_qsv")[0];
        assert_eq!(CODECS[i], "hevc_qsv");
        let (tx, rx) = mpsc::channel();
        let mut h = Hardware::default();
        h.rx = Some(rx);
        h.checks = vec![["…".into(),"…".into()]; CODECS.len()];
        tx.send(Probe::Checked(i, false, String::new())).unwrap();
        assert!(!h.poll() && h.busy());
        let mut depth = Depth::default();
        assert!(depth.allows(&h, "hevc_qsv"));
        assert!(!depth.allows(&h, "hevc_nvenc"));
        depth.preserve = true;
        depth.ten = true;
        assert!(!depth.allows(&h, "hevc_qsv"));
        tx.send(Probe::Checked(i, true, String::new())).unwrap();
        tx.send(Probe::Finished).unwrap();
        assert!(h.poll() && !h.busy());
        assert!(depth.allows(&h, "hevc_qsv"));
    }
    #[test]
    fn profiles_and_gates() {
        let mut hw = Hardware::default();
        hw.checks = vec![["no".into(), "no".into()]; 6];
        hw.checks[2][0].clear();
        assert!(hw.ok("hevc_qsv", false));
        assert!(!hw.ok("hevc_qsv", true));
        for c in CODECS {
            let mut p = Preset {
                codec: c.into(),
                cq: 36,
                ..Default::default()
            };
            p.normalize();
            assert_eq!(p.codec, c);
            let a = options(&p, "p010le");
            assert!(a.contains(&c.to_owned()));
            assert_eq!(a.contains(&"-cq:v:0".to_owned()), c.ends_with("_nvenc"));
            assert_eq!(
                a.contains(&"-global_quality:v:0".to_owned()),
                c.ends_with("_qsv") || c=="av1_vaapi"
            );
            assert_eq!(a.contains(&"-qp_i:v:0".to_owned()), c.ends_with("_amf"));
        }
    }
    #[test]
    #[ignore = "requires FFmpeg"]
    fn actual_scan() {
        let mut h = Hardware::default();
        h.scan("hevc_nvenc");
        for _ in 0..1300 {
            if h.poll() {
                assert_eq!(h.checks.len(), CODECS.len());
                eprintln!("{:?}", h.checks);
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("hardware scan timeout");
    }
}

#[derive(Default)]
pub struct Depth {
    paths: Vec<std::path::PathBuf>,
    rx: Option<mpsc::Receiver<(bool,u32,f64)>>,
    pub preserve:bool,
    pub limit:(u32,f64),
    stop: Arc<AtomicBool>,
    ten: bool,
}
impl Drop for Depth {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
impl Depth {
    pub fn update(&mut self, paths: &[std::path::PathBuf]) {
        if self.paths != paths {
            *self = Self::default();
            self.paths = paths.to_vec();
            if paths.is_empty() {
                return;
            }
            let (tx, rx) = mpsc::channel();
            self.rx = Some(rx);
            let list = self.paths.clone();
        let stop = self.stop.clone();
            std::thread::spawn(move || {
                let Some(probe) = find_ffprobe(find_ffmpeg().as_deref()) else {
                    return;
                };
                let mut limits=(false,16384u32,240f64);
                for path in list {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    if let Ok(info) = probe_media_interruptible(&path, &probe, Some(&stop))
                    {
                        let (w,h)=info.display_dimensions();
                        limits.0 |= info.pix_fmt.contains("10");
                        limits.1=limits.1.min((w.min(h)/2.).round() as u32*2);
                        limits.2=limits.2.min(info.fps);
                    } else { limits.1=0;limits.2=0.; }
                }
                let _ = tx.send(limits);
            });
        }
        self.poll();
    }
    pub fn poll(&mut self){
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok((ten,w,f)) => {
                    self.limit=(w,f);
                    self.ten = ten;
                    self.rx = None
                }
                Err(mpsc::TryRecvError::Disconnected) => self.rx = None,
                _ => {}
            }
        }
    }
    pub fn busy(&self) -> bool {
        self.rx.is_some()
    }
    pub fn allows(&self, hw: &Hardware, c: &str) -> bool {
        hw.ok(c, false) && (!self.preserve || !self.ten || hw.ok(c, true))
    }
}
