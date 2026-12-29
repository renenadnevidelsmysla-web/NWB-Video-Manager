// Run the independently installed upstream CLI. Keep models and runtime together.
use crate::{
    media::{self, MediaInfo, hidden_command, output_interruptible},
    models::Preset,
    settings::pick,
};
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
            ui.weak(pick(
                "Требуются Vulkan, SDR 8 бит и место для временных файлов. На Windows одна минута 1080p60 может занять более 11 ГБ.",
                "Requires Vulkan, 8-bit SDR and temporary space. One minute of 1080p60 can exceed 11 GB on Windows.",
            ));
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
    pub file: PathBuf,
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
    if p.fps_mode != "source" && p.fps_mode.parse::<f64>().unwrap_or(p.fps) > rate + 0.0001 {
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
    ffmpeg: &Path,
    probe: &Path,
    tmp: &Path,
    cancel: &AtomicBool,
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
    let (exe, base) = paths(&root);
    // Video2X 6.4 does not flush reordered decoder frames at EOF. Feed it
    // an intra-only input to keep the tail, even for H.264/HEVC B-frames.
    let mut input = tmp.join("nwb-intra.mkv");
    let mut cmd = hidden_command(ffmpeg);
    cmd.args(["-nostdin", "-v", "error", "-xerror", "-noautorotate", "-i"])
        .arg(source)
        .args([
            "-map",
            "0:V:0",
            "-map_metadata",
            "-1",
            "-map_chapters",
            "-1",
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            if cfg!(windows) { "rawvideo" } else { "ffv1" },
            "-threads:v",
            "1",
            "-fps_mode",
            "passthrough",
        ])
        .arg(&input);
    let result = output_interruptible(&mut cmd, Some(cancel))?;
    ensure!(
        result.status.success(),
        "Video2X input: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    for (stage, n) in [
        ("rife", mul),
        (if p.anime { "realesrgan" } else { "realcugan" }, factor),
    ] {
        if n == 1 {
            continue;
        }
        let out = tmp.join(format!("nwb-{stage}.mkv"));
        let mut cmd = hidden_command(&exe);
        cmd.current_dir(&base)
            .args(["--no-progress", "--log-level", "error", "-i"])
            .arg(&input)
            .arg("-o")
            .arg(&out)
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
        let result = output_interruptible(&mut cmd, Some(cancel))?;
        ensure!(
            result.status.success(),
            "Video2X {stage}: {} {}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        std::fs::remove_file(&input)?;
        input = out;
    }
    let out = media::probe_media_interruptible(&input, probe, Some(cancel))?;
    let gap = m.video_duration - out.video_duration;
    ensure!(
        out.width == m.width * factor
            && out.height == m.height * factor
            && gap.abs() < 1. / m.fps.max(1.) + 0.015
            && (out.fps - m.fps * mul as f64).abs() < 0.1,
        "Video2X: {}",
        pick(
            "Несовпадение геометрии или таймингов. Проверьте постоянство FPS.",
            "Geometry or timing mismatch. Check for variable FPS."
        )
    );
    Ok(Some(Prepared {
        file: input,
        factor,
        end_adjust: out.video_duration - 0.4 / out.fps,
        last_gap: if mul > 1 { gap.max(0.) } else { 0. },
    }))
}

#[test]
#[ignore = "Vulkan and Video2X package"]
fn enhance_export() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let ff = media::find_ffmpeg().unwrap();
    let probe = media::find_ffprobe(Some(&ff)).unwrap();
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
                "libx264",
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
            codec: "libx264".into(),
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
        media::run_encode(
            &ff,
            &probe,
            &path,
            &p,
            &output,
            &AtomicBool::new(false),
            || {},
            |_, _| {},
        )?;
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
