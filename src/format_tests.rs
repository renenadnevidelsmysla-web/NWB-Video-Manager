use crate::{
    media::*,
    models::{OutputFormat::*, Preset, QueueTask},
    subtitles::Track,
};
use anyhow::{Context, Result, ensure};
use std::{fs, path::Path, sync::atomic::AtomicBool};

#[test]
fn animation_profiles_and_legacy_queue() -> Result<()> {
    let legacy: Preset = serde_json::from_str(r#"{"codec":"av1_qsv","cq":12}"#)?;
    assert_eq!(legacy.output_format, Mp4);
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("hello.mp4");
    let mut keys = std::collections::HashSet::new();
    for format in [Mp4, Mkv, GifVideo, Gif] {
        let mut p = Preset {
            output_format: format,
            copy_video: true,
            quality_mode: 0,
            delete_source_after: true,
            mass_compression: true,
            auto_cq: true,
            resolution_mode: "custom".into(),
            width: 2000,
            height: 1600,
            ..legacy.clone()
        };
        p.normalize();
        let task = QueueTask::new(source.clone(), p);
        let job: QueueTask = serde_json::from_slice(&serde_json::to_vec(&task)?)?;
        let p = &job.preset;
        assert_eq!(p.output_format, format);
        assert!(keys.insert(crate::batch::key(&job)));
        let path = build_output_path(&source, p)?;
        assert_eq!(path.extension().unwrap(), format.ext());
        fs::write(&path, b"occupied")?;
        assert_ne!(build_output_path(&source, p)?, path);
        if format.animation() {
            assert!(!p.copy_video && !p.delete_source_after && !p.mass_compression);
            assert_eq!((p.cq, p.quality_mode), (28, 1));
            assert!(p.codec.starts_with("hevc_"));
            assert_eq!(p.auto_cq, format == GifVideo);
            assert_eq!(p.needs_encoder(), format == GifVideo);
            assert!(p.audio_plan.as_ref().unwrap().is_empty());
            assert_eq!(crate::cq::variants(p, 5), vec![28, 33]);
        }
    }
    Ok(())
}

#[test]
fn short_side_for_animation_and_video() {
    let mut info = MediaInfo {
        width: 1080,
        height: 1920,
        fps: 60.,
        ..Default::default()
    };
    for (mode, w, h) in [
        ("source", 720, 1280),
        ("2160p", 720, 1280),
        ("custom", 720, 1280),
        ("576p", 576, 1024),
        ("360p", 360, 640),
    ] {
        for f in [Gif, GifVideo, Mkv, Mp4] {
            let p = Preset {
                output_format: f,
                resolution_mode: mode.into(),
                ..Default::default()
            };
            let (width, height, fps) = selected_output_params(&p, &info);
            if f.animation() || w < 720 {
                assert_eq!((width, height), (w, h));
            } else {
                assert_eq!((width, height), (1080, 1920));
            }
            assert_eq!(fps, if f == Gif { 50. } else { 60. });
        }
    }
    info.width = 640;
    info.height = 360;
    assert_eq!(
        selected_output_params(
            &Preset {
                output_format: GifVideo,
                ..Default::default()
            },
            &info
        ),
        (640, 360, 60.)
    );
}

fn check(exe: &Path, args: &[&str]) -> Result<()> {
    let output = hidden_command(exe).args(args).output()?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

#[test]
#[ignore = "requires FFmpeg with mpeg4, aac, mov_text and ass"]
fn formats_roundtrip() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = |s: &str| dir.path().join(s);
    let exe = find_ffmpeg().context("FFmpeg")?;
    let probe = find_ffprobe(Some(&exe)).context("ffprobe")?;
    let src = path("original.mp4");
    let srt = path("source.srt");
    let text = "1\n00:00:00,040 --> 00:00:00,880\nHello\n";
    fs::write(&srt, text)?;
    check(
        &exe,
        &[
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=128x96:rate=24:duration=1",
            "-f",
            "lavfi",
            "-i",
            "sine=duration=1",
            "-i",
            srt.to_str().unwrap(),
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-map",
            "2:s",
            "-c:v",
            "mpeg4",
            "-c:a",
            "aac",
            "-c:s",
            "mov_text",
            src.to_str().unwrap(),
        ],
    )?;
    let original = fs::read(&src)?;
    let cancel = AtomicBool::new(false);
    let mut p = Preset {
        copy_video: true,
        track: Some(Track::load(&srt)?),
        ..Default::default()
    };
    p.subtitles.soft = true;
    for (f, codec) in [(Mp4, "mov_text"), (Mkv, "ass")] {
        p.output_format = f;
        let out = build_output_path(&src, &p)?;
        run_encode(&exe, &probe, &src, &p, &out, &cancel, || {}, |_, _| {})?;
        let info = probe_media(&out, &probe)?;
        assert_eq!(info.audio_streams.len(), 1);
        assert_eq!(info.embedded_text.len(), 2);
        let bytes = fs::read(&out)?;
        if f == Mp4 {
            assert_eq!(&bytes[4..8], b"ftyp")
        } else {
            assert_eq!(&bytes[..4], b"\x1a\x45\xdf\xa3")
        };
        let tracks = hidden_command(&probe)
            .args([
                "-v",
                "error",
                "-select_streams",
                "s",
                "-show_entries",
                "stream=codec_name",
                "-of",
                "csv=p=0",
            ])
            .arg(&out)
            .output()?;
        assert_eq!(
            String::from_utf8_lossy(&tracks.stdout)
                .lines()
                .filter(|s| s.trim() == codec)
                .count(),
            2
        );
    }
    p.copy_video = false;
    p.output_format = Gif;
    p.subtitles.soft = false;
    let out = build_output_path(&src, &p)?;
    run_encode(&exe, &probe, &src, &p, &out, &cancel, || {}, |_, _| {})?;
    let gif = fs::read(&out)?;
    assert_eq!(&gif[..6], b"GIF89a");
    assert!(gif.windows(11).any(|s| s == b"NETSCAPE2.0"));
    let info = probe_media(&out, &probe)?;
    assert!(info.audio_streams.is_empty() && info.embedded_text.is_empty());
    assert_eq!(info.video_codec, "gif");
    assert!((info.duration - 1.).abs() < 0.02);
    check(
        &exe,
        &[
            "-v",
            "error",
            "-xerror",
            "-i",
            out.to_str().unwrap(),
            "-c:v",
            "rawvideo",
            "-f",
            "null",
            "-",
        ],
    )?;
    for &codec in crate::hardware::CODECS
        .iter()
        .filter(|c| c.starts_with("hevc_"))
    {
        p.codec = codec.into();
        p.output_format = GifVideo;
        p.cq = 2;
        p.subtitles.soft = true;
        let (args, _) =
            build_ffmpeg_command(&exe, &probe, &src, &p, &path("silent.mp4"), dir.path())?;
        assert!(args.contains(&codec.to_owned()));
        for flag in ["-an", "-sn", "hvc1", "+faststart", "mp4"] {
            assert!(args.iter().any(|a| a == flag));
        }
        assert!(!args.iter().any(|a| a.contains("mov_text")
            || a.contains("nwb_track")
            || a.contains("subtitles=")));
        let cq = if codec.ends_with("amf") {
            "-qp_i:v:0"
        } else if codec.ends_with("qsv") {
            "-global_quality:v:0"
        } else if codec.ends_with("vaapi") {
            "-qp:v:0"
        } else {
            "-cq:v:0"
        };
        assert!(args.windows(2).any(|v| v[0] == cq && v[1] == "28"));
    }
    // Recovery and staging must work for GIF even without a hardware encoder.
    p.output_format = Gif;
    p.auto_cq = true;
    p.delete_source_after = true;
    let jobs = vec![QueueTask::new(src.clone(), p)];
    crate::batch::save(dir.path(), &jobs)?;
    let jobs = crate::batch::load(dir.path(), &[])?;
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut worker = crate::worker::start_worker(jobs, tx, dir.path().to_owned());
    worker.join.take().unwrap().join().unwrap();
    let finished = crate::batch::Record::read(dir.path());
    assert_eq!(finished.len(), 1);
    let task = &finished[0];
    assert_eq!(task.status, "Готово", "{}", task.message);
    let staged = task.output.as_ref().unwrap();
    assert_eq!(staged.extension().unwrap(), "gif");
    assert_eq!(probe_media(staged, &probe)?.video_codec, "gif");
    assert_eq!(original, fs::read(&src)?);
    Ok(())
}

#[test]
#[ignore = "requires software x265 for headless HEVC mux verification"]
fn formats_hevc_mux() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let exe = find_ffmpeg().context("FFmpeg")?;
    let probe = find_ffprobe(Some(&exe)).context("ffprobe")?;
    let src = dir.path().join("in.mp4");
    check(
        &exe,
        &[
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=864x1536:rate=10:duration=0.6",
            "-f",
            "lavfi",
            "-i",
            "sine=duration=0.6",
            "-c:v",
            "mpeg4",
            "-c:a",
            "aac",
            src.to_str().unwrap(),
        ],
    )?;
    for f in [GifVideo, Mkv] {
        let mut p = Preset {
            output_format: f,
            cq: 28,
            ..Default::default()
        };
        p.prepare_animation();
        let out = build_output_path(&src, &p)?;
        let (mut args, _) = build_ffmpeg_command(&exe, &probe, &src, &p, &out, dir.path())?;
        // No GPU on the test runner. Replace only the hardware encoder options.
        let i = args.iter().position(|a| a == "-c:v:0").unwrap();
        let j = args.iter().position(|a| a == "-r:v:0").unwrap();
        args.splice(
            i..j,
            [
                "-c:v",
                "libx265",
                "-preset",
                "ultrafast",
                "-crf",
                "28",
                "-x265-params",
                "pools=2",
            ]
            .map(String::from),
        );
        let result = hidden_command(&exe).args(args).output()?;
        ensure!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let info = probe_media(&out, &probe)?;
        assert_eq!(info.video_codec, "hevc");
        assert_eq!(
            (info.width, info.height, info.audio_streams.len()),
            if f == Mkv {
                (864, 1536, 1)
            } else {
                (720, 1280, 0)
            }
        );
        assert!(info.embedded_text.is_empty());
        if f == GifVideo {
            assert!(fs::read(&out)?.windows(4).any(|s| s == b"hvc1"));
        }
    }
    Ok(())
}
