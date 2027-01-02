//! GIF89a fallback for sites requiring a real image. Both packaged FFmpeg
//! builds can stream RGB, including the minimal one without the GIF encoder.
use crate::{media::hidden_command, settings::pick};
use anyhow::{Context, Result, ensure};
use gif::{DisposalMethod, Encoder, Frame, Repeat};
use std::{
    fs::File,
    io::{BufReader, BufWriter, Read, Write},
    path::Path,
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

/// Write just the changed rectangle and keep the previous pixels around it.
fn delta(rgb: &[u8], prev: &[u8], w: usize, h: usize) -> Frame<'static> {
    let stride = 3 * w;
    let make = |x, y, width, height, pixels: &[u8]| {
        let mut f = Frame::from_rgb_speed(width as u16, height as u16, pixels, 10);
        f.left = x as u16;
        f.top = y as u16;
        f.dispose = DisposalMethod::Keep;
        f
    };
    if prev.is_empty() {
        return make(0, 0, w, h, rgb);
    }
    let mut left = w;
    let mut right = 0;
    let mut top = h;
    let mut bottom = 0;
    for (y, (a, b)) in rgb
        .chunks_exact(stride)
        .zip(prev.chunks_exact(stride))
        .enumerate()
    {
        if a == b {
            continue;
        }
        top = top.min(y);
        bottom = y + 1;
        if left > 0 {
            left = left.min(a.iter().zip(b).position(|(x, y)| x != y).unwrap() / 3);
        }
        if right < w {
            right = right.max(a.iter().zip(b).rposition(|(x, y)| x != y).unwrap() / 3 + 1);
        }
    }
    if top == h {
        return make(0, 0, 1, 1, &rgb[..3]);
    }
    if left == 0 && right == w {
        return make(0, top, w, bottom - top, &rgb[top * stride..bottom * stride]);
    }
    let mut patch = Vec::with_capacity(3 * (right - left) * (bottom - top));
    for row in rgb[top * stride..bottom * stride].chunks_exact(stride) {
        patch.extend_from_slice(&row[left * 3..right * 3]);
    }
    make(left, top, right - left, bottom - top, &patch)
}

fn write_frames(
    mut stream: impl Read,
    output: &Path,
    w: usize,
    h: usize,
    fps: f64,
    stop: &AtomicBool,
    mut on_frame: impl FnMut(u64),
) -> Result<()> {
    let file = BufWriter::new(File::create(output)?);
    let mut encoder = Encoder::new(file, w as u16, h as u16, &[])?;
    encoder.set_repeat(Repeat::Infinite)?;
    let mut pending: Option<Frame<'static>> = None;
    let mut prev = Vec::new();
    let mut frame = vec![0; w * h * 3];
    let mut count = 0;
    let mut time = 0;
    while !stop.load(Ordering::Relaxed) {
        if stream.read(&mut frame[..1])? == 0 {
            break;
        }
        stream
            .read_exact(&mut frame[1..])
            .context("Truncated RGB frame")?;
        count += 1;
        // Round cumulative time, so fractional centiseconds never accumulate drift.
        let next = (count as f64 * 100. / fps).round() as u64;
        let delay = (next - time) as u16;
        time = next;
        if frame == prev
            && let Some(f) = pending.as_mut()
            && let Some(sum) = f.delay.checked_add(delay)
        {
            f.delay = sum;
        } else {
            if let Some(f) = pending.take() {
                encoder.write_frame(&f)?;
            }
            let mut f = delta(&frame, &prev, w, h);
            f.delay = delay;
            pending = Some(f);
            if prev.is_empty() {
                prev.resize(frame.len(), 0);
            }
            std::mem::swap(&mut frame, &mut prev);
        }
        on_frame(count);
    }
    ensure!(!stop.load(Ordering::Relaxed), "GIF cancelled");
    let last = pending.context("No GIF frames")?;
    encoder.write_frame(&last)?;
    encoder.into_inner()?.flush()?;
    Ok(())
}

pub fn render(
    exe: &Path,
    args: &[String],
    output: &Path,
    params: (u32, u32, f64),
    duration: f64,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u8, f64),
) -> Result<()> {
    let (w, h, fps) = params;
    ensure!(
        w.max(h) <= 16384 && w.min(h) <= 720 && w.min(h) > 0 && (1.0..=50.0).contains(&fps),
        "Unsupported GIF dimensions or frame rate"
    );
    ensure!(!cancel.load(Ordering::Relaxed), "GIF cancelled");
    let mut child = hidden_command(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    crate::performance::child(&child);
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    let stderr = thread::spawn(move || {
        let mut msg = Vec::new();
        let mut r = BufReader::new(err);
        let _ = Read::by_ref(&mut r).take(16384).read_to_end(&mut msg);
        let _ = std::io::copy(&mut r, &mut std::io::sink());
        String::from_utf8_lossy(&msg).into_owned()
    });
    let start = Instant::now();
    let mut last = 0.;
    // Poll cancellation even while the first frame is still being decoded.
    let finished = AtomicBool::new(false);
    let result = thread::scope(|scope| {
        scope.spawn(|| {
            while !finished.load(Ordering::Acquire) {
                if cancel.load(Ordering::Relaxed) {
                    let _ = child.kill();
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
        });
        let result = write_frames(
            BufReader::new(out),
            output,
            w as usize,
            h as usize,
            fps,
            cancel,
            |n| {
                let t = start.elapsed().as_secs_f64();
                if t - last >= 0.25 {
                    progress(
                        (n as f64 * 100. / fps / duration).min(99.) as u8,
                        n as f64 / t,
                    );
                    last = t;
                }
            },
        );
        finished.store(true, Ordering::Release);
        result
    });
    if result.is_err() || cancel.load(Ordering::Relaxed) {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let log = stderr.join().unwrap_or_default();
    ensure!(
        !cancel.load(Ordering::Relaxed),
        "{}",
        crate::settings::text("Обработка остановлена пользователем")
    );
    result.with_context(|| format!("GIF: {log}"))?;
    ensure!(
        status.success(),
        "{} {log}",
        pick("Ошибка экспорта GIF.", "GIF export failed.")
    );
    progress(100, 0.);
    Ok(())
}

#[test]
fn still_frames_merge_and_only_the_changed_rectangle_is_written() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let out = dir.path().join("delta.gif");
    let mut frames = [0u8; 4 * 2 * 2 * 3];
    frames[33] = 255;
    frames[45] = 255;
    let cancel = AtomicBool::new(false);
    write_frames(&frames[..], &out, 2, 2, 24., &cancel, |_| {})?;
    let mut decoder = gif::DecodeOptions::new().read_info(File::open(&out)?)?;
    let first = decoder.read_next_frame()?.unwrap();
    assert_eq!((first.width, first.height, first.delay), (2, 2, 8));
    let next = decoder.read_next_frame()?.unwrap();
    assert_eq!(
        (next.left, next.top, next.width, next.height, next.delay),
        (1, 1, 1, 1, 9)
    );
    assert!(decoder.read_next_frame()?.is_none());
    assert!(write_frames(&frames[..17], &out, 2, 2, 24., &cancel, |_| {}).is_err());
    Ok(())
}
