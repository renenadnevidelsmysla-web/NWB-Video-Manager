// Run the independently installed upstream CLI. Keep models and runtime together.
use crate::{
    media::{self, MediaInfo, hidden_command},
    models::Preset,
    settings::pick,
};
use std::process::{Child, Command, Stdio};
use anyhow::{Context, Result, ensure};
use eframe::egui;
use std::{
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, mpsc},
};
const VERSION: &str = "video2x-6.4.0";
#[cfg(windows)]
const FILE: (&str, &str) = (
    "video2x-windows-amd64.zip",
    "0337b6dcae2bad2fd13e43fbdb73ef728d2f6289f37cc3617e87ac3a1a5cf793",
);
#[cfg(not(windows))]
const FILE: (&str, &str) = (
    "Video2X-x86_64.AppImage",
    "8238fc38325107f0a08a140d069baee3db80c5ac7470b0a516cc683183f5f92d",
);
fn dir() -> Result<PathBuf> {
    Ok(dirs::config_dir()
        .context("No configuration folder")?
        .join("VideoForge")
        .join(VERSION))
}
fn paths(root: &Path) -> (PathBuf, PathBuf) {
    if cfg!(windows) {
        (root.join("video2x.exe"), root.into())
    } else {
        (root.join("usr/bin/video2x"), root.join("usr/share/video2x"))
    }
}
fn complete(root: &Path) -> bool {
    let (exe, base) = paths(root);
    exe.is_file()
        && [
            "rife/rife-v4.6/flownet",
            "realcugan/models-se/up2x-no-denoise",
            "realesrgan/realesr-animevideov3-x2",
        ]
        .iter()
        .all(|m| {
            ["bin", "param"]
                .iter()
                .all(|ext| base.join("models").join(format!("{m}.{ext}")).is_file())
        })
}
fn unpack(archive: &Path, tmp: &Path) -> Result<PathBuf> {
    #[cfg(windows)]
    let hash = hidden_command("certutil.exe")
        .arg("-hashfile")
        .arg(archive)
        .arg("SHA256")
        .output()?;
    #[cfg(not(windows))]
    let hash = hidden_command("sha256sum").arg(archive).output()?;
    ensure!(
        hash.status.success()
            && String::from_utf8_lossy(&hash.stdout)
                .split_whitespace()
                .any(|d| d.eq_ignore_ascii_case(FILE.1)),
        "Video2X SHA256 mismatch"
    );
    #[cfg(windows)]
    let root = {
        let root = tmp.join("bin");
        std::fs::create_dir(&root)?;
        ensure!(
            hidden_command("tar.exe")
                .current_dir(&root)
                .arg("-xf")
                .arg(archive)
                .output()?
                .status
                .success(),
            "Could not extract Video2X"
        );
        root
    };
    #[cfg(not(windows))]
    let root = {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(archive, std::fs::Permissions::from_mode(0o700))?;
        ensure!(
            hidden_command(archive)
                .current_dir(tmp)
                .arg("--appimage-extract")
                .output()?
                .status
                .success(),
            "Could not extract Video2X"
        );
        tmp.join("squashfs-root")
    };
    ensure!(complete(&root), "Missing Video2X components");
    let (exe, base) = paths(&root);
    let list = hidden_command(exe).current_dir(base).arg("-l").output()?;
    ensure!(
        list.status.success() && (!list.stdout.is_empty() || !list.stderr.is_empty()),
        "Video2X: Vulkan driver required"
    );
    Ok(root)
}
fn install() -> Result<()> {
    let dest = dir()?;
    let tmp = tempfile::tempdir_in(dest.parent().unwrap())?;
    let file = tmp.path().join(FILE.0);
    let res = hidden_command(if cfg!(windows) { "curl.exe" } else { "curl" })
        .args([
            "-q",
            "--proto",
            "=https",
            "-fsSL",
            "--retry",
            "2",
            "--max-time",
            "1800",
            "-o",
        ])
        .arg(&file)
        .arg(format!(
            "https://github.com/k4yt3x/video2x/releases/download/6.4.0/{}",
            FILE.0
        ))
        .output()?;
    ensure!(
        res.status.success(),
        "{}",
        String::from_utf8_lossy(&res.stderr)
    );
    let root = unpack(&file, tmp.path())?;
    if dest.exists() {
        std::fs::rename(
            &dest,
            dest.with_file_name(format!("{VERSION}-old-{}", uuid::Uuid::new_v4())),
        )?;
    }
    std::fs::rename(root, dest)?;
    Ok(())
}
pub struct Pack {
    pub installed: bool,
    rx: Option<mpsc::Receiver<Result<()>>>,
    error: String,
}
impl Default for Pack {
    fn default() -> Self {
        Self {
            installed: dir().is_ok_and(|d| complete(&d)),
            rx: None,
            error: String::new(),
        }
    }
}
impl Pack {
    pub fn poll(&mut self) {
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(Ok(())) => {
                    self.installed = true;
                    self.rx = None;
                }
                Ok(Err(e)) => {
                    self.error = format!("{e:#}");
                    self.rx = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.rx = None;
                    self.error = "Download interrupted".into();
                }
                _ => {}
            }
        }
    }
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        ui.strong(pick(
            "Увеличение разрешения и FPS",
            "Upscaling and higher FPS",
        ));
        ui.label("Video2X 6.4.0 · Vulkan · RIFE + Real-CUGAN + Real-ESRGAN");
        if self.installed {
            ui.colored_label(
                crate::palette::current().accent,
                pick("Установлено", "Installed"),
            );
        } else if self.rx.is_some() {
            ui.spinner();
            ui.label(pick("Скачивание и проверка…", "Downloading and verifying…"));
        } else {
            if ui
                .button(format!(
                    "{} · {} MiB",
                    pick("Скачать с GitHub", "Download from GitHub"),
                    if cfg!(windows) { 188 } else { 221 }
                ))
                .clicked()
            {
                self.error.clear();
                let (tx, rx) = mpsc::channel();
                self.rx = Some(rx);
                std::thread::spawn(move || {
                    let _ = tx.send(install());
                });
            }
        }
        if !self.error.is_empty() {
            ui.label(&self.error);
        }
    }
}

#[derive(Clone)]
pub struct Prepared {
    source: PathBuf,
    mul: u32,
    anime: bool,
    pub factor: u32,
    pub end_adjust: f64,
    pub last_gap: f64,
}
pub fn limit(p: &mut Preset, (side, rate): (u32, f64)) -> bool {
    if p.copy_video {
        return false;
    }
    let mut changed = false;
    let size = match p.resolution_mode.as_str() {
        "source" => 0,
        "custom" => p.width.min(p.height),
        s => s
            .split('x')
            .next_back()
            .unwrap_or("")
            .trim_end_matches('p')
            .parse()
            .unwrap_or(0),
    };
    if size > side {
        p.resolution_mode = "source".into();
        changed = true;
    }
    if p.fps_mode != "source" && media::effective_fps(rate,p.fps_mode.parse::<f64>().unwrap_or(p.fps)) > rate + 0.0001 {
        p.fps_mode = "source".into();
        changed = true;
    }
    changed
}
#[test]
fn mixed_inputs_limits() {
    let mut p = Preset {
        resolution_mode: "1080p".into(),
        fps_mode: "60".into(),
        ..Default::default()
    };
    assert!(limit(&mut p, (720, 59.94)));
    assert_eq!((&*p.resolution_mode, &*p.fps_mode), ("source", "source"));
    p.resolution_mode = "custom".into();
    p.width = 720;
    p.height = 1280;
    p.fps_mode = "custom".into();
    p.fps = 23.976;
    assert!(!limit(&mut p, (720, 24.)));
    assert!(limit(&mut p, (720, 23.975)));
}
pub fn plan(p: &Preset, m: &MediaInfo) -> (u32, u32) {
    if p.copy_video {
        return (1, 1);
    }
    let (a, b) = p.fx.geometry(m);
    let (w, h, f) = media::selected_output_params(p, m);
    let scale = if p.resolution_mode != "source" && w.min(h) > ((a.min(b) / 2.).round() as u32 * 2)
    {
        ((w.min(h) as f64 / a.min(b)).ceil() as u32).clamp(2, 4)
    } else {
        1
    };
    let rate = if p.fps_mode != "source" && f > m.fps + 0.0001 {
        (f / m.fps.max(0.01) - 0.000001).ceil().max(2.) as u32
    } else {
        1
    };
    (scale, rate)
}
pub fn prepare(
    source: &Path,
    p: &Preset,
    m: &MediaInfo,
) -> Result<Option<Prepared>> {
    let (factor, mul) = plan(p, m);
    if (factor, mul) == (1, 1) {
        return Ok(None);
    }
    let root = dir()?;
    ensure!(
        complete(&root),
        "{}",
        pick(
            "Для увеличения FPS или разрешения скачайте Video2X в настройках.",
            "Download Video2X in Settings to increase FPS or resolution."
        )
    );
    ensure!(
        !matches!(m.color_transfer.as_str(), "smpte2084" | "arib-std-b67")
            && !m.pix_fmt.contains("10")
            && !m.pix_fmt.contains("12"),
        "{}",
        pick(
            "Нейрообработка доступна только для SDR 8 бит.",
            "AI enhancement requires 8-bit SDR."
        )
    );
    let last_gap = (mul-1) as f64 / (m.fps * mul as f64);
    Ok(Some(Prepared{
        source:source.to_owned(),mul,factor,anime:p.anime,
        end_adjust:m.video_duration-last_gap-0.4/(m.fps*mul as f64),
        last_gap,
    }))
}

// Each OS pipe applies backpressure. Keep child handles until the final encoder
// succeeds, and reap every stage on cancellation, broken pipes or spawn errors.
#[derive(Default)]
pub struct Pipeline(Vec<(&'static str,Child)>, Vec<std::thread::JoinHandle<String>>);

fn drain(mut pipe:impl std::io::Read+Send+'static)->std::thread::JoinHandle<String>{
    std::thread::spawn(move||{
        let mut tail=Vec::new();
        let mut buf=[0;4096];
        while let Ok(n)=pipe.read(&mut buf){
            if n==0{break;}
            #[cfg(test)] eprint!("{}",String::from_utf8_lossy(&buf[..n]));
            tail.extend_from_slice(&buf[..n]);
            if tail.len()>8192{tail.drain(..tail.len()-8192);}
        }
        String::from_utf8_lossy(&tail).into_owned()
    })
}
impl Drop for Pipeline {
    fn drop(&mut self){
        for (_,child) in self.0.iter_mut().rev(){let _=child.kill();}
        for (_,child) in &mut self.0{let _=child.wait();}
    }
}
impl Pipeline {
    pub fn diagnostics(&mut self)->String{
        for (_,child) in &mut self.0{let _=child.kill();let _=child.wait();}
        self.1.drain(..).filter_map(|h|h.join().ok()).filter(|s|!s.trim().is_empty()).collect::<Vec<_>>().join("\n")
    }
    fn spawn(&mut self,name:&'static str,mut cmd:Command)->Result<Stdio>{
        let mut child=cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().context(name)?;
        self.1.push(drain(child.stderr.take().unwrap()));
        let stream=child.stdout.take().unwrap();
        self.0.push((name,child));
        Ok(stream.into())
    }
    pub fn finish(&mut self,cancel:&AtomicBool)->Result<()>{
        // The final FFmpeg process has already drained the stream and exited
        // successfully. Some headless Windows CLI builds leave their console
        // thread running after closing the muxer. Bound only this teardown.
        let deadline=std::time::Instant::now()+std::time::Duration::from_secs(3);
        for (name,child) in self.0.iter_mut().rev(){
            loop{
                ensure!(!cancel.load(std::sync::atomic::Ordering::Relaxed),"Cancelled");
                if let Some(status)=child.try_wait()? {
                    ensure!(status.success(),"Video2X {name}: {status}");
                    break;
                }
                if cfg!(windows) && *name!="FFmpeg input" && std::time::Instant::now()>=deadline{
                    child.kill()?;
                    child.wait()?;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
        Ok(())
    }
}
impl Prepared{
pub fn stream(&self,ffmpeg:&Path,_cancel:&AtomicBool)->Result<(Pipeline,Stdio)>{
    let (exe,base)=paths(&dir()?);
    let mut group=Pipeline::default();
    // Decode B-frames in FFmpeg so Video2X always gets intra-only pictures.
    let mut cmd=hidden_command(ffmpeg);
    cmd.stdin(Stdio::null()).args(["-nostdin","-v","error","-xerror","-noautorotate","-i"])
       .arg(&self.source).args(["-map","0:V:0","-map_metadata","-1","-map_chapters","-1",
       "-pix_fmt","yuv420p","-c:v","rawvideo","-threads:v","1","-fps_mode","passthrough",
       "-f","matroska","pipe:1"]);
    let mut input=group.spawn("FFmpeg input",cmd)?;
    let (mul,factor)=(self.mul,self.factor);
    for (stage, n) in [
        ("rife", mul),
        (if self.anime { "realesrgan" } else { "realcugan" }, factor),
    ] {
        if n == 1 {
            continue;
        }
        #[cfg(windows)]
        let (mut cmd,src)=(hidden_command(&exe),"pipe:0");
        // On Linux the CLI reads hotkeys from stdin even with --no-progress.
        // Pass a separate fd to libavformat. No filenames enter shell text.
        #[cfg(not(windows))]
        let (mut cmd,src)={
            let mut c=hidden_command("/bin/sh");
            c.args(["-c",r#"exec "$@" 3<&0 </dev/null"#,"video2x"]).arg(&exe);
            (c,"/dev/fd/3")
        };
        #[cfg(windows)]
        let channel=crate::win_stream::Channel::new()?;
        #[cfg(windows)]
        let dest=channel.path.as_str();
        #[cfg(not(windows))]
        let dest="pipe:1.mkv";
        cmd.current_dir(&base).stdin(input)
            .args(["--no-progress","--log-level","error","-i",src,"-o",dest])
            .args([
                "--no-copy-streams",
                "-c",
                "ffv1",
                "--pix-fmt",
                "yuv420p",
                "-p",
                stage,
            ]);
        match stage {
            "rife" => {
                cmd.args(["--rife-model", "rife-v4.6", "-t", "25", "-m"])
                    .arg(n.to_string());
            }
            "realcugan" => {
                cmd.args(["--realcugan-model", "models-se", "-s"])
                    .arg(n.to_string());
            }
            _ => {
                cmd.args(["--realesrgan-model", "realesr-animevideov3", "-s"])
                    .arg(n.to_string());
            }
        }
        #[cfg(not(windows))]
        {input=group.spawn(stage,cmd)?;}
        #[cfg(windows)]
        {
            #[cfg(test)] eprintln!("starting {stage}");
            let mut child=cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().context(stage)?;
            group.1.push(drain(child.stdout.take().unwrap()));
            group.1.push(drain(child.stderr.take().unwrap()));
            group.0.push((stage,child));
            input=match channel.connect(&mut group.0.last_mut().unwrap().1,_cancel){
                Ok(stream)=>{#[cfg(test)] eprintln!("connected {stage}");stream},
                Err(e)=>anyhow::bail!("Video2X {stage}: {e}\n{}",group.diagnostics())
            };
        }
    }
    Ok((group,input))
}
}

#[test]
#[ignore = "Vulkan and Video2X package"]
fn enhance_export() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let ff = media::find_ffmpeg().unwrap();
    let probe = media::find_ffprobe(Some(&ff)).unwrap();
    let codec=if cfg!(windows){"mpeg4"}else{"libx264"};
    let path = tmp.path().join("sample.mp4");
    ensure!(
        hidden_command(&ff)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=96x64:rate=5:duration=1",
                "-f",
                "lavfi",
                "-i",
                "sine=duration=1",
                "-c:v",
                codec,
                "-bf",
                "3",
                "-c:a",
                "aac"
            ])
            .arg(&path)
            .status()?
            .success()
    );
    for (i, anime, fps) in [(0, false, 10.), (1, true, 5.)] {
        let p = Preset {
            codec: codec.into(),
            improve: true,
            fps_mode: "custom".into(),
            fps,
            resolution_mode: "custom".into(),
            width: 128,
            height: 128,
            anime,
            ..Default::default()
        };
        let output = tmp.path().join(format!("test{i}.mp4"));
        let cancel=std::sync::Arc::new(AtomicBool::new(false));
        let flag=cancel.clone();
        let (done,wait)=mpsc::channel::<()>();
        std::thread::spawn(move||{
            if wait.recv_timeout(std::time::Duration::from_secs(180)).is_err(){
                flag.store(true,std::sync::atomic::Ordering::Relaxed);
            }
        });
        eprintln!("test export {i}");
        media::run_encode(
            &ff,
            &probe,
            &path,
            &p,
            &output,
            &cancel,
            || {},
            |progress, _| eprintln!("encoded {progress}%"),
        )?;
        let _=done.send(());
        let info = media::probe_media(&output, &probe)?;
        assert_eq!((info.width, info.height), (192, 128));
        assert_eq!(info.audio_streams.len(), 1);
        assert!((info.video_duration - 1.).abs() < 0.01, "{info:?}");
        assert!((info.fps - fps).abs() < 0.01);
    }
    Ok(())
}

#[test]
#[ignore = "Video2X archive and Vulkan"]
fn verify_model_install() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let pack = tmp.path().join(FILE.0);
    std::fs::copy(std::env::var("NWB_VIDEO2X")?, &pack)?;
    let root = unpack(&pack, tmp.path())?;
    ensure!(complete(&root));
    Ok(())
}

pub fn red()->egui::Color32{
    if crate::palette::ink()==egui::Color32::WHITE {
        egui::Color32::from_rgb(255,111,111)
    }else{
        egui::Color32::from_rgb(180,23,35)
    }
}
pub fn notice((scale,rate):(u32,u32))->Option<&'static str>{
    match (scale>1,rate>1){
        (true,true)=>Some(pick("Апскейл + интерполяция","Upscaling + interpolation")),
        (true,false)=>Some(pick("Апскейл","Upscaling")),
        (false,true)=>Some(pick("Интерполяция кадров","Frame interpolation")),
        _=>None,
    }
}
#[test]
fn enhancement_activation(){
    let mut m=MediaInfo{width:1080,height:1920,fps:30.,..Default::default()};
    let mut p=Preset::default();
    for (mode,fps,want) in [("source",30.,(1,1)),("720p",24.,(1,1)),("1080p",30.,(1,1)),
        ("1080p",60.,(1,2)),("2160p",30.,(2,1)),("2160p",60.,(2,2))]{
        p.resolution_mode=mode.into();p.fps_mode="custom".into();p.fps=fps;
        assert_eq!(plan(&p,&m),want);
        assert_eq!(notice(want).is_some(),want!=(1,1));
    }
    m.width=2160;m.height=3840;m.fps=60.;
    assert_eq!(plan(&p,&m),(1,1));
    p.fps=30.;
    for source in [29.97,30000./1001.,30.]{
        m.fps=source;
        assert_eq!(plan(&p,&m),(1,1));
        assert_eq!(media::selected_output_params(&p,&m).2,source);
        assert!(!limit(&mut p,(2160,source)));
    }
    m.fps=29.;
    assert_eq!(plan(&p,&m),(1,2));
    p.copy_video=true;
    assert_eq!(plan(&p,&m),(1,1));
}

#[test]
#[ignore="FFmpeg with libx264"]
fn preserve_nominal_thirty()->Result<()>{
    let tmp=tempfile::tempdir()?;
    let ff=media::find_ffmpeg().unwrap();
    let probe=media::find_ffprobe(Some(&ff)).unwrap();
    for (n,rate) in ["30000/1001","2997/100","30/1"].iter().enumerate(){
        let src=tmp.path().join(format!("{n}.mp4"));
        let out=tmp.path().join(format!("out{n}.mp4"));
        ensure!(hidden_command(&ff).args(["-v","error","-f","lavfi","-i",&format!("testsrc2=size=128x72:rate={rate}"),"-frames:v","45","-c:v","libx264"]).arg(&src).status()?.success());
        let p=Preset{codec:"libx264".into(),fps_mode:"30".into(),fps:30.,..Default::default()};
        media::run_encode(&ff,&probe,&src,&p,&out,&AtomicBool::new(false),||{},|_,_|{})?;
        let result=hidden_command(&probe).args(["-v","error","-select_streams","v:0","-show_entries","stream=avg_frame_rate,nb_frames","-of","json"]).arg(&out).output()?;
        let data:serde_json::Value=serde_json::from_slice(&result.stdout)?;
        assert_eq!(data["streams"][0]["avg_frame_rate"],*rate);
        assert_eq!(data["streams"][0]["nb_frames"],"45");
    }
    Ok(())
}
