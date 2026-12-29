// Copy complete closed GOPs and encode only the boundary fragments.
use crate::media::{MediaInfo, hidden_command, output_interruptible};
use anyhow::{Context, Result, ensure};
use std::{path::Path, process::Command, sync::atomic::AtomicBool};

fn run(c: &mut Command, stop: &AtomicBool) -> Result<Vec<u8>> {
    let r = output_interruptible(c, Some(stop))?;
    ensure!(
        r.status.success(),
        "Smart Rendering: {}",
        String::from_utf8_lossy(&r.stderr)
    );
    Ok(r.stdout)
}

pub fn render(
    ff: &Path,
    probe: &Path,
    source: &Path,
    info: &MediaInfo,
    ranges: &[(f64, f64)],
    dir: &Path,
    stop: &AtomicBool,
    smart: bool,
) -> Result<usize> {
    ensure!(
        matches!(info.video_codec.as_str(), "h264" | "hevc" | "av1")
            && matches!(
                info.pix_fmt.as_str(),
                "yuv420p" | "yuv422p" | "yuv420p10le" | "yuv422p10le"
            )
            && info.rotation == 0.
            && info.fps > 0.,
        "Smart Rendering: H.264, HEVC or AV1, 8/10-bit 4:2:0 or 4:2:2 CFR without rotation required. Use full encoding."
    );
    let fps = info.fps;
    let data = run(
        hidden_command(probe)
            .args([
                "-v",
                "error",
                "-select_streams",
                "V:0",
                "-show_entries",
                "packet=pts_time,flags",
                "-of",
                "csv=p=0",
            ])
            .arg(source),
        stop,
    )?;
    let mut keys = vec![];
    let mut frames = 0usize;
    let mut seen = vec![];
    for line in std::str::from_utf8(&data)?
        .lines()
        .filter(|l| !l.is_empty())
    {
        let mut fields = line.split(',');
        let time = fields.next().context("PTS")?.parse::<f64>()? * fps;
        let pts = time.round() as usize;
        ensure!(
            (time - pts as f64).abs() < 0.02 && pts.abs_diff(frames) < 256,
            "Variable frame rate or shifted PTS. Use full encoding."
        );
        if fields.next().is_some_and(|s| s.contains('K')) {
            ensure!(frames == pts, "Open GOP. Use full encoding.");
            keys.push(pts);
        }
        seen.push(pts);
        frames += 1;
    }
    seen.sort_unstable();
    ensure!(
        keys.first() == Some(&0) && seen.iter().copied().eq(0..frames),
        "Discontinuous timestamps. Use full encoding."
    );
    keys.push(frames);
    let mut list = String::from("ffconcat version 1.0\n");
    let mut count = 0;
    let mut total = 0;
    for &(a, b) in ranges {
        let start = (a * fps).round() as usize;
        let end = ((b * fps).round() as usize).min(frames);
        ensure!(start < end, "Empty range");
        let left = keys[keys.partition_point(|&k| k < start)].min(end);
        let right = keys[keys.partition_point(|&k| k <= end) - 1].max(left);
        ensure!(
            smart || (left == start && right == end),
            "Cut is not on a keyframe. Select Smart Rendering."
        );
        for (lo, hi, copy) in [
            (start, left, false),
            (left, right, true),
            (right, end, false),
        ] {
            if lo >= hi {
                continue;
            }
            // HEVC needs the parameter sets of each original/re-encoded GOP in-band.
            let hevc = info.video_codec == "hevc";
            let ext = if hevc { "ts" } else { "mp4" };
            let name = format!("gop{count}.{ext}");
            let mut cmd = hidden_command(ff);
            cmd.args([
                "-nostdin",
                "-v",
                "error",
                "-ss",
                &format!("{:.9}", lo as f64 / fps),
                "-i",
            ])
            .arg(source)
            .args([
                "-map",
                "0:V:0",
                "-map_chapters",
                "-1",
                "-frames:v",
                &(hi - lo).to_string(),
            ]);
            if copy {
                cmd.args(["-c:v", "copy"]);
            } else {
                cmd.args(["-pix_fmt", &format!("+{}", info.pix_fmt)]);
                match info.video_codec.as_str() {
                    "hevc" => cmd.args([
                        "-c:v",
                        "libx265",
                        "-preset",
                        "fast",
                        "-crf",
                        "18",
                        "-x265-params",
                        "open-gop=0:repeat-headers=1:log-level=error",
                    ]),
                    "av1" => cmd.args([
                        "-c:v",
                        "libaom-av1",
                        "-cpu-used",
                        "6",
                        "-crf",
                        "20",
                        "-b:v",
                        "0",
                        "-row-mt",
                        "1",
                        "-lag-in-frames",
                        "0",
                    ]),
                    _ => cmd.args([
                        "-c:v",
                        "libx264",
                        "-preset",
                        "fast",
                        "-crf",
                        "16",
                        "-x264-params",
                        "open-gop=0:repeat-headers=1",
                    ]),
                };
            }
            if hevc {
                cmd.args(["-bsf:v", "hevc_mp4toannexb", "-f", "mpegts"]);
            } else {
                cmd.args(["-video_track_timescale", "90000"]);
            }
            run(cmd.arg(dir.join(&name)), stop)?;
            list += &format!("file {name}\nduration {:.9}\n", (hi - lo) as f64 / fps);
            total += hi - lo;
            count += 1;
        }
    }
    std::fs::write(dir.join("join.ffconcat"), list)?;
    Ok(total)
}

pub fn verify(
    ff: &Path,
    probe: &Path,
    path: &Path,
    expected: usize,
    source: &MediaInfo,
    stop: &AtomicBool,
) -> Result<()> {
    let fps = source.fps;
    let out = crate::media::probe_media_interruptible(path, probe, Some(stop))?;
    ensure!(
        out.video_codec == source.video_codec
            && out.pix_fmt == source.pix_fmt
            && (out.width, out.height) == (source.width, source.height),
        "Smart Rendering: output format changed"
    );
    run(
        hidden_command(ff)
            .args([
                "-nostdin",
                "-v",
                "error",
                "-xerror",
                "-err_detect",
                "explode",
                "-i",
            ])
            .arg(path)
            .args(["-map", "0:V:0", "-f", "null", "-"]),
        stop,
    )?;
    let result = run(
        hidden_command(probe)
            .args([
                "-v",
                "error",
                "-select_streams",
                "V:0",
                "-show_entries",
                "packet=pts_time",
                "-of",
                "csv=p=0",
            ])
            .arg(path),
        stop,
    )?;
    let mut pts = std::str::from_utf8(&result)?
        .lines()
        .filter_map(|s| s.split(',').next()?.parse::<f64>().ok())
        .collect::<Vec<_>>();
    pts.sort_by(f64::total_cmp);
    ensure!(
        pts.len() == expected
            && pts
                .iter()
                .enumerate()
                .all(|(i, t)| (t * fps - i as f64).abs() < 0.1),
        "Smart Rendering: invalid splice timing. Use full encoding."
    );
    Ok(())
}

#[test]
#[ignore = "requires extended FFmpeg"]
fn smart_roundtrip() -> Result<()> {
    use crate::{media::*, models::Preset};
    let ff = find_ffmpeg().unwrap();
    let probe = find_ffprobe(Some(&ff)).unwrap();
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("input.mp4");
    let stop = AtomicBool::new(false);
    run(
        hidden_command(&ff)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=25",
                "-f",
                "lavfi",
                "-i",
                "sine",
                "-t",
                "6",
                "-c:v",
                "libx264",
                "-bf",
                "3",
                "-g",
                "25",
                "-sc_threshold",
                "0",
                "-c:a",
                "aac",
            ])
            .arg(&src),
        &stop,
    )?;
    let hashes = |path: &Path| -> Result<Vec<String>> {
        let data = run(
            hidden_command(&probe)
                .args([
                    "-v",
                    "error",
                    "-select_streams",
                    "V:0",
                    "-show_packets",
                    "-show_data_hash",
                    "sha256",
                    "-show_entries",
                    "packet=data_hash",
                    "-of",
                    "csv=p=0",
                ])
                .arg(path),
            &stop,
        )?;
        Ok(String::from_utf8(data)?.lines().map(String::from).collect())
    };
    let original = hashes(&src)?;
    for (name, smart, a, b) in [
        ("keys", false, 2., 3.),
        ("smart", true, 1.52, 2.72),
        ("tight", true, 1.04, 2.96),
        ("early", true, 0., 0.4),
    ] {
        let p = Preset {
            copy_video: true,
            smart,
            cuts: vec![(a, b)],
            ..Default::default()
        };
        let dst = dir.path().join(format!("{name}.mp4"));
        run_encode(&ff, &probe, &src, &p, &dst, &stop, || {}, |_, _| {})?;
        let out = hashes(&dst)?;
        let same = out.iter().filter(|h| original.contains(h)).count();
        eprintln!("{name}: {same}/{} unchanged packets", out.len());
        assert!(same >= 94);
        assert_eq!(out.len(), 150 - ((b - a) * 25.).round() as usize);
        assert!(probe_media(&dst, &probe)?.has_audio());
    }
    Ok(())
}
#[test]
#[ignore = "requires x264, libvpx, VVenC"]
fn cpu_roundtrip() -> Result<()> {
    use crate::{media::*, models::Preset};
    let ff = find_ffmpeg().unwrap();
    let probe = find_ffprobe(Some(&ff)).unwrap();
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("input.mp4");
    let stop = AtomicBool::new(false);
    run(
        hidden_command(&ff)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=25",
                "-frames:v",
                "10",
                "-c:v",
                "mpeg4",
            ])
            .arg(&src),
        &stop,
    )?;
    for (codec, expected) in [
        ("libx264", "h264"),
        ("libvpx-vp9", "vp9"),
        ("libvvenc", "vvc"),
    ] {
        let p = Preset {
            codec: codec.into(),
            nvenc_preset: "p1".into(),
            resolution_mode: "source".into(),
            ..Default::default()
        };
        let dst = dir.path().join(format!("{expected}.mp4"));
        run_encode(&ff, &probe, &src, &p, &dst, &stop, || {}, |_, _| {})?;
        assert_eq!(probe_media(&dst, &probe)?.video_codec, expected);
    }
    Ok(())
}

#[test]
#[ignore = "requires extended FFmpeg"]
fn formats() -> Result<()> {
    use crate::{media::*, models::Preset};
    let ff = find_ffmpeg().unwrap();
    let probe = find_ffprobe(Some(&ff)).unwrap();
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("input.mp4");
    let stop = AtomicBool::new(false);
    let dst = dir.path().join("output.mp4");
    let mut failures = vec![];
    for codec in ["libx265", "libaom-av1", "libx264"] {
        for fmt in ["yuv420p", "yuv420p10le", "yuv422p", "yuv422p10le"] {
            let mut cmd = hidden_command(&ff);
            cmd.args([
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                &format!("testsrc2=size=160x96:rate=20,format={fmt}"),
                "-t",
                "4",
                "-c:v",
                codec,
                "-g",
                "20",
            ]);
            match codec {
                "libx265" => cmd.args(["-x265-params", "open-gop=0:scenecut=0:log-level=error"]),
                "libaom-av1" => cmd.args(["-cpu-used", "7", "-crf", "34"]),
                _ => cmd.args(["-sc_threshold", "0"]),
            };
            run(cmd.arg(&src), &stop)?;
            let p = Preset {
                copy_video: true,
                smart: true,
                cuts: vec![(1.35, 2.4)],
                ..Default::default()
            };
            if let Err(e) = run_encode(&ff, &probe, &src, &p, &dst, &stop, || {}, |_, _| {}) {
                eprintln!("{codec}/{fmt}: {e:#}");
                failures.push((codec, fmt));
                continue;
            }
            let hashes = |path: &Path| -> Result<Vec<String>> {
                let data = run(
                    hidden_command(&ff)
                        .arg("-v")
                        .arg("error")
                        .arg("-i")
                        .arg(path)
                        .args([
                            "-map",
                            "0:V:0",
                            "-fps_mode",
                            "passthrough",
                            "-f",
                            "framemd5",
                            "-",
                        ]),
                    &stop,
                )?;
                Ok(String::from_utf8(data)?
                    .lines()
                    .filter(|l| !l.starts_with('#'))
                    .map(|l| l.rsplit(',').next().unwrap().trim().into())
                    .collect())
            };
            let orig = hashes(&src)?;
            let out = hashes(&dst)?;
            if out.len() != 59
                || orig[..20] != out[..20]
                || orig[60..] != out[39..]
                || probe_media(&dst, &probe)?.pix_fmt != fmt
            {
                failures.push((codec, fmt));
                eprintln!("{codec}/{fmt}: decoded frames mismatch");
            } else {
                eprintln!("{codec}/{fmt} OK");
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
    Ok(())
}
