use crate::{media::hidden_command, settings::pick};
use anyhow::{Context, Result, ensure};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc,
};
const BUILD: &str = "ffmpeg-N-131011-gd65878e7c9";
const BASE: &str =
    "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/autobuild-2026-12-28-13-27";
#[cfg(windows)]
const SPEC: (&str, &str, &str) = (
    "win64",
    "zip",
    "21281f5ccd4380d33b92364c6bdde291ca132729719537cf4cef40c821e4a5fb",
);
#[cfg(not(windows))]
const SPEC: (&str, &str, &str) = (
    "linux64",
    "tar.xz",
    "1e2be1a3e4a5dae4a049fc58914bb275df491eab330a476e0882d0a05a43e387",
);
pub fn dir() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("VideoForge").join(BUILD))
}
fn checked(c: &mut Command) -> Result<String> {
    let output = c
        .output()
        .with_context(|| format!("{:?}", c.get_program()))?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
fn extract(tmp: &Path, dest: &Path) -> Result<()> {
    let archive = tmp.join(format!("pack.{}", SPEC.1));
    let name = format!("{BUILD}-{}-gpl", SPEC.0);
    #[cfg(windows)]
    let digest = checked(
        hidden_command("certutil.exe")
            .arg("-hashfile")
            .arg(&archive)
            .arg("SHA256"),
    )?;
    #[cfg(not(windows))]
    let digest = checked(hidden_command("sha256sum").arg(&archive))?;
    ensure!(
        digest
            .split_whitespace()
            .any(|d| d.eq_ignore_ascii_case(SPEC.2)),
        "SHA256 mismatch"
    );
    let mut tar = hidden_command(if cfg!(windows) { "tar.exe" } else { "tar" });
    tar.current_dir(tmp).arg("-xf").arg(&archive);
    for exe in ["ffmpeg", "ffprobe"] {
        tar.arg(format!("{name}/bin/{exe}{}", std::env::consts::EXE_SUFFIX));
    }
    checked(&mut tar)?;
    let bin = tmp.join(name).join("bin");
    for exe in ["ffmpeg", "ffprobe"] {
        checked(
            hidden_command(bin.join(format!("{exe}{}", std::env::consts::EXE_SUFFIX)))
                .arg("-version"),
        )?;
    }
    std::fs::rename(bin, dest)?;
    Ok(())
}
fn install() -> Result<()> {
    let dest = dir().context("No configuration folder")?;
    let tmp = tempfile::tempdir_in(dest.parent().context("Invalid path")?)?;
    let archive = tmp.path().join(format!("pack.{}", SPEC.1));
    checked(
        hidden_command(if cfg!(windows) { "curl.exe" } else { "curl" })
            .args([
                "-q",
                "--proto",
                "=https",
                "-fsSL",
                "--retry",
                "2",
                "--max-time",
                "900",
                "-o",
            ])
            .arg(&archive)
            .arg(format!("{BASE}/{BUILD}-{}-gpl.{}", SPEC.0, SPEC.1)),
    )?;
    extract(tmp.path(), &dest)
}
#[derive(Default)]
pub struct Download {
    rx: Option<mpsc::Receiver<Result<()>>>,
    error: String,
    pub refresh: bool,
}
impl Download {
    pub fn ui(&mut self, ui: &mut eframe::egui::Ui) {
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(Ok(())) => {
                    self.refresh = true;
                    self.rx = None;
                }
                Ok(Err(e)) => {
                    self.error = format!("{e:#}");
                    self.rx = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.rx = None,
                _ => {
                    ui.spinner();
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(300));
                    return;
                }
            }
        }
        if dir().is_some_and(|p| p.is_dir()) {
            ui.label(pick(
                "Расширенный FFmpeg установлен",
                "Extended FFmpeg installed",
            ));
            return;
        }
        ui.weak(pick(
            "Для Smart Rendering и новых кодеков. Загрузка с GitHub (FFmpeg-Builds, GPL).",
            "For Smart Rendering and new codecs. Download from GitHub (FFmpeg-Builds, GPL).",
        ));
        if ui
            .button(if cfg!(windows) {
                "↓ FFmpeg · 199 MiB"
            } else {
                "↓ FFmpeg · 63 MiB"
            })
            .clicked()
        {
            self.error.clear();
            let (tx, rx) = mpsc::channel();
            self.rx = Some(rx);
            std::thread::spawn(move || {
                let _ = tx.send(install());
            });
        }
        if !self.error.is_empty() {
            ui.label(&self.error);
        }
    }
}
#[test]
#[ignore = "requires local pinned archive"]
fn verify_unpack() -> Result<()> {
    let d = tempfile::tempdir()?;
    std::fs::copy(
        std::env::var("NWB_PACK")?,
        d.path().join(format!("pack.{}", SPEC.1)),
    )?;
    let bin = d.path().join("tools");
    extract(d.path(), &bin)?;
    assert!(
        bin.join(format!("ffmpeg{}", std::env::consts::EXE_SUFFIX))
            .is_file()
    );
    Ok(())
}
