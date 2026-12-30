// Only spatial inference can be distributed. Keep RIFE's frame history in one
// process. Y4M gives each worker frame boundaries without files or a second
// demuxer. The single FIFO below contains ordering tokens, never pixel data.
use super::{Pipeline, Prepared};
use anyhow::{Context, Result, ensure};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{ChildStdout, Stdio};
use std::sync::{
    atomic::AtomicBool,
    mpsc::{Receiver, SyncSender, sync_channel},
};

#[derive(Clone, Debug)]
pub(super) struct Layout {
    pub w: u32,
    pub h: u32,
    pub scale: u32,
    pub rate: String,
}

impl Layout {
    pub fn eligible(m: &crate::media::MediaInfo, scale: u32) -> bool {
        // No guessed strides or odd chroma planes. Cap the *model output*,
        // which may be bigger than the requested final canvas.
        (2..=4).contains(&scale)
            && m.width >= 32
            && m.height >= 32
            && m.width % 2 == 0
            && m.height % 2 == 0
            && m.width <= 4096 / scale
            && m.height <= 4096 / scale
            && u64::from(m.width) * u64::from(m.height) * u64::from(scale).pow(2) <= 4096 * 2160
            && m.fps.is_finite()
            && m.fps > 0.0
            && m.video_duration * m.fps >= 2.
    }
    fn bytes(&self) -> usize {
        self.w as usize * self.h as usize * 3 / 2
    }
    fn scaled_bytes(&self) -> usize {
        self.bytes() * (self.scale as usize).pow(2)
    }
    pub fn input_args(&self, args: &mut Vec<String>) {
        args.extend([
            "-f".into(),
            "rawvideo".into(),
            "-video_size".into(),
            format!("{}x{}", self.w * self.scale, self.h * self.scale),
            "-pixel_format".into(),
            "yuv420p".into(),
            "-framerate".into(),
            self.rate.clone(),
            "-i".into(),
            "pipe:0".into(),
        ]);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Next {
    Read(usize),
    Repeat,
}

fn dispatch(
    mut source: impl Read,
    mut inputs: Vec<impl Write>,
    f: Layout,
    order: SyncSender<Next>,
) -> Result<()> {
    // Workers are frame-local. The exact video rate is restored at the merge.
    for pipe in inputs.iter_mut() {
        writeln!(pipe, "YUV4MPEG2 W{} H{} F30:1 Ip A1:1 C420jpeg", f.w, f.h)?;
    }
    let mut current = vec![0; f.bytes()];
    let mut previous = vec![0; f.bytes()];
    let mut sent = 0u64;
    loop {
        if source.read(&mut current[..1])? == 0 {
            break;
        }
        source
            .read_exact(&mut current[1..])
            .context("Truncated Video2X input")?;
        // Prime both streams. Reuse an upscaled picture only on a byte-for-byte
        // match of all three planes, preserving every presentation slot.
        if sent >= 2 && current == previous {
            order.send(Next::Repeat)?;
            continue;
        }
        let lane = (sent % 2) as usize;
        inputs[lane].write_all(b"FRAME\n")?;
        inputs[lane].write_all(&current)?;
        order.send(Next::Read(lane))?;
        sent += 1;
        std::mem::swap(&mut previous, &mut current);
    }
    ensure!(sent >= 2, "Video2X needs two frames for parallel processing");
    Ok(())
}

type Reader = BufReader<Box<dyn Read + Send>>;
fn header(input: &mut Reader, f: &Layout) -> Result<()> {
    let mut line = String::new();
    input.take(512).read_line(&mut line)?;
    let fields: Vec<_> = line.split_ascii_whitespace().collect();
    ensure!(
        line.ends_with('\n')
            && fields.first() == Some(&"YUV4MPEG2")
            && fields.contains(&format!("W{}", f.w * f.scale).as_str())
            && fields.contains(&format!("H{}", f.h * f.scale).as_str())
            && fields
                .iter()
                .any(|v| matches!(*v, "C420" | "C420jpeg" | "C420mpeg2" | "C420paldv")),
        "Unexpected Video2X Y4M format"
    );
    Ok(())
}

fn merge(mut streams: Vec<Reader>, mut output: impl Write, f: Layout, order: Receiver<Next>) -> Result<()> {
    for stream in &mut streams {
        header(stream, &f)?;
    }
    let mut frame = vec![0; f.scaled_bytes()];
    let mut received = 0u64;
    for next in order {
        if let Next::Read(lane) = next {
            let stream = &mut streams[lane];
            let mut prefix = [0; 6];
            stream.read_exact(&mut prefix).context("Missing Video2X frame")?;
            ensure!(&prefix == b"FRAME\n", "Invalid Video2X frame boundary");
            stream
                .read_exact(&mut frame)
                .context("Truncated Video2X output")?;
            received += 1;
        }
        ensure!(received > 0, "Missing first Video2X frame");
        output.write_all(&frame)?;
    }
    ensure!(received >= 2, "Video2X returned too few frames");
    Ok(())
}

pub(super) fn start(
    ai: &Prepared,
    group: &mut Pipeline,
    source: ChildStdout,
    layout: &Layout,
    device: Option<u32>,
    cancel: &AtomicBool,
) -> Result<Stdio> {
    let mut writers = Vec::new();
    let mut readers: Vec<Reader> = Vec::new();
    #[cfg(windows)]
    let mut channels = Vec::new();
    for _ in 0..2 {
        ensure!(!cancel.load(std::sync::atomic::Ordering::Relaxed), "Cancelled");
        #[cfg(windows)]
        let channel = crate::win_stream::Channel::new("y4m")?;
        #[cfg(windows)]
        let dest = &channel.path;
        #[cfg(not(windows))]
        let dest = "pipe:1.y4m";
        let mut cmd = ai.processor(ai.upscaler(), ai.factor, device, dest, "wrapped_avframe")?;
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("Start parallel Video2X")?;
        crate::performance::child(&child);
        writers.push(child.stdin.take().unwrap());
        group.1.push(super::drain(child.stderr.take().unwrap()));
        #[cfg(windows)]
        {
            group.1.push(super::drain(child.stdout.take().unwrap()));
            channels.push((channel, group.0.len()));
        }
        #[cfg(not(windows))]
        readers.push(BufReader::new(Box::new(child.stdout.take().unwrap())));
        group.0.push((ai.upscaler(), child));
    }
    // Video2X opens its output only after reading input. Feed both pipes
    // before waiting for a named pipe connection on Windows.
    let (tx, rx) = sync_channel(6);
    let shape = layout.clone();
    group
        .2
        .push(std::thread::spawn(move || dispatch(source, writers, shape, tx)));
    #[cfg(windows)]
    for (channel, index) in channels {
        let handle = channel.connect(&mut group.0[index].1, cancel)?;
        readers.push(BufReader::new(Box::new(handle)));
    }
    let (pipe, out) = std::io::pipe()?;
    let shape = layout.clone();
    group
        .2
        .push(std::thread::spawn(move || merge(readers, out, shape, rx)));
    Ok(pipe.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    fn layout() -> Layout {
        Layout {
            w: 2,
            h: 2,
            scale: 2,
            rate: "60".into(),
        }
    }
    fn results(tags: &[u8]) -> Reader {
        let mut data = b"YUV4MPEG2 W4 H4 F30:1 Ip A0:0 C420jpeg\n".to_vec();
        for tag in tags {
            data.extend(b"FRAME\n");
            data.extend([*tag; 24]);
        }
        BufReader::new(Box::new(Cursor::new(data)))
    }
    #[test]
    fn interleave_and_reuse_static_frames() -> Result<()> {
        let frames = [1, 2, 2, 2, 3, 4, 4, 5, 6, 6, 7];
        let input = frames.iter().flat_map(|&f| [f; 6]).collect::<Vec<_>>();
        let mut first = Vec::new();
        let mut second = Vec::new();
        let (tx, rx) = sync_channel(frames.len());
        dispatch(input.as_slice(), vec![&mut first, &mut second], layout(), tx)?;
        assert_eq!(first.windows(6).filter(|v| *v == b"FRAME\n").count(), 4);
        assert_eq!(second.windows(6).filter(|v| *v == b"FRAME\n").count(), 3);
        let mut output = Vec::new();
        merge(
            vec![results(&[1, 3, 5, 7]), results(&[2, 4, 6])],
            &mut output,
            layout(),
            rx,
        )?;
        assert_eq!(output, frames.iter().flat_map(|&f| [f; 24]).collect::<Vec<_>>());
        Ok(())
    }
    #[test]
    fn reject_incomplete_frames() {
        let (tx, rx) = sync_channel(4);
        assert!(dispatch(&[0u8; 13][..], vec![Vec::<u8>::new(), Vec::new()], layout(), tx).is_err());
        assert!(merge(vec![results(&[1]), results(&[])], Vec::<u8>::new(), layout(), rx).is_err());
        let mut invalid = layout();
        invalid.w = 128;
        assert!(header(&mut results(&[1]), &invalid).is_err());
    }
    #[test]
    fn cancellation_closes_dispatch() {
        let (tx, rx) = sync_channel(1);
        drop(rx);
        assert!(dispatch(&[0u8; 18][..], vec![Vec::<u8>::new(), Vec::new()], layout(), tx).is_err());
    }
}
