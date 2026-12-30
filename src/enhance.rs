// Run the independently installed upstream CLI. Keep models and runtime together.
mod parallel;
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
    end_adjust: f64,
    last_gap: f64,
    select_rate: Option<String>,
    codec: String,
    dual: Option<parallel::Layout>,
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
    Ok(Some(Prepared::new(source, p, m, factor, mul)))
}

impl Prepared {
    fn new(source: &Path, p: &Preset, m: &MediaInfo, factor: u32, mul: u32) -> Self {
        let intermediate = m.fps * mul as f64;
        let last_gap = (mul - 1) as f64 / intermediate;
        let (_, _, fps) = media::selected_output_params(p, m);
        // RIFE emits an integer multiple. Keep the final cadence before the
        // spatial model, but never move frame selection across a trim or retime.
        let select_rate = (factor > 1
            && mul > 1
            && fps + 0.0001 < intermediate
            && p.cuts.is_empty()
            && p.fx.speed == 1.)
            .then(|| media::rate_arg(fps));
        Self {
            source: source.to_owned(),
            mul,
            factor,
            anime: p.anime,
            end_adjust: m.video_duration - last_gap - 0.4 / intermediate,
            last_gap,
            dual: (p.upscale_streams == 2 && parallel::Layout::eligible(m, factor)).then(|| parallel::Layout {
                w: m.width, h: m.height, scale: factor,
                rate: select_rate.clone().unwrap_or_else(|| media::rate_arg(intermediate)),
            }),
            select_rate,
            codec: p.codec.clone(),
        }
    }

    // RIFE emits (frames-1)*multiplier+1 frames. Extend only the last
    // frame's display time, exactly once, in the graph doing frame selection.
    fn extend_tail(&self, origin: f64) -> String {
        format!(
            "setpts=PTS+gte(T\\,{:.9})*{:.9}/TB,",
            self.end_adjust - origin,
            self.last_gap
        )
    }

    pub fn final_timing(&self, origin: f64, reaches_end: bool) -> String {
        if self.select_rate.is_none() && self.last_gap > 0. && reaches_end {
            self.extend_tail(origin)
        } else {
            String::new()
        }
    }
}

// Each OS pipe applies backpressure. Keep child handles until the final encoder
// succeeds, and reap every stage on cancellation, broken pipes or spawn errors.
#[derive(Default)]
pub struct Pipeline(
    Vec<(&'static str, Child)>,
    Vec<std::thread::JoinHandle<String>>,
    Vec<std::thread::JoinHandle<Result<()>>>,
);

fn drain(mut pipe: impl std::io::Read + Send + 'static) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut tail = Vec::new();
        let mut buf = [0; 4096];
        while let Ok(n) = pipe.read(&mut buf) {
            if n == 0 {
                break;
            }
            #[cfg(test)]
            eprint!("{}", String::from_utf8_lossy(&buf[..n]));
            tail.extend_from_slice(&buf[..n]);
            if tail.len() > 8192 {
                tail.drain(..tail.len() - 8192);
            }
        }
        String::from_utf8_lossy(&tail).into_owned()
    })
}
impl Drop for Pipeline {
    fn drop(&mut self) {
        for (_, child) in self.0.iter_mut().rev() {
            let _ = child.kill();
        }
        for (_, child) in &mut self.0 {
            let _ = child.wait();
        }
        for task in self.2.drain(..) {
            let _ = task.join();
        }
    }
}
impl Pipeline {
    pub fn diagnostics(&mut self) -> String {
        for (_, child) in &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
        let mut errors: Vec<_> = self
            .2
            .drain(..)
            .filter_map(|task| task.join().ok()?.err())
            .map(|e| format!("{e:#}"))
            .collect();
        errors.extend(
            self.1
                .drain(..)
                .filter_map(|h| h.join().ok())
                .filter(|s| !s.trim().is_empty()),
        );
        errors.join("\n")
    }
    fn spawn(&mut self, name: &'static str, mut cmd: Command) -> Result<std::process::ChildStdout> {
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context(name)?;
        crate::performance::child(&child);
        self.1.push(drain(child.stderr.take().unwrap()));
        let stream = child.stdout.take().unwrap();
        self.0.push((name, child));
        Ok(stream)
    }
    pub fn finish(&mut self, cancel: &AtomicBool) -> Result<()> {
        // The final FFmpeg process has already drained the stream and exited
        // successfully. Some headless Windows CLI builds leave their console
        // thread running after closing the muxer. Bound only this teardown.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        for (name, child) in self.0.iter_mut().rev() {
            loop {
                ensure!(!cancel.load(std::sync::atomic::Ordering::Relaxed), "Cancelled");
                if let Some(status) = child.try_wait()? {
                    ensure!(status.success(), "Video2X {name}: {status}");
                    break;
                }
                if cfg!(windows) && !name.starts_with("FFmpeg") && std::time::Instant::now() >= deadline {
                    child.kill()?;
                    child.wait()?;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
        for handle in self.2.drain(..) {
            handle
                .join()
                .map_err(|_| anyhow::anyhow!("Video2X pipe thread failed"))??;
        }
        Ok(())
    }
}

// All intermediate video stays in bounded OS pipes. YUV420P at 4K takes
// ~12 MiB per frame. Avoid per-frame FFV1 work and frame-thread backlogs.
fn raw_pipe(cmd: &mut Command, bare: bool) {
    cmd.args([
        "-map",
        "0:V:0",
        "-map_metadata",
        "-1",
        "-map_chapters",
        "-1",
        "-pix_fmt",
        "yuv420p",
        "-c:v",
        "rawvideo",
        "-threads:v",
        "1",
        "-fps_mode",
        "passthrough",
        "-f",
        if bare { "rawvideo" } else { "matroska" },
        "pipe:1",
    ]);
}

fn discrete_device(list: &str, codec: &str) -> Option<u32> {
    let mut current = None;
    let mut first = None;
    for line in list.lines().map(str::trim) {
        if let Some((id, name)) = line.split_once(". ") {
            if let Ok(index) = id.parse::<u32>() {
                current = Some((index, name.to_ascii_lowercase()));
                continue;
            }
        }
        if let Some(kind) = line.strip_prefix("Type:") {
            if let Some((index, name)) = current.take() {
                if !kind.trim().to_ascii_lowercase().starts_with("discrete") {
                    continue;
                }
                first.get_or_insert(index);
                if (codec.ends_with("_nvenc") && name.contains("nvidia"))
                    || (codec.ends_with("_amf") && name.contains("amd"))
                    || (codec.ends_with("_qsv") && name.contains("intel"))
                {
                    return Some(index);
                }
            }
        }
    }
    first
}

fn preferred_device(exe: &Path, base: &Path, codec: &str, cancel: &AtomicBool) -> Option<u32> {
    // Use Video2X's own enumeration. Vulkan indices need not match CUDA.
    let output = media::output_interruptible(
        hidden_command(exe).current_dir(base).arg("--list-devices"),
        Some(cancel),
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    discrete_device(&String::from_utf8_lossy(&output.stdout), codec)
        .or_else(|| discrete_device(&String::from_utf8_lossy(&output.stderr), codec))
}

pub fn supports_parallel(m: &MediaInfo, scale: u32) -> bool {
    parallel::Layout::eligible(m, scale)
}

pub fn streams_label() -> &'static str {
    pick("Потоки апскейла", "Upscaling streams")
}

fn enough_memory(data: &str) -> bool {
    let mut lines = data.lines().filter(|s| !s.trim().is_empty());
    let Some(line) = lines.next() else { return false };
    if lines.next().is_some() {
        return false;
    }
    let Some((total, free)) = line.split_once(',') else {
        return false;
    };
    total.trim().parse::<u32>().is_ok_and(|v| v >= 8000)
        && free.trim().parse::<u32>().is_ok_and(|v| v >= 6144)
}

pub fn streams(p: &Preset, m: &MediaInfo, cancel: &AtomicBool) -> u8 {
    if !parallel::Layout::eligible(m, plan(p, m).0) {
        return 1;
    }
    match p.upscale_streams {
        2 => return 2,
        0 if p.codec.ends_with("_nvenc") => {}
        _ => return 1,
    }
    let Ok(data) = media::output_interruptible(
        hidden_command(crate::monitor::smi()).args([
            "--query-gpu=memory.total,memory.free",
            "--format=csv,noheader,nounits",
        ]),
        Some(cancel),
    ) else {
        return 1;
    };
    if data.status.success() && enough_memory(&String::from_utf8_lossy(&data.stdout)) {
        2
    } else {
        1
    }
}

impl Prepared {
    pub fn input_args(&self, args: &mut Vec<String>) {
        args.push("-nostdin".into());
        if let Some(layout) = &self.dual {
            layout.input_args(args);
        } else {
            args.extend(["-f".into(), "matroska".into(), "-i".into(), "pipe:0".into()]);
        }
    }

    fn upscaler(&self) -> &'static str {
        if self.anime { "realesrgan" } else { "realcugan" }
    }

    fn processor(
        &self,
        stage: &str,
        n: u32,
        device: Option<u32>,
        dest: &str,
        codec: &str,
    ) -> Result<Command> {
        let (exe, base) = paths(&dir()?);
        #[cfg(windows)]
        let (mut cmd, src) = (hidden_command(&exe), "pipe:0");
        // On Linux the CLI reads hotkeys from stdin even with --no-progress.
        // Pass a separate fd to libavformat. No filenames enter shell text.
        #[cfg(not(windows))]
        let (mut cmd, src) = {
            let mut c = hidden_command("/bin/sh");
            c.args(["-c", r#"exec "$@" 3<&0 </dev/null"#, "video2x"])
                .arg(&exe);
            (c, "/dev/fd/3")
        };
        cmd.current_dir(&base).args([
            "--no-progress",
            "--log-level",
            "error",
            "-i",
            src,
            "-o",
            dest,
            "--no-copy-streams",
            "-c",
            codec,
            "--thread-count",
            "1",
            "--pix-fmt",
            "yuv420p",
            "-p",
            stage,
        ]);
        if let Some(id) = device {
            cmd.arg("-d").arg(id.to_string());
        }
        match stage {
            "rife" => cmd.args(["--rife-model", "rife-v4.6", "-t", "25", "-m"]),
            "realcugan" => cmd.args(["--realcugan-model", "models-se", "-s"]),
            _ => cmd.args(["--realesrgan-model", "realesr-animevideov3", "-s"]),
        }
        .arg(n.to_string());
        Ok(cmd)
    }

    fn stage(
        &self,
        group: &mut Pipeline,
        stage: &'static str,
        n: u32,
        device: Option<u32>,
        input: Stdio,
        _cancel: &AtomicBool,
    ) -> Result<Stdio> {
        #[cfg(windows)]
        let channel = crate::win_stream::Channel::new("mkv")?;
        #[cfg(windows)]
        let dest = channel.path.as_str();
        #[cfg(not(windows))]
        let dest = "pipe:1.mkv";
        let mut cmd = self.processor(stage, n, device, dest, "rawvideo")?;
        cmd.stdin(input);
        #[cfg(not(windows))]
        {
            Ok(group.spawn(stage, cmd)?.into())
        }
        #[cfg(windows)]
        {
            let mut child = cmd
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .context(stage)?;
            crate::performance::child(&child);
            group.1.push(drain(child.stdout.take().unwrap()));
            group.1.push(drain(child.stderr.take().unwrap()));
            group.0.push((stage, child));
            match channel.connect(&mut group.0.last_mut().unwrap().1, _cancel) {
                Ok(stream) => Ok(stream.into()),
                Err(e) => anyhow::bail!("Video2X {stage}: {e}\n{}", group.diagnostics()),
            }
        }
    }

    pub fn stream(&self, ffmpeg: &Path, cancel: &AtomicBool) -> Result<(Pipeline, Stdio)> {
        let (exe, base) = paths(&dir()?);
        let mut group = Pipeline::default();
        let device = preferred_device(&exe, &base, &self.codec, cancel);
        ensure!(!cancel.load(std::sync::atomic::Ordering::Relaxed), "Cancelled");
        // Decode B-frames once. Only split the spatial model, never RIFE.
        let mut cmd = hidden_command(ffmpeg);
        cmd.stdin(Stdio::null())
            .args(["-nostdin", "-v", "error", "-xerror", "-noautorotate", "-i"])
            .arg(&self.source);
        raw_pipe(&mut cmd, self.dual.is_some() && self.mul == 1);
        let mut input = group.spawn("FFmpeg input", cmd)?;
        if self.mul > 1 {
            let rife = self.stage(&mut group, "rife", self.mul, device, input.into(), cancel)?;
            if self.select_rate.is_none() && self.dual.is_none() {
                let result = if self.factor > 1 {
                    self.stage(&mut group, self.upscaler(), self.factor, device, rife, cancel)?
                } else {
                    rife
                };
                return Ok((group, result));
            }
            let mut filter = hidden_command(ffmpeg);
            filter.stdin(rife).args([
                "-nostdin", "-v", "error", "-xerror", "-f", "matroska", "-i", "pipe:0",
            ]);
            if let Some(rate) = &self.select_rate {
                filter
                    .arg("-vf")
                    .arg(format!("setpts=PTS-STARTPTS,{}fps={rate}", self.extend_tail(0.)));
            }
            raw_pipe(&mut filter, self.dual.is_some());
            input = group.spawn("FFmpeg frame selection", filter)?;
        }
        let output = if let Some(layout) = &self.dual {
            parallel::start(self, &mut group, input, layout, device, cancel)?
        } else {
            self.stage(
                &mut group,
                self.upscaler(),
                self.factor,
                device,
                input.into(),
                cancel,
            )?
        };
        Ok((group, output))
    }
}

#[test]
fn choose_discrete_vulkan_index() {
    let devices = "0. Intel UHD Graphics\r\n\tType: Integrated GPU\r\n\
        1. AMD Radeon RX 6600\n\tType: Discrete GPU\n\tDevice ID: 1234\n\
        2. NVIDIA GeForce RTX 4070 SUPER\n\tType: Discrete GPU\n";
    assert_eq!(discrete_device(devices, "hevc_nvenc"), Some(2));
    assert_eq!(discrete_device(devices, "av1_amf"), Some(1));
    assert_eq!(discrete_device(devices, "libx264"), Some(1));
    assert_eq!(discrete_device("0. llvmpipe\n Type: CPU", "libx264"), None);
    assert_eq!(discrete_device("unknown", "hevc_nvenc"), None);
}

#[test]
fn select_frames_before_4k() {
    let mut m = MediaInfo {
        width: 1920,
        height: 1080,
        fps: 24.,
        video_duration: 10.,
        ..Default::default()
    };
    let mut p = Preset {
        resolution_mode: "2160p".into(),
        fps_mode: "60".into(),
        fps: 60.,
        ..Default::default()
    };
    let program = |p: &Preset, m: &MediaInfo| {
        let (factor, mul) = plan(p, m);
        Prepared::new(Path::new("source.mp4"), p, m, factor, mul)
    };
    let full = program(&p, &m);
    assert_eq!((full.factor, full.mul), (2, 3));
    assert_eq!(full.select_rate.as_deref(), Some("60"));
    assert!(full.final_timing(0., true).is_empty());
    assert!(full.extend_tail(0.).contains("0.027777778"));
    m.fps = 24000. / 1001.;
    assert_eq!(program(&p, &m).select_rate.as_deref(), Some("60"));
    p.cuts.push((0., 1.));
    let cut = program(&p, &m);
    assert!(cut.select_rate.is_none());
    assert!(cut.final_timing(0., false).is_empty());
    assert!(!cut.final_timing(1., true).is_empty());
    p.cuts.clear();
    p.fx.speed = 2.;
    assert!(program(&p, &m).select_rate.is_none());
    p.fx.speed = 1.;
    p.resolution_mode = "source".into();
    assert!(program(&p, &m).select_rate.is_none());
    p.resolution_mode = "2160p".into();
    m.fps = 30.;
    assert!(program(&p, &m).select_rate.is_none());
    p.fps = 30.;
    m.fps = 30000. / 1001.;
    let nominal = program(&p, &m);
    assert_eq!(nominal.mul, 1);
    assert!(nominal.select_rate.is_none());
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
                "testsrc2=size=96x64:rate=4:duration=1",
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
    for (i, anime, fps) in [(0, false, 8.), (1, true, 4.), (2, false, 10.), (3, true, 9.)] {
        let p = Preset {
            codec: codec.into(),
            improve: true,
            upscale_streams: if i==0 {1} else {2},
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
        let count = hidden_command(&probe)
            .args(["-v", "error", "-select_streams", "v:0", "-count_frames",
                "-show_entries", "stream=nb_read_frames", "-of", "csv=p=0"])
            .arg(&output).output()?;
        ensure!(count.status.success());
        assert_eq!(String::from_utf8_lossy(&count.stdout).trim(), fps.to_string());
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

#[test]
fn parallel_limits() {
    assert!(enough_memory("12282, 8412\r\n"));
    assert!(!enough_memory("12282, 6100"));
    assert!(!enough_memory("4096, 3840"));
    assert!(!enough_memory("12282, N/A"));
    assert!(!enough_memory("12282, 10400\n12282, 7200"));
    let mut m = MediaInfo {
        width: 1920,
        height: 1080,
        fps: 24.,
        video_duration: 60.,
        ..Default::default()
    };
    let mut p = Preset {
        resolution_mode: "2160p".into(),
        fps_mode: "60".into(),
        fps: 60.,
        upscale_streams: 2,
        ..Default::default()
    };
    let stop = AtomicBool::new(false);
    assert_eq!(streams(&p, &m, &stop), 2);
    let ai = Prepared::new(Path::new("source.mp4"), &p, &m, 2, 3);
    assert_eq!(ai.dual.unwrap().rate, "60");
    p.upscale_streams = 1;
    assert_eq!(streams(&p, &m, &stop), 1);
    p.upscale_streams = 2;
    m.width = 1921;
    assert_eq!(streams(&p, &m, &stop), 1);
    m.width = 2560;
    m.height = 1440;
    assert_eq!(streams(&p, &m, &stop), 1);
    m.width = 1080;
    m.height = 1920;
    assert_eq!(streams(&p, &m, &stop), 2);
    assert_eq!(serde_json::from_str::<Preset>("{}").unwrap().upscale_streams, 0);
}

#[test]
#[ignore = "Video2X and Vulkan. Compare the output before lossy encoding."]
fn compare_spatial_streams() -> Result<()> {
    let ff = media::find_ffmpeg().unwrap();
    let probe = media::find_ffprobe(Some(&ff)).unwrap();
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("input.mkv");
    let stop = AtomicBool::new(false);
    ensure!(
        hidden_command(&ff)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=96x64:rate=24",
                "-frames:v",
                "6",
                "-c:v",
                "rawvideo",
                "-threads:v",
                "1"
            ])
            .arg(&path)
            .status()?
            .success()
    );
    let info = media::probe_media(&path, &probe)?;
    let mut reference: Vec<u8> = Vec::new();
    let order = if std::env::var_os("NWB_TEST_REVERSE").is_some() {
        [2, 1]
    } else {
        [1, 2]
    };
    for lanes in order {
        let p = Preset {
            upscale_streams: lanes,
            fps: 60.,
            fps_mode: "60".into(),
            resolution_mode: "custom".into(),
            width: 128,
            height: 128,
            ..Default::default()
        };
        let ai = prepare(&path, &p, &info)?.unwrap();
        assert_eq!(ai.dual.is_some(), lanes == 2);
        let mut args = vec!["-v".into(), "error".into()];
        ai.input_args(&mut args);
        let begin = std::time::Instant::now();
        let (mut group, input) = ai.stream(&ff, &stop)?;
        let result = hidden_command(&ff)
            .stdin(input)
            .args(args)
            .args([
                "-c:v",
                "rawvideo",
                "-threads:v",
                "1",
                "-pix_fmt",
                "yuv420p",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .output()?;
        ensure!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        group.finish(&stop)?;
        let frame_size = 192 * 128 * 3 / 2;
        eprintln!(
            "Streams {lanes}, frames {}, time {:?}",
            result.stdout.len() / frame_size,
            begin.elapsed()
        );
        assert_eq!(result.stdout.len(), 15 * frame_size);
        if reference.is_empty() {
            reference = result.stdout;
        } else {
            for (i, (a, b)) in reference
                .chunks_exact(frame_size)
                .zip(result.stdout.chunks_exact(frame_size))
                .enumerate()
            {
                ensure!(a == b, "Different pixels at frame {i}");
            }
        }
    }
    Ok(())
}
