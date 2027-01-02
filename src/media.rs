use crate::models::{OutputFormat, Preset, Watermark};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use std::collections::VecDeque;
use std::ffi::OsStr;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use tempfile::TempDir;

const MP4_AUDIO_COPY_CODECS: &[&str] = &["aac", "mp3", "ac3", "eac3", "alac"];

pub(crate) fn hidden_command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program.as_ref());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW | 0x80); // HIGH_PRIORITY_CLASS
        if let Some(dir) = Path::new(program.as_ref()).parent() {
            let config = dir.join("fonts.conf");
            if config.is_file() {
                if let Ok(absolute) = std::path::absolute(config) {
                    command.env("FONTCONFIG_FILE", absolute);
                }
            }
        }
    }
    command
}

trait TunedOutput {
    fn tuned_output(&mut self) -> std::io::Result<std::process::Output>;
}
impl TunedOutput for Command {
    fn tuned_output(&mut self) -> std::io::Result<std::process::Output> {
        let child = self.stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(Stdio::null()).spawn()?;
        crate::performance::child(&child);
        child.wait_with_output()
    }
}

// A probe or selected-frame request must also be interruptible: otherwise
// changing settings or starting the queue can wait for an obsolete FFmpeg.
pub(crate) fn output_interruptible(command: &mut Command, cancel: Option<&AtomicBool>) -> std::io::Result<std::process::Output> {
    let Some(cancel) = cancel else { return command.tuned_output(); };
    let stopped = || std::io::Error::new(std::io::ErrorKind::Interrupted, crate::settings::text("Обработка остановлена пользователем"));
    if cancel.load(Ordering::Relaxed) { return Err(stopped()); }
    let mut child = command.stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(Stdio::null()).spawn()?;
    crate::performance::child(&child);
    let mut stdout = child.stdout.take().expect("piped stdout");
    let mut stderr = child.stderr.take().expect("piped stderr");
    let out = thread::spawn(move || { let mut buf = Vec::new(); stdout.read_to_end(&mut buf).map(|_| buf) });
    let err = thread::spawn(move || { let mut buf = Vec::new(); stderr.read_to_end(&mut buf).map(|_| buf) });
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            break Err(stopped());
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => thread::sleep(std::time::Duration::from_millis(40)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(error);
            }
        }
    };
    let stdout = out.join().map_err(|_| std::io::Error::other(crate::settings::text("Ошибка чтения stdout")))??;
    let stderr = err.join().map_err(|_| std::io::Error::other(crate::settings::text("Ошибка чтения stderr")))??;
    Ok(std::process::Output { status: status?, stdout, stderr })
}

#[derive(Clone, Debug, Default,PartialEq)]
#[derive(serde::Serialize,serde::Deserialize)]
pub struct AudioStream {
    pub index: usize,
    pub codec_name: String,
    pub channels: usize,
    pub channel_layout: String,
    pub sample_rate: u32,
    pub bit_rate: u64,
    pub language: String,
    pub title: String,
}

#[derive(Clone, Debug, Default)]
pub struct MediaInfo {
    pub embedded_text: Vec<(usize,String,String)>,
    pub chapters: Vec<(f64,String)>,
    pub video_codec:String, pub video_bps:u64,
    pub duration: f64,
    pub video_duration: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub audio_streams: Vec<AudioStream>,
    pub pix_fmt: String,
    pub color_range: String,
    pub color_space: String,
    pub color_transfer: String,
    pub color_primaries: String,
    pub chroma_location: String,
    pub sample_aspect_ratio: String,
    pub rotation: f64,
    pub legacy_rotation: bool,
}

impl MediaInfo {
    pub fn has_audio(&self) -> bool {
        !self.audio_streams.is_empty()
    }

    /// Geometry of the displayed picture, after FFmpeg's automatic rotation
    /// and after accounting for non-square source pixels.
    pub(crate) fn display_dimensions(&self) -> (f64, f64) {
        let sar = self.sample_aspect_ratio.split_once(':')
            .or_else(|| self.sample_aspect_ratio.split_once('/'))
            .and_then(|(n, d)| Some(n.parse::<f64>().ok()? / d.parse::<f64>().ok()?))
            .filter(|ratio| ratio.is_finite() && *ratio > 0.0)
            .unwrap_or(1.0);
        let width = self.width.max(1) as f64 * sar;
        let height = self.height.max(1) as f64;
        let angle = self.rotation.rem_euclid(360.0);
        // FFmpeg autorotate transposes for quarter turns, so coded width/height
        // alone are wrong for many phone MOV/MP4 files.
        if (angle - 90.0).abs() < 1.0 || (angle - 270.0).abs() < 1.0 {
            (height, width)
        } else {
            (width, height)
        }
    }

    /// Some containers have only a rotate tag, no display matrix. FFmpeg
    /// does not consistently autorotate those; handle that fallback explicitly.
    pub(crate) fn legacy_rotation_filter(&self) -> String {
        if !self.legacy_rotation { return String::new(); }
        let angle = self.rotation.rem_euclid(360.0);
        if angle < 1.0 || angle > 359.0 { String::new() }
        else if (angle - 90.0).abs() < 1.0 { "transpose=cclock,".into() }
        else if (angle - 180.0).abs() < 1.0 { "hflip,vflip,".into() }
        else if (angle - 270.0).abs() < 1.0 { "transpose=clock,".into() }
        else { format!("rotate={:.9}*PI/180,", -angle) }
    }
}

pub fn app_resource_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

fn path_candidates(filename: &str) -> Vec<PathBuf> {
    let root = app_resource_dir();
    let executable_name = if cfg!(windows) { format!("{filename}.exe") } else { filename.to_string() };
    let mut candidates = vec![root.join(&executable_name)];
    for base in root.ancestors().take(5) {
        let minimal = base.join("vendor").join("ffmpeg-minimal");
        if minimal.join("hardware-5.1.ok").is_file() {
            candidates.push(minimal.join("bin").join(&executable_name));
        }
    }
    // Keep Linux development tests usable. Windows must use the supplied pair.
    #[cfg(not(windows))]
    if let Ok(path) = std::env::var("PATH") {
        candidates.extend(std::env::split_paths(&path).map(|p| p.join(filename)));
    }
    candidates
}

pub fn find_ffmpeg() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        static PAIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
        return PAIR.get_or_init(|| {
            let system = std::env::var("NWB_SYSTEM_FFMPEG").as_deref() == Ok("1");
            path_candidates("ffmpeg").into_iter().skip(usize::from(system)).find(|p| {
                [p.clone(), p.with_file_name("ffprobe")].iter().all(|tool| {
                    tool.is_file() && std::process::Command::new(tool).arg("-version")
                        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success())
                })
            })
        }).clone();
    }
    #[cfg(not(target_os = "linux"))]
    path_candidates("ffmpeg").into_iter().find(|p| {
        p.is_file() && p.with_file_name(if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" }).is_file()
    })
}

pub fn engine(p:&Preset)->Option<PathBuf>{
    if (p.copy_video && !p.cuts.is_empty()) || (!p.copy_video && crate::hardware::experimental(&p.codec)){
        let exe=crate::extended::dir().unwrap_or_else(||app_resource_dir().join("experimental")).join(if cfg!(windows){"ffmpeg.exe"}else{"ffmpeg"});
        if exe.is_file() && find_ffprobe(Some(&exe)).is_some(){return Some(exe)}
    }
    find_ffmpeg()
}

pub fn find_ffprobe(ffmpeg: Option<&Path>) -> Option<PathBuf> {
    ffmpeg.map(|p| p.with_file_name(if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" }))
        .filter(|p| p.is_file())
}

pub fn encoder_available(ffmpeg: &Path, encoder: &str) -> Result<String> {
    let list = hidden_command(ffmpeg)
        .args(["-hide_banner", "-encoders"])
        .tuned_output()
        .with_context(|| crate::local_format!("Не удалось запустить FFmpeg: {}","{nwb_part0} {}",[nwb_part0="Failed to launch FFmpeg:"], ffmpeg.display()))?;
    if !list.status.success() {
        bail!("{}",crate::local_format!("Не удалось получить список энкодеров FFmpeg: {}","{nwb_part0} {}",[nwb_part0="Could not list FFmpeg encoders:"], String::from_utf8_lossy(&list.stderr).trim()));
    }
    let text = String::from_utf8_lossy(&list.stdout);
    if !text.split_whitespace().any(|token| token == encoder) {
        bail!("{}",crate::local_format!("В этой сборке FFmpeg отсутствует {encoder}.","{nwb_part0} {encoder}.",[nwb_part0="This FFmpeg build lacks"]));
    }
    let help_arg = format!("encoder={encoder}");
    let help = hidden_command(ffmpeg)
        .args(["-hide_banner", "-h"])
        .arg(help_arg)
        .tuned_output()
        .with_context(|| crate::settings::text("Не удалось проверить энкодер FFmpeg"))?;
    if !help.status.success() && !String::from_utf8_lossy(&help.stdout).contains("Encoder") {
        bail!("{}",crate::local_format!("Не удалось проверить {encoder}: {}","{nwb_part0} {encoder}: {}",[nwb_part0="Could not check"], String::from_utf8_lossy(&help.stderr).trim()));
    }
    Ok(crate::settings::text("Энкодер найден в сборке FFmpeg. Поддержка конкретной видеокартой проверится пробным запуском кодирования.").into())
}

fn parse_rate(value: Option<&str>, fallback: f64) -> f64 {
    let Some(value) = value.filter(|v| !v.is_empty() && *v != "0/0" && *v != "N/A") else { return fallback; };
    if let Some((num, den)) = value.split_once('/') {
        let n = num.parse::<f64>().unwrap_or(fallback);
        let d = den.parse::<f64>().unwrap_or(0.0);
        if d.abs() < f64::EPSILON { fallback } else { n / d }
    } else {
        value.parse::<f64>().unwrap_or(fallback)
    }
}

fn count_source_frames(path:&Path,ffprobe:&Path,cancel:Option<&AtomicBool>)->Result<u64>{
    use std::{collections::VecDeque,sync::Mutex,time::SystemTime};
    type Entry=(PathBuf,PathBuf,u64,SystemTime,u64);
    static RECENT: Mutex<VecDeque<Entry>>=Mutex::new(VecDeque::new());
    let meta=fs::metadata(path)?;
    let modified=meta.modified().ok();
    if let Some(time)=modified && let Ok(cache)=RECENT.lock()
        && let Some(entry)=cache.iter().find(|e|e.0==path && e.1==ffprobe && e.2==meta.len() && e.3==time){
        return Ok(entry.4);
    }
    let counted=output_interruptible(hidden_command(ffprobe)
        .args(["-v","error","-select_streams","V:0","-count_frames",
            "-show_entries","stream=nb_read_frames","-of","json"]).arg(path),cancel)?;
    if !counted.status.success(){return Ok(0);}
    let info: Value=serde_json::from_slice(&counted.stdout)?;
    let frames=json_u64(info["streams"][0].get("nb_read_frames"),0);
    if frames>0 && let Some(time)=modified && let Ok(mut cache)=RECENT.lock(){
        if cache.len()>=128 {cache.pop_front();}
        cache.push_back((path.into(),ffprobe.into(),meta.len(),time,frames));
    }
    Ok(frames)
}

fn source_rate(video: &Value) -> f64 {
    let rate=|key:&str|parse_rate(video[key].as_str(),0.);
    let nominal=rate("r_frame_rate");
    let avg=rate("avg_frame_rate");
    // Some DV demuxers report the time base (e.g. 60000) as the frame rate.
    if nominal.is_finite() && nominal>0. && (avg<=0. || !avg.is_finite()
        || (video["codec_name"]=="dvvideo" && avg>nominal*10.)) {
        nominal
    } else if avg.is_finite() && avg>0. { avg } else { 30. }
}

#[test]
fn legacy_rates() {
    assert_eq!(source_rate(&serde_json::json!({"avg_frame_rate":"0/0","r_frame_rate":"25/1"})),25.);
    assert_eq!(source_rate(&serde_json::json!({"codec_name":"dvvideo","avg_frame_rate":"60000/1","r_frame_rate":"25/1"})),25.);
    assert_eq!(source_rate(&serde_json::json!({"avg_frame_rate":"25/1","r_frame_rate":"50/1"})),25.);
}

fn json_u64(v: Option<&Value>, fallback: u64) -> u64 {
    v.and_then(|x| x.as_str().and_then(|s| s.parse().ok()).or_else(|| x.as_u64()).or_else(|| x.as_f64().map(|n| n as u64))).unwrap_or(fallback)
}

fn json_string(v: Option<&Value>) -> String {
    v.and_then(Value::as_str).unwrap_or_default().to_string()
}

fn stream_rotation(video: &Value) -> (f64, bool) {
    fn number(value: &Value) -> Option<f64> {
        value.as_f64().or_else(|| value.as_str()?.parse().ok())
            .filter(|angle| angle.is_finite())
    }
    // A display matrix takes precedence over the legacy rotate tag.
    if let Some(angle) = video["side_data_list"].as_array()
        .and_then(|items| items.iter().find_map(|side| number(&side["rotation"])))
    {
        (angle, false)
    } else if let Some(angle) = video["tags"].as_object()
        .and_then(|tags| tags.iter().find(|(key, _)| key.eq_ignore_ascii_case("rotate")))
        .and_then(|(_, value)| number(value))
    {
        (angle, true)
    } else {
        (0.0, false)
    }
}

pub fn probe_media(path: &Path, ffprobe: &Path) -> Result<MediaInfo> {
    probe_media_interruptible(path, ffprobe, None)
}

pub(crate) fn probe_media_interruptible(path: &Path, ffprobe: &Path, cancel: Option<&AtomicBool>) -> Result<MediaInfo> {
    let output = output_interruptible(hidden_command(ffprobe)
        .args([
            "-v", "error",
            "-show_entries",
            "chapter=start_time,end_time:chapter_tags=title:format=duration,bit_rate:stream=duration,nb_frames,index,codec_type,codec_name,channels,channel_layout,sample_rate,bit_rate,width,height,avg_frame_rate,r_frame_rate,pix_fmt,color_range,color_space,color_transfer,color_primaries,chroma_location,profile,bits_per_raw_sample,sample_aspect_ratio:stream_tags=language,title,handler_name,rotate,DURATION,BPS,BPS-eng:stream_side_data=rotation:stream_disposition=attached_pic",
            "-of", "json",
        ])
        .arg(path), cancel)
        .with_context(|| crate::local_format!("Не удалось запустить ffprobe для {}","{nwb_part0} {}",[nwb_part0="Could not launch ffprobe for"], path.display()))?;
    if !output.status.success() {
        bail!("{}",crate::local_format!("Не удалось прочитать файл:\n{}","{nwb_part0}\n{}",[nwb_part0="Could not read file:"], String::from_utf8_lossy(&output.stderr).trim()));
    }
    let data: Value = serde_json::from_slice(&output.stdout)
        .with_context(|| crate::local_format!("ffprobe вернул некорректный JSON для {}","{nwb_part0} {}",[nwb_part0="Invalid JSON from ffprobe for"], path.display()))?;
    let duration = data["format"]["duration"].as_str().and_then(|s| s.parse::<f64>().ok())
        .or_else(|| data["format"]["duration"].as_f64()).unwrap_or(0.0);
    let streams = data["streams"].as_array().cloned().unwrap_or_default();
    let video = streams.iter().find(|s| s["codec_type"].as_str() == Some("video") && s["disposition"]["attached_pic"].as_i64().unwrap_or(0) == 0)
        .ok_or_else(|| anyhow!("{}",crate::local_format!("В файле нет видеодорожки: {}","{nwb_part0} {}",[nwb_part0="No video stream in"], path.display())))?;
    let video_duration = video["duration"].as_str().and_then(|v|v.parse::<f64>().ok())
        .or_else(|| {
            let mut fields=video["tags"]["DURATION"].as_str()?.split(':');
            let mut part=|| fields.next()?.parse::<f64>().ok();
            Some(part()?*3600.+part()?*60.+part()?)
        }).filter(|v|v.is_finite() && *v>0.).unwrap_or(duration);
    let mut audio_streams = Vec::new();
    for stream in streams.iter().filter(|s| s["codec_type"].as_str() == Some("audio")) {
        let tags = &stream["tags"];
        let channels = json_u64(stream.get("channels"), 2).max(1) as usize;
        let sample_rate = json_u64(stream.get("sample_rate"), 48_000).max(8_000) as u32;
        audio_streams.push(AudioStream {
            index: json_u64(stream.get("index"), 0) as usize,
            codec_name: json_string(stream.get("codec_name")).to_lowercase(),
            channels,
            channel_layout: json_string(stream.get("channel_layout")),
            sample_rate,
            bit_rate: json_u64(stream.get("bit_rate"), 0),
            language: json_string(tags.get("language")),
            title: json_string(tags.get("title")),
        });
    }
    let width = json_u64(video.get("width"), 1920).max(1) as u32;
    let height = json_u64(video.get("height"), 1080).max(1) as u32;
    let fps = source_rate(video);
    let mut duration=duration;
    let mut video_duration=video_duration;
    if !duration.is_finite() || duration<=0. {
        duration=video_duration;
        if !duration.is_finite() || duration<=0. {
            // Headerless video streams often have neither timestamps nor a frame count.
            let mut frames=json_u64(video.get("nb_frames"),0);
            if frames==0 {
                frames=count_source_frames(path,ffprobe,cancel)?;
            }
            video_duration=frames as f64/fps;
            duration=video_duration;
        }
    }
    if !duration.is_finite() || duration <= 0.0 {
        bail!("{}",crate::local_format!("Не удалось определить длительность видео: {}","{nwb_part0} {}",[nwb_part0="Unknown video duration:"], path.display()));
    }
    let (rotation, legacy_rotation) = stream_rotation(video);
    let chapters=data["chapters"].as_array().into_iter().flatten().filter_map(|ch|{
        let start=ch["start_time"].as_str()?.parse::<f64>().ok()?;
        (start.is_finite() && start>=0.).then(||(start,json_string(ch["tags"].get("title"))))
    }).collect();
    let embedded_text=streams.iter().filter(|s|s["codec_type"]=="subtitle" &&
        matches!(s["codec_name"].as_str(),Some("ass"|"ssa"|"subrip"|"mov_text"|"webvtt"|"text"|"microdvd"|"sami"|"subviewer")))
        .filter_map(|s|Some((s["index"].as_u64()? as usize,
            s["tags"]["language"].as_str().unwrap_or("und").to_owned(),
            s["tags"]["title"].as_str().or_else(||s["tags"]["handler_name"].as_str()).unwrap_or("").to_owned())))
        .collect();
    Ok(MediaInfo { embedded_text, chapters,
        video_codec:json_string(video.get("codec_name")),video_bps:json_u64(video.get("bit_rate"),json_u64(video["tags"].get("BPS").or_else(||video["tags"].get("BPS-eng")),0)),
        duration, video_duration, width, height, fps,
        audio_streams,
        pix_fmt: json_string(video.get("pix_fmt")),
        color_range: json_string(video.get("color_range")),
        color_space: json_string(video.get("color_space")),
        color_transfer: json_string(video.get("color_transfer")),
        color_primaries: json_string(video.get("color_primaries")),
        chroma_location: json_string(video.get("chroma_location")),
        sample_aspect_ratio: json_string(video.get("sample_aspect_ratio")),
        rotation, legacy_rotation,
    })
}

// Treat the nominal 30 preset as source rate for both decimal and NTSC inputs.
pub fn effective_fps(source:f64,target:f64)->f64{
    let nominal=|v:f64| (v-30.).abs()<1e-8 || (v-29.97).abs()<=0.0001;
    if nominal(source) && nominal(target){source}else{target}
}
pub(crate) fn rate_arg(f:f64)->String{
    for num in [24000,48000,60000,72000,90000,120000] {
        if (f-num as f64/1001.).abs()<1e-8 {return format!("{num}/1001");}
    }
    if (f-30000./1001.).abs()<1e-8 {"30000/1001".into()}
    else if (f-29.97).abs()<1e-8 {"2997/100".into()}
    else {((f*1_000_000.).round()/1_000_000.).to_string()}
}

pub fn limit_to_sources(p: &mut Preset, (side, rate): (u32, f64)) -> bool {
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
    if p.fps_mode != "source" && effective_fps(rate,p.fps_mode.parse::<f64>().unwrap_or(p.fps)) > rate + 0.0001 {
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
    assert!(limit_to_sources(&mut p, (720, 59.94)));
    assert_eq!((&*p.resolution_mode, &*p.fps_mode), ("source", "source"));
    p.resolution_mode = "custom".into();
    p.width = 720;
    p.height = 1280;
    p.fps_mode = "custom".into();
    p.fps = 23.976;
    assert!(!limit_to_sources(&mut p, (720, 24.)));
    assert!(limit_to_sources(&mut p, (720, 23.975)));
}
/// Bound old presets and restored jobs independently of UI input limits.
pub fn selected_output_params(preset: &Preset, info: &MediaInfo) -> (u32, u32, f64) {
    let short_side = match preset.resolution_mode.as_str() {
        "2160p" | "3840x2160" => Some(2160),
        "1440p" | "2560x1440" => Some(1440),
        "1080p" | "1920x1080" => Some(1080),
        "360p"=>Some(360),
        "480p"=>Some(480),
        "576p"=>Some(576),
        "720p" | "1280x720" => Some(720),
        // Preserve compatibility with old presets containing width and height.
        "custom" => Some(preset.width.min(preset.height)),
        _ => None,
    };
    let short_side = if preset.output_format.animation() {
        Some(short_side.unwrap_or(720).min(720))
    } else { short_side };
    let (source_w, source_h) = preset.fx.geometry(info);
    let (width, height) = if let Some(short) = short_side.filter(|&v| (v as f64) < source_w.min(source_h)) {
        let short = even_dimension(short as f64);
        if source_w <= source_h {
            (short, even_dimension(short as f64 * source_h / source_w))
        } else {
            (even_dimension(short as f64 * source_w / source_h), short)
        }
    } else {
        (even_dimension(source_w), even_dimension(source_h))
    };
    let fps = if preset.fps_mode == "source" { info.fps } else { effective_fps(info.fps,preset.fps) };
    let max_rate = if preset.output_format==OutputFormat::Gif {50.0} else {240.0};
    (width, height, fps.clamp(1.0, max_rate).min(info.fps))
}

// NVENC's 4:2:0 formats require even dimensions. Choose the closest even
// integer rather than systematically truncating the long side.
fn even_dimension(value: f64) -> u32 {
    ((value / 2.0).round().clamp(1.0, (u32::MAX / 2) as f64) as u32) * 2
}

pub(crate) fn fit_dimensions(info: &MediaInfo, target_width: u32, target_height: u32) -> (u32, u32) {
    let (sw, sh) = info.display_dimensions();
    let scale = (target_width as f64 / sw).min(target_height as f64 / sh);
    let width = even_dimension(sw * scale).min(target_width);
    let height = even_dimension(sh * scale).min(target_height);
    (width, height)
}

fn ff_filter_escape(value: &str) -> String {
    let mut out = value.replace('\\', "/");
    for c in ['\\', ':', '\'', ',', '[', ']', ';'] {
        out = out.replace(c, &format!("\\{c}"));
    }
    out
}

fn watermark_position(position: &str, margin: u32) -> (String, String) {
    let m = margin.to_string();
    match position {
        "top-left" => (m.clone(), m),
        "top-right" => (format!("w-text_w-{m}"), m),
        "bottom-left" => (m.clone(), format!("h-text_h-{m}")),
        "center" => ("(w-text_w)/2".into(), "(h-text_h)/2".into()),
        _ => (format!("w-text_w-{m}"), format!("h-text_h-{m}")),
    }
}

// CUDA scaling is safe to attempt for unrotated 4:2:0 frames. Other
// geometries and formats retain the original software filter graph.
pub(crate) fn cuda_scale_eligible(info: &MediaInfo) -> bool {
    info.rotation.abs() < 0.001 && !info.legacy_rotation
        && matches!(info.pix_fmt.as_str(), "yuv420p" | "yuv420p10le" | "nv12" | "p010le")
}

fn make_preview_frame(fx:&crate::studio::Fx,ffmpeg: &Path, source: &Path, info: &MediaInfo, timestamp: f64, output: &Path, width: u32, height: u32, cancel: Option<&AtomicBool>) -> Result<()> {
    let mut last_error = String::new();
    for gpu in [true, false] {
    let mut command = hidden_command(ffmpeg);
    let cuda_scale = gpu && fx.filters(info).is_empty() && cuda_scale_eligible(info);
    if gpu { command.args(["-hwaccel", "cuda"]); }
    if cuda_scale { command.args(["-hwaccel_output_format", "cuda"]); }
    let filter = if cuda_scale {
        let fmt = if matches!(info.pix_fmt.as_str(), "yuv420p10le" | "p010le") { "p010le" } else { "nv12" };
        format!("scale_cuda={width}:{height}:format={fmt}:interp_algo=lanczos,hwdownload,format={fmt},setsar=1")
    } else { format!("{}{}scale={width}:{height}:flags=lanczos,setsar=1", info.legacy_rotation_filter(),fx.filters(info)) };
    command.args(["-y", "-hide_banner", "-loglevel", "error", "-ss"])
        .arg(format!("{timestamp:.6}"));
    if info.legacy_rotation { command.arg("-noautorotate"); }
    let result = output_interruptible(command.arg("-i")
        .arg(source)
        .args(["-map", "0:V:0", "-frames:v", "1", "-vf"])
        .arg(filter)
        .arg(output), cancel)
        .with_context(|| crate::settings::text("Не удалось запустить FFmpeg для извлечения превью"))?;
    if result.status.success() && fs::metadata(output).is_ok_and(|m| m.len() > 0) { return Ok(()); }
    last_error = String::from_utf8_lossy(&result.stderr).into_owned();
    let _ = fs::remove_file(output);
    }
    bail!("{}",crate::local_format!("Не удалось извлечь выбранный кадр превью.\n{last_error}","{nwb_part0}\n{last_error}",[nwb_part0="Could not extract preview frame."]))
}

pub fn output_plan(source:&Path,preset:&Preset)->(PathBuf,String){
    let parent=source.parent().unwrap_or_else(||Path::new("."));
    let dir=if preset.save_to_source_folder {parent.to_owned()}
        else if !preset.output_dir.trim().is_empty(){PathBuf::from(preset.output_dir.trim())}
        else {parent.join("NWB VIDEO")};
    let stem=source.file_stem().and_then(OsStr::to_str).unwrap_or("video");
    (dir,format!("{}{}{}",preset.prefix,stem,preset.suffix))
}

pub fn build_output_path(source: &Path, preset: &Preset) -> Result<PathBuf> {
    let (target_dir,name)=output_plan(source,preset);
    anyhow::ensure!(!name.contains(['/', '\\']) && !name.is_empty(),"{}",crate::settings::pick("Проверьте префикс и суффикс имени файла","Check the filename prefix and suffix"));
    fs::create_dir_all(&target_dir).with_context(|| crate::local_format!("Не удалось создать папку {}","{nwb_part0} {}",[nwb_part0="Cannot create folder"], target_dir.display()))?;
    let original = source.canonicalize().unwrap_or_else(|_| source.to_path_buf());
    let ext = preset.output_format.ext();
    let mut candidate = target_dir.join(format!("{name}.{ext}"));
    let mut index = 1u32;
    while candidate.exists() || candidate.canonicalize().ok().as_ref() == Some(&original) {
        candidate = target_dir.join(format!("{name}_{index}.{ext}"));
        index += 1;
    }
    Ok(candidate)
}

fn pick_aac_bitrate(preset: &Preset, track: Option<&AudioStream>) -> String {
    const ALLOWED: [u32; 6] = [96, 128, 160, 192, 256, 320];
    if preset.audio_mode == "copy" {
        if let Some(track) = track {
            let target = if track.bit_rate > 0 {
                (track.bit_rate as f64 / 1000.0).round().clamp(96.0, 320.0) as u32
            } else if track.channels >= 6 { 320 } else if track.channels >= 4 { 256 } else { 192 };
            let nearest = ALLOWED.iter().min_by_key(|v| v.abs_diff(target)).copied().unwrap_or(192);
            return format!("{nearest}k");
        }
    }
    if matches!(preset.audio_bitrate.as_str(), "96k" | "128k" | "160k" | "192k" | "256k" | "320k") {
        preset.audio_bitrate.clone()
    } else { "192k".into() }
}

fn channel_layout_for(channels: usize, preferred: &str) -> String {
    if !preferred.trim().is_empty() && !matches!(preferred, "unknown" | "N/A") {
        preferred.to_string()
    } else {
        match channels {
            1 => "mono", 2 => "stereo", 6 => "5.1", 8 => "7.1", _ => "stereo",
        }.into()
    }
}

#[derive(Clone)]
struct ClipInput {
    origin: f64,
    name: String,
    index: usize,
    info: MediaInfo,
}

#[derive(Clone)]
pub(crate) struct Timeline {
    joins:Vec<(PathBuf,MediaInfo)>,
    kept: Vec<crate::edit::Span>,
    main_length:f64,
    pub(crate) main: MediaInfo,
    intro: Option<(PathBuf, MediaInfo)>,
    outro: Option<(PathBuf, MediaInfo)>,
    preview_duration: f64,
    full_duration: f64,
}
impl Timeline {
    pub(crate) fn new(source: &Path, preset: &Preset, ffprobe: &Path, cancel: Option<&AtomicBool>) -> Result<Self> {
        let main = probe_media_interruptible(source, ffprobe, cancel)?;
        let mut joins=Vec::new();
        for path in &preset.fx.join {joins.push((path.clone(),probe_media_interruptible(path,ffprobe,cancel)?));}
        let intro = if preset.intro_enabled && !preset.intro_path.trim().is_empty() {
            let path = PathBuf::from(&preset.intro_path);
            let info = probe_media_interruptible(&path, ffprobe, cancel)?;
            Some((path, info))
        } else { None };
        let (_, _, fps) = selected_output_params(preset, &main);
        let kept=crate::edit::retained(&preset.cuts,main.video_duration,fps);
        let main_length=if preset.cuts.is_empty() && preset.fx.speed==1. {main.duration}else{kept.iter().map(|(a,b)|b-a).sum::<f64>()/preset.fx.speed};
        if main_length<=0. {bail!(crate::settings::text("После вырезания не осталось кадров"))}
        let outro = if preset.use_outro(main_length) {
            let path = PathBuf::from(&preset.outro_path);
            let info = probe_media_interruptible(&path, ffprobe, cancel)?;
            Some((path, info))
        } else { None };
        let preview_duration = if preset.preview_enabled {
            (if fps <= 30.0 { 6.0 } else if fps <= 60.0 { 12.0 } else { 18.0 }) / fps
        } else { 0.0 };
        let full_duration = preview_duration + main_length + joins.iter().map(|x|x.1.duration).sum::<f64>()
            + intro.as_ref().map_or(0.0, |(_, i)| i.duration)
            + outro.as_ref().map_or(0.0, |(_, i)| i.duration);
        Ok(Self { joins,kept,main_length,main, intro, outro, preview_duration, full_duration })
    }
    fn edited(&self,p:&Preset)->bool {
        self.has_extras() || !p.cuts.is_empty() || p.fx!=Default::default()
    }
    fn has_extras(&self) -> bool {
        !self.joins.is_empty() || self.preview_duration > 0.0 || self.intro.is_some() || self.outro.is_some()
    }
    fn any_audio(&self) -> bool {
        self.joins.iter().any(|x|x.1.has_audio()) || self.main.has_audio() || self.intro.as_ref().is_some_and(|(_, i)| i.has_audio())
            || self.outro.as_ref().is_some_and(|(_, i)| i.has_audio())
    }
}

#[derive(Clone, Copy, Debug)]
struct SizeSample {
    clip: &'static str,
    start: f64,
    length: f64,
    timeline_start: f64,
}

fn sample_windows(clip: &'static str, duration: f64, timeline_offset: f64, detailed: bool) -> Vec<SizeSample> {
    // Short clips are measured in full; longer clips are stratified over the whole timeline.
    let count = if duration > 1800.0 { 7 } else { 5 };
    let max_windows = if detailed { count * 2 } else { count };
    let length = if detailed { 12.0 } else { 10.0 };
    if duration <= (max_windows as f64 * length) {
        return vec![SizeSample { clip, start: 0.0, length: duration, timeline_start: timeline_offset }];
    }
    let stride = duration / max_windows as f64;
    (0..max_windows).map(|n| {
        let start = (n as f64 + 0.5) * stride - length / 2.0;
        SizeSample { clip, start, length, timeline_start: timeline_offset + start }
    }).collect()
}

#[cfg(test)]
pub fn build_ffmpeg_command(
    ffmpeg: &Path,
    ffprobe: &Path,
    source: &Path,
    preset: &Preset,
    output_path: &Path,
    temp_dir: &Path,
) -> Result<(Vec<String>, f64)> {
    let timeline = Timeline::new(source, preset, ffprobe, None)?;
    build_timeline_command(ffmpeg, source, preset, output_path, temp_dir, &timeline, None, None)
}

fn build_timeline_command(
    ffmpeg: &Path,
    source: &Path,
    preset: &Preset,
    output_path: &Path,
    temp_dir: &Path,
    timeline: &Timeline,
    sample: Option<SizeSample>,
    cancel: Option<&AtomicBool>,
) -> Result<(Vec<String>, f64)> {
    let format=preset.output_format;
    let animated=format.animation();
    let mkv=format==OutputFormat::Mkv;
    let gif=format==OutputFormat::Gif;
    if animated {
        anyhow::ensure!(!preset.copy_video && (gif || preset.allows_codec(&preset.codec)),
            "Compact animations require H.265");
    }
    if preset.hard_conflict() { bail!("{}", Preset::copy_error()); }
    if preset.copy_video && (timeline.has_extras() || preset.fx != Default::default() || !preset.watermarks.is_empty()) {
        bail!("{}",crate::settings::pick("Для монтажа снимите галочку «Копировать видео».","Uncheck Copy video to edit frames."));
    }
    let main_info = &timeline.main;
    let (width, height, fps) = selected_output_params(preset, main_info);
    let fps_arg=rate_arg(fps);
    let splice=preset.copy_video && !preset.cuts.is_empty();
    let ten=preset.copy_source_params && (main_info.pix_fmt.contains("10")||main_info.pix_fmt.contains("p010"));
    let output_pix_fmt = if gif { "rgb24" } else if preset.codec=="libvvenc" || (crate::hardware::cpu(&preset.codec) && ten) {"yuv420p10le"} else if preset.copy_source_params && (main_info.pix_fmt.contains("10") || main_info.pix_fmt.contains("p010")) { "p010le" } else if preset.codec.ends_with("_amf") || preset.codec.ends_with("_qsv") || preset.codec.ends_with("_vaapi") {"nv12"} else { "yuv420p" };
    let include = |name: &str| sample.is_none_or(|s| s.clip == name);
    let preview_path = if timeline.preview_duration > 0.0 && include("preview") {
        let path = temp_dir.join("preview_selected.png");
        let timestamp=preview_timestamps(main_info,&preset.cuts)[preset.preview_frame_index.min(29)];
        make_preview_frame(&preset.fx,ffmpeg, source, main_info, timestamp, &path, width, height, cancel)?;
        Some(path)
    } else { None };
    let preview_duration = timeline.preview_duration;
    let full_duration = timeline.full_duration;
    let volume_db = preset.audio_volume_db.clamp(-20.0, 20.0);

    let mut args = vec!["-y".into(), "-hide_banner".into(), "-loglevel".into(), "error".into(), "-stats_period".into(), "0.5".into()];
    if !gif {
        // Native GIF reserves stdout for raw RGB frames.
        args.extend(["-progress".into(),"pipe:1".into()]);
    }
    if preset.delete_source_after || gif {args.push("-xerror".into());}
    let upload=if !gif && !preset.copy_video && preset.codec.ends_with("_vaapi"){
        args.extend(["-vaapi_device".into(),crate::hardware::va_device()]);
        ",hwupload"
    }else{""};
    let mut clip_inputs: Vec<ClipInput> = Vec::new();
    let mut input_index = 0usize;

    if let Some(preview) = &preview_path {
        args.extend(["-loop".into(), "1".into(), "-framerate".into(), fps_arg.clone(), "-t".into(), format!("{preview_duration:.9}"), "-i".into(), preview.to_string_lossy().to_string()]);
        // The still was already normalized to the main picture geometry.
        clip_inputs.push(ClipInput { origin:0., name: "preview".into(), index: input_index, info: MediaInfo { duration: preview_duration, width, height, fps, ..Default::default() } });
        input_index += 1;
    }
    let mut main_index = 0usize;
    let mut clips = vec![
        ("intro", timeline.intro.as_ref().map(|(p, i)| (p.as_path(), i))),
        ("main", Some((source, main_info))),
        ("outro", timeline.outro.as_ref().map(|(p, i)| (p.as_path(), i))),
    ];
    for (i,(path,info)) in timeline.joins.iter().enumerate(){clips.insert(2+i,("join",Some((path.as_path(),info))));}
    let mut join_index=0;
    for (name, data) in clips {
        if name=="join"{join_index+=1;if sample.is_some_and(|s|s.clip=="join" && join_index!=timeline.joins.len()){continue}}
        if !include(name) { continue; }
        let Some((path, info)) = data else { continue; };
        let speed=if name=="main"{preset.fx.speed}else{1.};let edited=name=="main" && (!preset.cuts.is_empty()||speed!=1.);
        let ranges=if edited{
            if let Some(window)=sample{
                crate::edit::window(&timeline.kept,window.start*speed,window.length*speed)
            }else{timeline.kept.clone()}
        }else if let Some(window)=sample{
            vec![(window.start,window.start+window.length)]
        }else{vec![(0.,info.duration)]};
        if name=="main"{main_index=input_index;}
        for (start,end) in ranges {
            let mut segment=info.clone();
            if edited || sample.is_some(){
                args.extend(["-ss".into(),format!("{start:.9}"),"-t".into(),format!("{:.9}",end-start)]);
                segment.duration=(end-start)/speed;
                segment.video_duration=segment.duration;
                if edited {args.extend(["-threads:v".into(),"2".into()]);}
            }
            if segment.legacy_rotation {args.push("-noautorotate".into());}
            args.extend(["-i".into(),path.to_string_lossy().into_owned()]);
            clip_inputs.push(ClipInput{origin:start,name:name.into(),index:input_index,info:segment});
            input_index+=1;
        }
    }
    let splice_index=input_index;
    if splice {
        args.extend(["-f".into(),"concat".into(),"-safe".into(),"1".into(),"-i".into(),temp_dir.join("join.ffconcat").to_string_lossy().into_owned()]);
        input_index+=1;
    }
    let soft = !animated && preset.track.is_some() && preset.subtitles.soft && sample.is_none();
    let cover_index = if let Some(preview) = preview_path.as_ref().filter(|_|format==OutputFormat::Mp4) {
        args.push("-i".into()); args.push(preview.to_string_lossy().to_string());
        let value = input_index; input_index += 1; Some(value)
    } else { None };
    let frame_time = |seconds:f64| if preset.copy_video {seconds} else {(seconds*fps).round()/fps};
    let main_span = frame_time(main_info.video_duration).min(main_info.video_duration);
    let mut map_subs=Vec::new();
    let mut embedded_maps=Vec::new();
    let mut embedded_inputs=0usize;
    for (i,track) in preset.imports().enumerate().filter(|_|soft) {
        let dir=temp_dir.join(format!("subs{i}"));
        fs::create_dir_all(&dir)?;
        let delay = preview_duration + timeline.intro.as_ref().map_or(0.,|(_,i)|frame_time(i.video_duration));
        let adjusted=if preset.cuts.is_empty()&&preset.fx.speed==1.{None}else{Some(if preset.fx.speed==1.{track.edited(&timeline.kept)?}else{track.tempo(&timeline.kept,preset.fx.speed)?})};
        let track=adjusted.as_ref().unwrap_or(track);
        if track.count>0{
            let span=if adjusted.is_some(){timeline.main_length}else{main_span};
            let path=track.write(&dir,span,&preset.subtitles)?;
            args.extend(["-itsoffset".into(),format!("{delay:.9}"),"-i".into(),path.to_string_lossy().into_owned()]);
            map_subs.push(track.name.clone());
        }
    }
    if !animated && sample.is_none() {
        let delay=preview_duration+timeline.intro.as_ref().map_or(0.,|(_,i)|frame_time(i.video_duration));
        for (index,lang,title) in &main_info.embedded_text {
            if preset.excluded_subs.contains(index) { continue; }
            let mapping=if preset.cuts.is_empty() && preset.fx.speed==1. && delay==0. {
                format!("{main_index}:{index}")
            } else {
                // A trimmed input contains only one segment. Retime from the full source.
                let file=temp_dir.join(format!("embedded-{index}.srt"));
                let out=output_interruptible(hidden_command(ffmpeg).args(["-nostdin","-v","error","-y","-i"])
                    .arg(source).args(["-map",&format!("0:{index}"),"-c:s","srt"]).arg(&file),cancel)?;
                if !out.status.success(){bail!("{}",String::from_utf8_lossy(&out.stderr));}
                if fs::metadata(&file)?.len()==0 {continue;}
                let track=crate::subtitles::Track::load(&file)?.tempo(&timeline.kept,preset.fx.speed)?;
                if track.count==0 {continue;}
                fs::write(&file,track.text)?;
                args.extend(["-itsoffset".into(),format!("{delay:.9}"),"-i".into(),file.to_string_lossy().into_owned()]);
                embedded_inputs+=1;
                format!("{}:s:0",input_index+map_subs.len()+embedded_inputs-1)
            };
            embedded_maps.push((mapping,lang,title));
        }
    }


    let mut filter_parts = Vec::<String>::new();
    if !preset.copy_video {
    let mut video_labels = Vec::<String>::new();
    for (n, clip) in clip_inputs.iter().enumerate() {
        let label = format!("v{n}");
        video_labels.push(format!("[{label}]"));
        // The main picture defines the canvas and is never fitted to a fixed
        // landscape rectangle. Other clips are fitted without stretching.
        let (fit_w, fit_h) = if clip.name == "main" || clip.name == "preview" {
            (width, height)
        } else {
            fit_dimensions(&clip.info, width, height)
        };
        let picture=format!("{}:V:0]",clip.index);
        let mut rotation_filter = clip.info.legacy_rotation_filter();
        if clip.name=="main"{
            rotation_filter.push_str(&preset.fx.filters(main_info));
        }
        let mut subs=String::new();
        if !animated && clip.name=="main" && !preset.subtitles.soft {
            for (i,track) in preset.imports().enumerate(){
                let dir=temp_dir.join(format!("subs{i}"));
                fs::create_dir_all(&dir)?;
                subs.push(',');
                subs.push_str(&track.filter(&dir,&preset.subtitles,main_span,clip.origin)?);
            }
        }
        let timing=if clip.name=="main"&&preset.fx.speed!=1.{format!(",setpts=(PTS-STARTPTS)/{},fps={fps_arg}",preset.fx.speed)}else{String::new()};
        filter_parts.push(format!(
            "[{}setpts=PTS-STARTPTS,{rotation_filter}scale={fit_w}:{fit_h}:flags=lanczos,setsar=1,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2:color=black,fps={fps_arg},settb=AVTB{subs}{timing},format={output_pix_fmt}[{label}]",
            picture
        ));
    }
    if video_labels.len() == 1 {
        filter_parts.push(format!("{}null[basev]", video_labels[0]));
    } else {
        filter_parts.push(format!("{}concat=n={}:v=1:a=0[basev]", video_labels.join(""), video_labels.len()));
    }
    let mut current_label = "basev".to_string();
    let sample_offset = sample.map_or(0.0, |s| s.timeline_start);
    if sample_offset > 0.0 && !preset.watermarks.is_empty() {
        filter_parts.push(format!("[{current_label}]setpts=PTS+{sample_offset:.9}/TB[samplewm]"));
        current_label = "samplewm".into();
    }
    let wm_scale = (width.min(height) as f64 / 1080.0).clamp(0.05, 99.0);
    for (wm_index, watermark) in preset.watermarks.iter().enumerate() {
        apply_watermark_filter(&mut filter_parts, &mut current_label, watermark, wm_index, wm_scale, full_duration, temp_dir, sample)?;
    }
    let reset_pts = if sample_offset > 0.0 && !preset.watermarks.is_empty() { "setpts=PTS-STARTPTS," } else { "" };
    filter_parts.push(format!("[{current_label}]{reset_pts}format={output_pix_fmt}{upload}[vout]"));

    }
    let map_video = |args: &mut Vec<String>, filters: &[String]| {
        if !filters.is_empty() {args.extend(["-filter_complex".into(), filters.join(";")]);}
        args.extend(["-map".into(), if splice {format!("{splice_index}:V:0")} else if preset.copy_video {"0:V:0".into()} else {"[vout]".into()}]);
    };
    if gif {
        map_video(&mut args, &filter_parts);
        args.extend(["-an","-sn","-dn","-c:v","rawvideo","-threads:v","1","-fps_mode","passthrough","-pix_fmt","rgb24","-f","rawvideo","pipe:1"].map(String::from));
        return Ok((args,full_duration));
    }
    let plan=if animated {Some(&[][..])} else {preset.audio_plan.as_deref()};
    let selected:Vec<_>=plan.unwrap_or_default().iter().map(|r|r.info.clone()).collect();
    let main_audio_streams=if plan.is_some(){&selected}else{&main_info.audio_streams};
    let mut next_input=input_index+map_subs.len()+embedded_inputs;
    let main_audio_count = main_audio_streams.len();
    let needs_timeline = preset.fx.speed!=1. || timeline.has_extras() || !preset.cuts.is_empty();
    let needs_volume = volume_db.abs() > 0.01;
    let copyable_audio = |codec:&str| MP4_AUDIO_COPY_CODECS.contains(&codec)
        || (mkv && matches!(codec,"flac"|"opus"|"vorbis"|"dts"|"truehd"|"pcm_s16le"|"pcm_s24le"|"pcm_s32le"));
    let codecs_ok_for_copy = !main_audio_streams.is_empty() && main_audio_streams.iter().all(|t| copyable_audio(&t.codec_name));
    let mix=main_audio_count>1 && plan.is_some_and(|rows|rows.iter().any(|r|r.mix));
    let can_stream_copy = !mix && plan.is_none_or(|rows|rows.iter().all(|r|r.copyable())) && preset.audio_mode == "copy" && !needs_volume && !needs_timeline && main_audio_count > 0 && codecs_ok_for_copy;
    let any_clip_audio = plan.map_or_else(||timeline.any_audio(),|v|!v.is_empty());
    let mut disposition=Vec::<String>::new();
    if let Some(rows)=plan{for(i,r)in rows.iter().enumerate(){disposition.extend([format!("-disposition:a:{i}"),if r.default{"default".into()}else{"0".into()}]);}}
    let mut audio_meta_args = Vec::<String>::new();
    let mut audio_codec_args = Vec::<String>::new();

    if animated {
        map_video(&mut args, &filter_parts);
        args.extend(["-an","-sn","-dn"].map(String::from));
    } else if can_stream_copy {
        map_video(&mut args, &filter_parts);
        for ai in 0..main_audio_count { args.extend(["-map".into(), format!("{main_index}:a:{}",plan.map_or(ai,|r|r[ai].number))]); }
        args.extend(["-c:a".into(), "copy".into()]);
    } else if main_audio_count == 0 && !any_clip_audio {
        map_video(&mut args, &filter_parts);
    } else {
        let track_count = main_audio_count.max(1);
        let mut mapped_audio_labels = Vec::new();
        for track_i in 0..track_count {
            if preset.copy_video && !splice && !mix && !needs_volume && preset.audio_mode=="copy"
                && let Some(row)=plan.and_then(|rows|rows.get(track_i)) && row.copyable() && copyable_audio(&row.info.codec_name) {
                mapped_audio_labels.push(format!("0:a:{}",row.number));
                audio_codec_args.extend([format!("-c:a:{track_i}"),"copy".into()]);
                continue;
            }
            let track = main_audio_streams.get(track_i);
            let channels = track.map(|t| t.channels).unwrap_or(2).clamp(1, 8);
            let sample_rate = track.map(|t| t.sample_rate).unwrap_or(48_000).max(8_000);
            let layout = channel_layout_for(channels, track.map(|t| t.channel_layout.as_str()).unwrap_or(""));
            let mut segment_labels = Vec::new();
            for (n, clip) in clip_inputs.iter().enumerate() {
                let seg = format!("ta{track_i}_{n}");
                let dur = if (preset.track.is_some() || !preset.cuts.is_empty()) && sample.is_none() && clip.name != "preview" {
                    frame_time(clip.info.video_duration)
                } else {clip.info.duration};
                if clip.name == "main" && track_i < main_audio_count {
                    let mut idx=clip.index;let mut ai=track_i;let mut fx=String::new();
                    if let Some(rows)=plan {
                        let r=&rows[track_i]; ai=r.number;
                        let(seek,lag)=r.timing(clip.origin);
                        if r.file.is_some()||r.delay!=0 {
                            idx=next_input;next_input+=1;
                            args.extend(["-ss".into(),format!("{seek:.9}"),"-t".into(),format!("{:.9}",dur*preset.fx.speed),"-vn".into(),"-i".into(),r.file.as_deref().unwrap_or(source).to_string_lossy().into_owned()]);
                        }
                        // FFmpeg 9.1 may stall when atempo consumes leading silence
                        // from adelay. Delay in output time, after adjusting tempo.
                        if lag>0{
                            let ms=(lag as f64/preset.fx.speed).round() as i64;
                            fx=format!("adelay={ms}:all=1,");
                        }
                    }
                    let audio=prep_audio(&format!("[{idx}:a:{ai}]"), &seg, dur, channels, sample_rate, &layout);
                    if preset.fx.speed!=1.{fx=format!("atempo={},{fx}",preset.fx.speed);}
                    filter_parts.push(audio.replacen("asetpts=PTS-STARTPTS,",&format!("asetpts=PTS-STARTPTS,{fx}"),1));
                } else if clip.name=="join" && track_i<clip.info.audio_streams.len(){
                    filter_parts.push(prep_audio(&format!("[{}:a:{track_i}]",clip.index),&seg,dur,channels,sample_rate,&layout));
                } else if clip.name != "main" && plan.map_or(track_i==0,|rows|rows.get(track_i).is_some_and(|r|r.default)) && clip.info.has_audio() && clip.name!="join" {
                    filter_parts.push(prep_audio(&format!("[{}:a:0]", clip.index), &seg, dur, channels, sample_rate, &layout));
                } else {
                    filter_parts.push(silence_filter(&seg, dur, sample_rate, &layout));
                }
                segment_labels.push(format!("[{seg}]"));
            }
            let post=plan.map(|rows|rows[track_i].filters(0)).unwrap_or_default();
            let out_label=if post.is_empty(){format!("aout{track_i}")}else{format!("pre{track_i}")};
            if segment_labels.len() == 1 {
                if needs_volume {
                    filter_parts.push(format!("{}volume={volume_db:.2}dB[{out_label}]", segment_labels[0]));
                } else {
                    filter_parts.push(format!("{}anull[{out_label}]", segment_labels[0]));
                }
            } else {
                let concat = format!("{}concat=n={}:v=0:a=1", segment_labels.join(""), segment_labels.len());
                if needs_volume { filter_parts.push(format!("{concat},volume={volume_db:.2}dB[{out_label}]")); }
                else { filter_parts.push(format!("{concat}[{out_label}]")); }
            }
            let label=if !post.is_empty() || mix {
                let next=format!("processed{track_i}");
                let tail=if mix {"aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo"} else {"anull"};
                filter_parts.push(format!("[{out_label}]{post}{tail}[{next}]"));
                next
            } else {out_label};
            mapped_audio_labels.push(label);
            if mix {continue}
            let bitrate = pick_aac_bitrate(preset, track);
            audio_codec_args.extend([format!("-c:a:{track_i}"), "aac".into(), format!("-b:a:{track_i}"), bitrate, format!("-ar:a:{track_i}"), sample_rate.to_string(), format!("-ac:a:{track_i}"), channels.to_string()]);
            if let Some(track) = track {
                if !track.language.trim().is_empty() { audio_meta_args.extend([format!("-metadata:s:a:{track_i}"), format!("language={}", track.language)]); }
                if !track.title.trim().is_empty() { audio_meta_args.extend([format!("-metadata:s:a:{track_i}"), format!("title={}", track.title)]); }
            }
        }
        if mix {
            let pads=mapped_audio_labels.iter().map(|s|format!("[{s}]")).collect::<String>();
            filter_parts.push(format!("{pads}amix=inputs={track_count}:duration=longest:normalize=0,alimiter=limit=0.98:level=0:latency=1[mixed]"));
            mapped_audio_labels=vec!["mixed".into()];
            disposition=vec!["-disposition:a:0".into(),"default".into()];
            audio_codec_args=vec!["-c:a:0".into(),"aac".into(),"-b:a:0".into(),pick_aac_bitrate(preset,None),"-ar:a:0".into(),"48000".into(),"-ac:a:0".into(),"2".into()];
        }
        map_video(&mut args, &filter_parts);
        for label in mapped_audio_labels {
            let stream=if label.starts_with("0:a:"){label}else{format!("[{label}]")};
            args.extend(["-map".into(), stream]);
        }
        args.extend(audio_codec_args);
    }

    if preset.copy_video {
        args.extend(["-c:v".into(),"copy".into()]);
        if splice && !mkv {
            let tag=match main_info.video_codec.as_str(){"hevc"=>"hev1","av1"=>"av01",_=>"avc3"};
            args.extend(["-tag:v".into(),tag.into()]);
        }
    } else {
    args.extend(crate::hardware::options(preset,output_pix_fmt));
    args.extend(["-r:v:0".into(),fps_arg.clone()]);
    for (field, option) in [
        (&main_info.color_primaries, "-color_primaries:v:0"),
        (&main_info.color_transfer, "-color_trc:v:0"),
        (&main_info.color_space, "-colorspace:v:0"),
        (&main_info.color_range, "-color_range:v:0"),
    ] {
        if !field.is_empty() && !matches!(field.as_str(), "unknown" | "unspecified" | "N/A") {
            args.extend([option.into(), field.clone()]);
        }
    }
    }
    if let Some(cover) = cover_index {
        args.extend(["-map".into(), format!("{cover}:v:0"), "-c:v:1".into(), "mjpeg".into(), "-pix_fmt:v:1".into(), "yuvj420p".into(), "-disposition:v:1".into(), "attached_pic".into(), "-strict".into(), "unofficial".into()]);
    }
    if !mix && let Some(rows)=plan {
        for (i,r) in rows.iter().enumerate(){
            let name=r.alias.trim();
            if !name.is_empty(){
                for tag in ["title","handler_name"]{
                    audio_meta_args.extend([format!("-metadata:s:a:{i}"),format!("{tag}={name}")]);
                }
            }
        }
    }
    args.extend(audio_meta_args);args.extend(disposition);
    if let Some(window) = sample.filter(|s| s.clip != "preview") {
        if can_stream_copy { args.extend(["-ss".into(), "0".into()]); }
        args.extend(["-t".into(), format!("{:.9}", window.length)]);
    }
    args.extend(["-map_metadata".into(), if animated {"-1".into()}else{main_index.to_string()}]);
    if !preset.copy_video {args.extend(["-metadata:s:v:0".into(), "rotate=0".into()]);}
    let keep_chapters=!animated && sample.is_none() && preset.copy_source_params && !timeline.edited(preset);
    args.extend(["-map_chapters".into(), if keep_chapters {main_index.to_string()} else {"-1".into()}]);
    for (i,name) in map_subs.iter().enumerate(){
        args.extend(["-map".into(), format!("{}:s:0",input_index+i),
            format!("-metadata:s:s:{i}"),format!("{}={name}",if mkv {"title"} else {"handler_name"}),
            format!("-disposition:s:{i}"),if i==0{"default".into()}else{"0".into()}]);
    }
    for (offset,(mapping,lang,title)) in embedded_maps.into_iter().enumerate(){
        let i=map_subs.len()+offset;
        args.extend(["-map".into(),mapping,format!("-metadata:s:s:{i}"),format!("language={lang}")]);
        if !title.is_empty(){args.extend([format!("-metadata:s:s:{i}"),format!("{}={title}",if mkv {"title"} else {"handler_name"})]);}
    }
    if mkv {
        args.extend(["-c:s","ass","-f","matroska"].map(String::from));
    } else {
        if animated { args.extend(["-tag:v:0","hvc1"].map(String::from)); }
        else {args.extend(["-c:s","mov_text"].map(String::from));}
        args.extend(["-movflags","+faststart","-f","mp4"].map(String::from));
    }
    args.push(output_path.to_string_lossy().into_owned());
    Ok((args, sample.map_or(full_duration, |s| s.length)))
}

fn apply_watermark_filter(parts: &mut Vec<String>, current_label: &mut String, wm: &Watermark, wm_index: usize, scale: f64, full_duration: f64, temp_dir: &Path, sample: Option<SizeSample>) -> Result<()> {
    let text = wm.text.trim();
    if text.is_empty() { return Ok(()); }
    let text_path = temp_dir.join(format!("watermark_{wm_index}.txt"));
    fs::write(&text_path, text).with_context(|| crate::local_format!("Не удалось сохранить текст водяного знака: {}","{nwb_part0} {}",[nwb_part0="Could not save watermark text:"], text_path.display()))?;
    let mut font_path = PathBuf::from(wm.font_path.trim());
    if !font_path.is_file() {
        let fallback = PathBuf::from(r"C:\Windows\Fonts\arial.ttf");
        font_path = if fallback.is_file() { fallback } else { PathBuf::new() };
    }
    let font_option = if !font_path.as_os_str().is_empty() {
        format!("fontfile='{}':", ff_filter_escape(&font_path.to_string_lossy()))
    } else { String::new() };
    let text_option = ff_filter_escape(&text_path.to_string_lossy());
    let font_size = ((wm.font_size.max(8) as f64 * scale).round() as u32).max(8);
    let margin = ((30.0 * scale).round() as u32).max(6);
    let opacity = (wm.opacity.min(100) as f64 / 100.0).clamp(0.0, 1.0);
    let duration = wm.duration.max(0.1);
    let fade_in = wm.fade_in.max(0.0);
    let fade_out = wm.fade_out.max(0.0);
    let (x, y) = watermark_position(&wm.position, margin);
    let border = if wm.outline && wm.outline_width > 0 {
        format!(":borderw={}:bordercolor=black", ((wm.outline_width as f64 * scale).round() as u32).max(1))
    } else { String::new() };
    let mut start = 60.0;
    let mut appearance_index = 0usize;
    while start < full_duration {
        let end = (start + duration).min(full_duration);
        if end > start && sample.is_none_or(|s| end > s.timeline_start && start < s.timeline_start + s.length) {
            let alpha = if fade_in > 0.0 && fade_out > 0.0 {
                format!("{opacity:.4}*if(lt(t-{start:.6},{fade_in:.6}),max(0,(t-{start:.6})/{fade_in:.6}),if(lt({end:.6}-t,{fade_out:.6}),max(0,({end:.6}-t)/{fade_out:.6}),1))")
            } else if fade_in > 0.0 {
                format!("{opacity:.4}*if(lt(t-{start:.6},{fade_in:.6}),max(0,(t-{start:.6})/{fade_in:.6}),1)")
            } else if fade_out > 0.0 {
                format!("{opacity:.4}*if(lt({end:.6}-t,{fade_out:.6}),max(0,({end:.6}-t)/{fade_out:.6}),1)")
            } else { format!("{opacity:.4}") };
            let out = format!("wm{wm_index}_{appearance_index}");
            parts.push(format!(
                "[{}]drawtext={font_option}textfile='{text_option}':fontsize={font_size}:fontcolor=white{border}:x={x}:y={y}:alpha='{alpha}':enable='between(t,{start:.6},{end:.6})'[{out}]",
                current_label
            ));
            *current_label = out;
            appearance_index += 1;
        }
        start += 300.0;
    }
    Ok(())
}

fn silence_filter(label: &str, duration: f64, sample_rate: u32, layout: &str) -> String {
    format!("anullsrc=channel_layout={layout}:sample_rate={sample_rate},atrim=0:{duration:.9},asetpts=PTS-STARTPTS[{label}]")
}

fn prep_audio(src: &str, label: &str, duration: f64, channels: usize, sample_rate: u32, layout: &str) -> String {
    let rate = sample_rate.clamp(8_000, 192_000);
    let channels = channels.clamp(1, 8);
    let layout = channel_layout_for(channels, layout);
    format!("{src}asetpts=PTS-STARTPTS,aresample={rate},aformat=sample_fmts=fltp:channel_layouts={layout},apad=whole_dur={duration:.9},atrim=0:{duration:.9},asetpts=PTS-STARTPTS[{label}]")
}

pub fn run_encode(
    ffmpeg: &Path,
    ffprobe: &Path,
    source: &Path,
    preset: &Preset,
    output: &Path,
    cancel: &AtomicBool,
    chapters_omitted: impl FnOnce(),
    mut progress: impl FnMut(u8, f64),
) -> Result<()> {
    let timeline = Timeline::new(source, preset, ffprobe, Some(cancel))?;
    let temp_dir = TempDir::new().context(crate::settings::text("Не удалось создать временную папку"))?;
    let (args, total_duration) = build_timeline_command(ffmpeg, source, preset, output, temp_dir.path(), &timeline, None, Some(cancel))?;
    if preset.output_format==OutputFormat::Gif {
        return crate::animation::render(ffmpeg,&args,output,selected_output_params(preset,&timeline.main),total_duration,cancel,progress);
    }
    if !preset.output_format.animation() && preset.copy_source_params && !timeline.main.chapters.is_empty() && timeline.edited(preset){chapters_omitted();}
    let expected=if preset.copy_video && !preset.cuts.is_empty(){
        Some(crate::smart::render(ffmpeg,ffprobe,source,&timeline.main,&timeline.kept,temp_dir.path(),cancel,preset.smart)?)
    }else{None};
    if preset.delete_source_after && !total_duration.is_normal(){bail!("Unknown output duration");}
    let expect_subs=args.iter().filter(|a|a.starts_with("-disposition:s:")).count() + args.windows(2).filter(|a|a[0].starts_with("-metadata:s:s:") && a[1].starts_with("language=")).count();
    run_encode_graph(ffmpeg, ffprobe, &timeline, preset, args, total_duration, output, cancel, &mut progress, true)?;
    if preset.delete_source_after {
        let info=probe_media_interruptible(output,ffprobe,Some(cancel))?;
        let tolerance=(2./info.fps.max(1.)).min(0.25).min(total_duration*0.05);
        if info.video_duration+tolerance<total_duration{
            bail!("{}",crate::settings::pick("Результат короче ожидаемого. Исходник сохранён.","Output is shorter than expected. Original kept."));
        }
    }
    if let Some(n)=expected{crate::smart::verify(ffmpeg,ffprobe,output,n,&timeline.main,cancel)?;}
    if expect_subs>0 {
        let check=output_interruptible(hidden_command(ffprobe).args(["-v","error","-select_streams","s","-show_entries","stream=codec_name","-of","csv=p=0"]).arg(output),Some(cancel))?;
        if !check.status.success() || String::from_utf8_lossy(&check.stdout).lines().filter(|s|s.trim()==if preset.output_format==OutputFormat::Mkv {"ass"} else {"mov_text"}).count()<expect_subs {
            bail!("{}",crate::settings::pick("В результате отсутствуют субтитры","Missing output subtitle streams"));
        }
    }
    Ok(())
}

// Keep NVENC samples on the same path as the final export.
fn cuda_main(accelerated: &mut Vec<String>, preset: &Preset, info: &MediaInfo) {
    let (w, h, fps) = selected_output_params(preset, info);
    let format = if preset.copy_source_params && matches!(info.pix_fmt.as_str(), "yuv420p10le" | "p010le") { "p010le" } else { "nv12" };
    if let Some(pos) = accelerated.iter().position(|a| a == "-hwaccel") {
        accelerated.splice(pos+2..pos+2, ["-hwaccel_output_format".into(), "cuda".into()]);
    }
    if let Some(pos) = accelerated.iter().position(|a| a == "-filter_complex") {
        let graph = &accelerated[pos+1];
        let mut parts = graph.split(';');
        let _ = parts.next(); let _ = parts.next(); let _ = parts.next();
        let rest = parts.collect::<Vec<_>>().join(";");
        let fps_arg=rate_arg(fps);
        let first = format!("[0:V:0]setpts=PTS-STARTPTS,scale_cuda={w}:{h}:format={format}:interp_algo=lanczos,setsar=1,fps={fps_arg},settb=AVTB[vout]");
        accelerated[pos+1] = if rest.is_empty() { first } else { format!("{first};{rest}") };
    }
    if let Some(pos) = accelerated.iter().position(|a| a == "-pix_fmt:v:0") { accelerated.drain(pos..pos+2); }
}

/// Build a video-only, single-window encode. A loopback decoder feeds the
/// compressed frames to SSIM without writing or reopening an intermediate MP4.
pub(crate) fn loopback_args(exe: &Path, timeline: &Timeline, source: &Path,
    p: &Preset, start: f64, dir: &Path, cancel: &AtomicBool) -> Result<(Vec<String>, usize)> {
    let length = 3.0_f64.min(timeline.main.video_duration - start);
    let sample = SizeSample { clip:"main", start, length, timeline_start:start };
    let (mut args, _) = build_timeline_command(exe,source,p,&dir.join("unused.mp4"),
        dir,timeline,Some(sample),Some(cancel))?;
    let end = args.iter().rposition(|a| a == "-c:s" || a == "-movflags")
        .context("Missing muxer options")?;
    args.truncate(end);
    let log = args.iter().position(|a| a == "-loglevel").context("Missing log level")?;
    args[log + 1] = "info".into();
    let mut reference = 0;
    if p.codec.ends_with("_nvenc") && cuda_scale_eligible(&timeline.main) {
        let i = args.iter().position(|a| a=="-i").context("Missing input")?;
        args.splice(i..i, ["-hwaccel".into(), "cuda".into()]);
        cuda_main(&mut args,p,&timeline.main);
        // Keep the reference independent of NVDEC surfaces and CUDA filters.
        let i = args.iter().position(|a| a=="-filter_complex").context("Missing video filters")?;
        args.splice(i..i, ["-ss".into(), format!("{start:.9}"), "-t".into(), format!("{length:.9}"),
            "-i".into(), source.to_string_lossy().into_owned()]);
        reference = 1;
    }
    args.extend(["-f", "null", "-", "-dec", "0:0"].map(String::from));
    Ok((args,reference))
}

fn run_encode_graph(
    ffmpeg: &Path, ffprobe: &Path, timeline: &Timeline, preset: &Preset,
    args: Vec<String>, total_duration: f64, output: &Path, cancel: &AtomicBool,
    mut progress: impl FnMut(u8, f64), allow_zero_copy: bool,
) -> Result<()> {
    if preset.copy_video || !preset.codec.ends_with("_nvenc"){return run_encode_attempt(ffmpeg,&args,total_duration,output,cancel,&mut progress);}
    let mut accelerated = args.clone();
    // Input options must precede each video input. Still images stay on CPU.
    let mut i = 0;
    while i + 1 < accelerated.len() {
        if accelerated[i] == "-i" && (i==0||accelerated[i-1]!="-vn") && !["preview_selected.png","nwb_track.ass","nwb_track.srt"].iter().any(|name| accelerated[i+1].ends_with(name)) {
            accelerated.splice(i..i, ["-hwaccel".into(), "cuda".into()]);
            i += 2;
        }
        i += 1;
    }
    let decode_only = accelerated.clone();
    // Zero-copy path for ordinary, unrotated 4:2:0 video with no compositing.
    let info = &timeline.main;
    if allow_zero_copy && preset.fx==Default::default() && preset.cuts.is_empty() && (preset.track.is_none() || preset.subtitles.soft) && !timeline.has_extras() && preset.watermarks.is_empty() && cuda_scale_eligible(info) {
        cuda_main(&mut accelerated, preset, info);
    } else {
        // Each clip has a distinct graph prefix. Keep CPU-only compositing,
        // rotation, padding and audio untouched; download after CUDA scaling.
        let inputs: Vec<(usize, usize, String)> = accelerated.iter().enumerate()
            .filter(|(_, arg)| arg.as_str() == "-i")
            .enumerate().filter_map(|(index, (pos, _))| {
                accelerated.get(pos + 1).map(|path| (index, pos, path.clone()))
            }).collect();
        if let Some(graph_pos) = accelerated.iter().position(|a| a == "-filter_complex") {
            let mut graph = accelerated[graph_pos + 1].clone();
            let mut insertions = Vec::new();
            for (index, pos, path) in inputs {
                if path.ends_with("preview_selected.png") || pos < 2 || accelerated[pos - 2] != "-hwaccel" { continue; }
                let Ok(clip) = probe_media_interruptible(Path::new(&path), ffprobe, Some(cancel)) else { continue; };
                if !cuda_scale_eligible(&clip) { continue; }
                let prefix = format!("[{index}:V:0]setpts=PTS-STARTPTS,scale=");
                let Some(start) = graph.find(&prefix) else { continue; };
                let dims_start = start + prefix.len();
                let Some(end) = graph[dims_start..].find(":flags=lanczos") else { continue; };
                let dims_end = dims_start + end;
                let dims = &graph[dims_start..dims_end];
                if !dims.chars().all(|c| c.is_ascii_digit() || c == ':') { continue; }
                let fmt = if matches!(clip.pix_fmt.as_str(), "yuv420p10le" | "p010le") { "p010le" } else { "nv12" };
                let replacement = format!("[{index}:V:0]setpts=PTS-STARTPTS,scale_cuda={dims}:format={fmt}:interp_algo=lanczos,hwdownload,format={fmt}");
                graph.replace_range(start..dims_end + ":flags=lanczos".len(), &replacement);
                insertions.push(pos);
            }
            accelerated[graph_pos + 1] = graph;
            for pos in insertions.into_iter().rev() {
                accelerated.splice(pos..pos, ["-hwaccel_output_format".into(), "cuda".into()]);
            }
        }
    }
    match run_encode_attempt(ffmpeg, &accelerated, total_duration, output, cancel, &mut progress) {
        Ok(()) => Ok(()),
        Err(first) if !cancel.load(Ordering::Relaxed) => {
            progress(0, 0.0);
            if accelerated != decode_only {
                match run_encode_attempt(ffmpeg, &decode_only, total_duration, output, cancel, &mut progress) {
                    Ok(()) => return Ok(()),
                    Err(error) if cancel.load(Ordering::Relaxed) => return Err(error),
                    Err(_) => progress(0, 0.0),
                }
            }
            run_encode_attempt(ffmpeg, &args, total_duration, output, cancel, &mut progress)
                .map_err(|second| anyhow!("{}",crate::local_format!("GPU: {first}\nСовместимый режим: {second}","GPU: {first}\n{nwb_part4} {second}",[nwb_part4="Compatibility mode:"])))
        }
        Err(error) => Err(error),
    }
}

#[derive(Clone, Debug)]
pub struct SizeEstimate {
    pub bytes: u64,
    pub original_bytes: u64,
    pub width: u32,
    pub height: u32,
    pub sample_seconds: f64,
    pub total_seconds: f64,
}

pub fn size_text(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 { crate::local_format!("{:.2} ГБ","{:.2} GB", bytes as f64 / 1024f64.powi(3)) }
    else if bytes >= 1024 * 1024 { crate::local_format!("{:.1} МБ","{:.1} MB", bytes as f64 / 1024f64.powi(2)) }
    else { crate::local_format!("{:.1} КБ","{:.1} KB", bytes as f64 / 1024.0) }
}

// A quick estimate is only for the Conversion display. Spread the first
// samples over the full timeline, then fill gaps without repeating work.
fn preview_windows(clip: &'static str, duration: f64, offset: f64) -> (Vec<SizeSample>, Vec<SizeSample>) {
    let count = if duration > 1800. { 9 } else { 5 };
    if duration <= 20. {
        return (vec![SizeSample { clip, start:0., length:duration, timeline_start:offset }], vec![]);
    }
    let stride = duration / count as f64;
    let mut first = Vec::new();
    let mut extra = Vec::new();
    for i in 0..count {
        let start = (i as f64 + 0.5) * stride - 2.;
        let window = SizeSample { clip, start, length:4., timeline_start:offset+start };
        if i % 2 == 0 { first.push(window); } else { extra.push(window); }
    }
    (first, extra)
}

pub fn preview_size(
    ffmpeg: &Path, ffprobe: &Path, source: &Path, preset: &Preset, cancel: &AtomicBool,
) -> Result<SizeEstimate> {
    estimate(ffmpeg,ffprobe,source,preset,cancel,true)
}

/// Estimate using real NVENC output instead of a fixed bits-per-pixel formula.
/// Every segment is sampled separately, weighted by duration. Preview and its
/// MP4 attached picture are encoded once and counted once, not extrapolated.
pub fn estimate_output_size(
    ffmpeg: &Path, ffprobe: &Path, source: &Path, preset: &Preset, cancel: &AtomicBool,
) -> Result<SizeEstimate> {
    estimate(ffmpeg,ffprobe,source,preset,cancel,false)
}

fn estimate(
    ffmpeg: &Path, ffprobe: &Path, source: &Path, preset: &Preset, cancel: &AtomicBool, quick: bool,
) -> Result<SizeEstimate> {
    if cancel.load(Ordering::Relaxed) { bail!(crate::settings::text("Оценка остановлена")); }
    let original_bytes = fs::metadata(source)?.len();
    let timeline = Timeline::new(source, preset, ffprobe, Some(cancel))?;
    let (width, height, _) = selected_output_params(preset, &timeline.main);
    let temp = TempDir::new().context(crate::settings::text("Не удалось создать папку оценки"))?;
    let mut segments = Vec::new();
    if timeline.preview_duration > 0.0 { segments.push(("preview", timeline.preview_duration)); }
    if let Some((_, info)) = &timeline.intro { segments.push(("intro", info.duration)); }
    segments.push(("main", timeline.main_length));
    for (_,info) in &timeline.joins {segments.push(("join",info.duration));}
    if let Some((_, info)) = &timeline.outro { segments.push(("outro", info.duration)); }
    let mut estimated = 0.0;
    let mut sampled = 0.0;
    let mut offset = 0.0;
    let mut measured = Vec::new();
    let mut join_n=0;
    for (name, duration) in segments {
        let mut partial;
        let timeline=if name=="join"{join_n+=1;partial=timeline.clone();partial.joins.truncate(join_n);&partial}else{&timeline};
        let (windows, extra) = if quick {
            preview_windows(name, duration, offset)
        } else {
            (sample_windows(name, duration, offset, false), Vec::new())
        };
        let full = windows.len() == 1 && windows[0].length == duration;
        let (bytes, seconds, variable) = measure_segment(ffmpeg, ffprobe, source, preset, cancel, timeline, temp.path(), windows, duration)?;
        measured.push((name, duration, offset, bytes, seconds, full, extra, variable, join_n));
        estimated += bytes;
        sampled += seconds;
        offset += duration;
    }
    // When the result is close to break-even, spend more time sampling
    // rather than deciding whether to skip from a small initial sample.
    let close = original_bytes > 0 && (0.85..=1.15).contains(&(estimated / original_bytes as f64));
    for (name,duration,offset,bytes,seconds,full,extra,variable,join_n) in measured {
        if full || !(close || (quick && variable)) { continue; }
        let mut partial;
        let segment = if name=="join" {
            partial=timeline.clone();
            partial.joins.truncate(join_n);
            &partial
        } else { &timeline };
        let windows = if quick { extra } else { sample_windows(name,duration,offset,true) };
        let (more, elapsed, _) = measure_segment(ffmpeg,ffprobe,source,preset,cancel,segment,temp.path(),windows,duration)?;
        if quick {
            // Both projections are scaled to the same segment duration.
            estimated += (more - bytes) * elapsed / (seconds + elapsed);
            sampled += elapsed;
        } else {
            estimated += more - bytes;
            sampled += elapsed - seconds;
        }
    }
    if !estimated.is_finite() || estimated <= 0.0 || estimated > u64::MAX as f64 { bail!(crate::settings::text("Некорректная оценка размера")); }
    if cancel.load(Ordering::Relaxed) { bail!(crate::settings::text("Оценка остановлена")); }
    Ok(SizeEstimate { bytes: estimated.ceil() as u64, original_bytes, width, height, sample_seconds: sampled, total_seconds: timeline.full_duration })
}

fn measure_segment(
    ffmpeg: &Path, ffprobe: &Path, source: &Path, preset: &Preset, cancel: &AtomicBool,
    timeline: &Timeline, temp: &Path, windows: Vec<SizeSample>, duration: f64,
) -> Result<(f64, f64, bool)> {
    let mut lowest = f64::INFINITY;
    let mut highest = 0.0_f64;
    let full = windows.len() == 1 && windows[0].start == 0.0 && windows[0].length == duration;
    let mut bytes = 0u64;
    let mut seconds = 0.0;
    for window in windows {
        if cancel.load(Ordering::Relaxed) { bail!(crate::settings::text("Оценка остановлена")); }
        let sample_path = temp.join(format!("sample.{}",preset.output_format.ext()));
        let (args, span) = build_timeline_command(ffmpeg, source, preset, &sample_path, temp, timeline, Some(window), Some(cancel))?;
        run_encode_graph(ffmpeg, ffprobe, timeline, preset, args, span, &sample_path, cancel, |_, _| {}, window.clip == "main")
            .with_context(|| crate::local_format!("Не удалось выполнить пробное кодирование ({})","{nwb_part0}{})",[nwb_part0="Sample encode failed ("], window.clip))?;
        let actual = probe_media_interruptible(&sample_path, ffprobe, Some(cancel))?;
        if actual.duration <= 0.0 { bail!(crate::settings::text("Проба не содержит видео")); }
        let n = fs::metadata(&sample_path)?.len();
        let rate = n as f64 / actual.duration;
        lowest = lowest.min(rate);
        highest = highest.max(rate);
        bytes = bytes.saturating_add(n);
        seconds += actual.duration;
        fs::remove_file(sample_path)?;
    }
    Ok((if full { bytes as f64 } else { bytes as f64 / seconds * duration }, seconds, highest > lowest * 2.))
}

fn run_encode_attempt(ffmpeg: &Path, args: &[String], total_duration: f64, output: &Path,
    cancel: &AtomicBool, mut progress: impl FnMut(u8, f64)) -> Result<()> {
    if cancel.load(Ordering::Relaxed) { bail!(crate::settings::text("Обработка остановлена пользователем")); }
    let mut child = hidden_command(ffmpeg)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null())
        .spawn()
        .with_context(|| crate::local_format!("Не удалось запустить FFmpeg: {}","{nwb_part0} {}",[nwb_part0="Failed to launch FFmpeg:"], ffmpeg.display()))?;
    crate::performance::child(&child);
    let stdout = child.stdout.take().ok_or_else(|| anyhow!(crate::settings::text("Не удалось прочитать прогресс FFmpeg")))?;
    let stderr = child.stderr.take().ok_or_else(|| anyhow!(crate::settings::text("Не удалось прочитать ошибки FFmpeg")))?;
    let stderr_lines = Arc::new(Mutex::new(VecDeque::<String>::new()));
    let stderr_sink = Arc::clone(&stderr_lines);
    let stderr_thread = thread::spawn(move || {
        for line in BufReader::new(stderr).lines().flatten() {
            if let Ok(mut lines) = stderr_sink.lock() {
                lines.push_back(line);
                while lines.len() > 100 { lines.pop_front(); }
            }
        }
    });
    let (progress_tx, progress_rx) = std::sync::mpsc::channel();
    let stdout_thread = thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(|line| line.ok()) {
            if progress_tx.send(line).is_err() { break; }
        }
    });
    let mut last_progress = 0u8;
    let mut current_fps = 0.0;
    let mut cancelled = false;
    loop {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            let _ = child.kill();
            break;
        }
        let line = match progress_rx.recv_timeout(std::time::Duration::from_millis(100)) {
            Ok(line) => line,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        };
        if let Some(value) = line.strip_prefix("fps=") {
            current_fps = value.parse::<f64>().unwrap_or(current_fps);
        } else if let Some(value) = line.strip_prefix("out_time_us=").or_else(|| line.strip_prefix("out_time_ms=")) {
            if let Ok(time_us) = value.parse::<f64>() {
                let percent = ((time_us / 1_000_000.0 / total_duration.max(0.001)) * 100.0).clamp(0.0, 99.0) as i32;
                last_progress = percent as u8;
            }
        } else if let Some(value) = line.strip_prefix("out_time=") {
            let parts: Vec<_> = value.split(':').collect();
            if parts.len() == 3 {
                let h = parts[0].parse::<f64>().unwrap_or(0.0);
                let m = parts[1].parse::<f64>().unwrap_or(0.0);
                let s = parts[2].parse::<f64>().unwrap_or(0.0);
                let percent = (((h * 3600.0 + m * 60.0 + s) / total_duration.max(0.001)) * 100.0).clamp(0.0, 99.0) as i32;
                last_progress = percent as u8;
            }
        } else if line == "progress=continue" {
            // One update per FFmpeg report, even when 1% takes several minutes.
            progress(last_progress,current_fps);
        }
    }
    let status = child.wait().context(crate::settings::text("Не удалось дождаться завершения FFmpeg"))?;
    let _ = stdout_thread.join();
    let _ = stderr_thread.join();
    if cancelled || cancel.load(Ordering::Relaxed) {
        let _ = fs::remove_file(output);
        bail!(crate::settings::text("Обработка остановлена пользователем"));
    }
    if !status.success() || (args.iter().any(|a|a=="-xerror") && stderr_lines.lock().map_or(true,|q|q.iter().any(|s|!s.trim().is_empty()))) {
        let tail = stderr_lines.lock().map(|q| q.iter().rev().take(25).cloned().collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n")).unwrap_or_default();
        let _ = fs::remove_file(output);
        bail!("{}", if tail.is_empty() { crate::local_format!("FFmpeg завершился с кодом {}","{nwb_part0} {}",[nwb_part0="FFmpeg exited with code"], status.code().unwrap_or(-1)) } else { tail });
    }
    if !output.is_file() || fs::metadata(output).map(|m| m.len()).unwrap_or(0) == 0 {
        bail!("{}",crate::settings::pick("FFmpeg не создал итоговый файл.","FFmpeg produced no output file."));
    }
    progress(100, current_fps);
    Ok(())
}

pub fn preview_timestamps(info:&MediaInfo,cuts:&[crate::edit::Span]) -> [f64; 30] {
    if cuts.is_empty(){
        let duration=info.duration;
        return std::array::from_fn(|i| (duration * (i as f64 + 0.5) / 30.0).clamp(0.0, (duration - 0.04).max(0.0)))
    }
    let parts=crate::edit::retained(cuts,info.video_duration,1000000.);
    let length:f64=parts.iter().map(|(a,b)|b-a).sum();
    std::array::from_fn(|i|{
        let mut t=length*(i as f64+0.5)/30.;
        for &(a,b) in &parts {
            if t<b-a {return (a+t).min((b-1./info.fps.max(1.)).max(a))}
            t-=b-a;
        }
        parts.last().map_or(0.,|p|p.0)
    })
}

pub fn extract_preview_grid(
    ffmpeg: PathBuf,
    source: PathBuf,
    info: MediaInfo,
    output_dir: PathBuf,
    timestamps:[f64;30],
    cancel: Arc<AtomicBool>,
    send: impl Fn(usize, Option<PathBuf>, usize) + Send + Sync + 'static,
) {

    let no_autorotate = info.legacy_rotation;
    let thumbnail_filter = format!("{}scale=w='max(2,trunc(min(160,90*dar)/2)*2)':h='max(2,trunc(min(90,160/dar)/2)*2)':flags=lanczos,setsar=1,pad=160:90:(ow-iw)/2:(oh-ih)/2:black", info.legacy_rotation_filter());
    let cuda_thumbnail_filter = if cuda_scale_eligible(&info) {
        let (w, h) = fit_dimensions(&info, 160, 90);
        Some(format!("scale_cuda={w}:{h}:format=nv12:interp_algo=lanczos,hwdownload,format=nv12,setsar=1,pad=160:90:(ow-iw)/2:(oh-ih)/2:black"))
    } else { None };
    let next = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let send = Arc::new(send);
    let workers = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 4);
    thread::scope(|scope| {
        for _ in 0..workers {
            let ffmpeg = ffmpeg.clone();
            let source = source.clone();
            let output_dir = output_dir.clone();
            let cancel = Arc::clone(&cancel);
            let next = Arc::clone(&next);
            let send = Arc::clone(&send);
            let timestamps = &timestamps;
            let thumbnail_filter = &thumbnail_filter;
            let cuda_thumbnail_filter = &cuda_thumbnail_filter;
            scope.spawn(move || loop {
                if cancel.load(Ordering::Relaxed) { break; }
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= 30 { break; }
                let path = output_dir.join(format!("frame_{i:02}.jpg"));
                if fs::metadata(&path).map(|m| m.len() > 0).unwrap_or(false) {
                    send(i, Some(path), 1);
                    continue;
                }
                let timestamp = timestamps[i];
                let mut valid = false;
                for gpu in [true, false] {
                if cancel.load(Ordering::Relaxed) { break; }
                let mut command = hidden_command(&ffmpeg);
                if gpu {
                    command.args(["-hwaccel", "cuda"]);
                    if cuda_thumbnail_filter.is_some() { command.args(["-hwaccel_output_format", "cuda"]); }
                }
                command.args(["-y", "-hide_banner", "-loglevel", "error", "-ss"])
                    .arg(format!("{timestamp:.4}"));
                if no_autorotate { command.arg("-noautorotate"); }
                let result = command.arg("-i")
                    .arg(&source)
                    .args(["-an", "-sn", "-map", "0:V:0", "-frames:v", "1", "-vf"])
                    .arg(if gpu { cuda_thumbnail_filter.as_deref().unwrap_or(thumbnail_filter) } else { thumbnail_filter })
                    .args(["-q:v", "5"])
                    .arg(&path)
                    .stdout(Stdio::null()).stderr(Stdio::null()).spawn();
                valid = match result {
                    Ok(mut child) => {
                        crate::performance::child(&child);
                        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(45);
                        loop {
                            if cancel.load(Ordering::Relaxed) || std::time::Instant::now() >= deadline {
                                let _ = child.kill();
                                let _ = child.wait();
                                break false;
                            }
                            match child.try_wait() {
                                Ok(Some(status)) => break status.success() && path.is_file(),
                                Ok(None) => thread::sleep(std::time::Duration::from_millis(25)),
                                Err(_) => {
                                    let _ = child.kill();
                                    let _ = child.wait();
                                    break false;
                                }
                            }
                        }
                    }
                    Err(_) => false,
                };
                if valid { break; }
                let _ = fs::remove_file(&path);
                }
                send(i, if valid { Some(path) } else { None }, 1);
            });
        }
    });
}

pub fn copy_file_dates(source: &Path, destination: &Path) -> Result<()> {
    let source_meta = fs::metadata(source)?;
    let file = fs::OpenOptions::new().write(true).open(destination)?;
    let mut times = std::fs::FileTimes::new();
    if let Ok(value) = source_meta.accessed() { times = times.set_accessed(value); }
    if let Ok(value) = source_meta.modified() { times = times.set_modified(value); }
    file.set_times(times)?;
    #[cfg(windows)]
    copy_windows_creation_and_modified(source, destination)?;
    Ok(())
}

#[cfg(windows)]
fn copy_windows_creation_and_modified(source: &Path, destination: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::ffi::c_void;
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct FileTime { low: u32, high: u32 }
    type Handle = *mut c_void;
    const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
    const GENERIC_READ: u32 = 0x80000000;
    const GENERIC_WRITE: u32 = 0x40000000;
    const FILE_SHARE_READ: u32 = 0x1;
    const FILE_SHARE_WRITE: u32 = 0x2;
    const FILE_SHARE_DELETE: u32 = 0x4;
    const OPEN_EXISTING: u32 = 3;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileW(name: *const u16, access: u32, share: u32, sec: *mut c_void, disposition: u32, flags: u32, template: Handle) -> Handle;
        fn GetFileTime(file: Handle, creation: *mut FileTime, access: *mut FileTime, modified: *mut FileTime) -> i32;
        fn SetFileTime(file: Handle, creation: *const FileTime, access: *const FileTime, modified: *const FileTime) -> i32;
        fn CloseHandle(file: Handle) -> i32;
    }
    let src_w: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
    let dst_w: Vec<u16> = destination.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        let src = CreateFileW(src_w.as_ptr(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, std::ptr::null_mut(), OPEN_EXISTING, 0x80, std::ptr::null_mut());
        let dst = CreateFileW(dst_w.as_ptr(), GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, std::ptr::null_mut(), OPEN_EXISTING, 0x80, std::ptr::null_mut());
        if src == INVALID_HANDLE_VALUE || dst == INVALID_HANDLE_VALUE {
            if src != INVALID_HANDLE_VALUE { CloseHandle(src); }
            if dst != INVALID_HANDLE_VALUE { CloseHandle(dst); }
            return Err(std::io::Error::last_os_error().into());
        }
        let mut created = FileTime { low: 0, high: 0 };
        let mut accessed = FileTime { low: 0, high: 0 };
        let mut modified = FileTime { low: 0, high: 0 };
        let ok_get = GetFileTime(src, &mut created, &mut accessed, &mut modified) != 0;
        let ok_set = ok_get && SetFileTime(dst, &created, std::ptr::null(), &modified) != 0;
        CloseHandle(src); CloseHandle(dst);
        if !ok_get || !ok_set { return Err(std::io::Error::last_os_error().into()); }
    }
    Ok(())
}

#[cfg(test)]
mod geometry_tests {
    use super::*;

    fn info(width: u32, height: u32, sar: &str, rotation: f64) -> MediaInfo {
        MediaInfo {
            width, height, rotation, fps: 30.0,
            sample_aspect_ratio: sar.into(),
            ..Default::default()
        }
    }

    fn dimensions(mode: &str, media: &MediaInfo) -> (u32, u32) {
        let preset = Preset { resolution_mode: mode.into(), ..Preset::default() };
        let (w, h, _) = selected_output_params(&preset, media);
        (w, h)
    }

    #[test]
    fn short_side_preserves_orientation_and_aspect() {
        let landscape = info(3840, 2160, "1:1", 0.0);
        let portrait = info(2160, 3840, "1:1", 0.0);
        for (mode, short, long) in [
            ("720p", 720, 1280),
            ("1080p", 1080, 1920),
            ("1440p", 1440, 2560),
            ("2160p", 2160, 3840),
            ("1280x720", 720, 1280),
        ] {
            assert_eq!(dimensions(mode, &landscape), (long, short));
            assert_eq!(dimensions(mode, &portrait), (short, long));
        }
        assert_eq!(dimensions("720p", &info(1000, 1000, "1:1", 0.0)), (720, 720));
        assert_eq!(dimensions("720p", &info(1920, 1440, "1:1", 0.0)), (960, 720));
        assert_eq!(dimensions("720p", &info(2520, 1080, "1:1", 0.0)), (1680, 720));
    }

    #[test]
    fn rotation_and_anamorphic_pixels_use_displayed_geometry() {
        for rotation in [90.0, -90.0, 270.0, 450.0] {
            let phone = info(1920, 1080, "1:1", rotation);
            assert_eq!(dimensions("720p", &phone), (720, 1280));
            assert_eq!(dimensions("source", &phone), (1080, 1920));
        }
        assert_eq!(dimensions("720p", &info(1920, 1080, "1:1", 180.0)), (1280, 720));
        let anamorphic = info(720, 576, "64:45", 0.0);
        assert_eq!(dimensions("source", &anamorphic), (1024, 576));
        assert_eq!(dimensions("720p", &anamorphic), (1024, 576));
        assert_eq!(dimensions("720p", &info(720, 576, "64:45", -90.0)), (576, 1024));
        assert_eq!(dimensions("720p", &info(1920, 1080, "0:1", 0.0)), (1280, 720));
    }

    #[test]
    fn custom_uses_shorter_legacy_value_and_rounds_for_nvenc() {
        let custom = Preset {
            resolution_mode: "custom".into(), width: 1920, height: 600,
            ..Preset::default()
        };
        let (w, h, _) = selected_output_params(&custom, &info(1080, 1920, "1:1", 0.0));
        assert_eq!((w, h), (600, 1066));
        let (w, h) = dimensions("source", &info(1001, 1501, "1:1", 0.0));
        assert_eq!((w, h), (1002, 1502));
        assert_eq!(fit_dimensions(&info(1920, 1080, "1:1", 0.0), 720, 1280), (720, 406));
    }

    #[test]
    fn matrix_wins_and_legacy_tag_is_handled() {
        let matrix = serde_json::json!({"side_data_list": [{"rotation": -90}], "tags": {"rotate": "180"}});
        assert_eq!(stream_rotation(&matrix), (-90.0, false));
        let legacy = serde_json::json!({"tags": {"ROTATE": "90"}});
        assert_eq!(stream_rotation(&legacy), (90.0, true));
        let legacy = MediaInfo { rotation: 90.0, legacy_rotation: true, ..Default::default() };
        assert_eq!(legacy.legacy_rotation_filter(), "transpose=cclock,");
    }

    #[test]
    fn preview_windows_never_repeat_work() {
        for (duration, count, extra) in [(0.25,1,0),(20.,1,0),(21.,3,2),(481.,3,2),(3000.,5,4)] {
            let (mut first, rest) = preview_windows("main",duration,2.);
            assert_eq!((first.len(),rest.len()),(count,extra));
            first.extend(rest);
            first.sort_by(|a,b| a.start.total_cmp(&b.start));
            let mut end = 0.;
            for w in first {
                assert!(w.start >= end && w.timeline_start==w.start+2.);
                end = w.start + w.length;
                assert!(end<=duration);
            }
        }
    }

    #[test]
    fn estimate_windows_cover_short_clips_and_stratify_long_clips() {
        let short = sample_windows("intro", 3.0, 10.0, false);
        assert_eq!(short.len(), 1);
        assert_eq!(short[0].length, 3.0);
        assert_eq!(short[0].timeline_start, 10.0);
        let long = sample_windows("main", 481.0, 2.0, false);
        let detailed = sample_windows("main", 481.0, 2.0, true);
        assert_eq!(long.len(), 5);
        assert_eq!(detailed.len(), 10);
        for w in long.into_iter().chain(detailed) {
            assert!(w.start >= 0.0 && w.start + w.length <= 481.0);
            assert_eq!(w.timeline_start, 2.0 + w.start);
        }
    }

    // Runs the actual 4.0 command builder with the native MPEG-4 test encoder
    // already included in the minimal bundle. No NVIDIA hardware is required.
    #[test]
    #[ignore = "requires FFmpeg and ffprobe from the supplied bundle"]
    fn ffmpeg_v4_timeline_samples_smoke() {
        fn run(command: &mut Command) {
            let out = command.tuned_output().expect("could not launch FFmpeg");
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        }
        fn cpu_args(args: Vec<String>) -> Vec<String> {
            let mut out = vec![];
            let mut it = args.into_iter();
            while let Some(arg) = it.next() {
                match arg.as_str() {
                    "-c:v:0" => { it.next(); out.extend(["-c:v:0".into(), "mpeg4".into()]); }
                    "-preset:v:0" | "-rc:v:0" | "-cq:v:0" | "-b:v:0" => { it.next(); }
                    _ => out.push(arg),
                }
            }
            out
        }
        let ffmpeg = find_ffmpeg().expect("ffmpeg required");
        let ffprobe = find_ffprobe(Some(&ffmpeg)).expect("ffprobe required");
        let temp = tempfile::tempdir().unwrap();
        if let Some(root)=std::env::var_os("NWB_LEGACY_INPUTS") {
            let (inputs,errors)=crate::batch::scan(vec![root.into()],crate::app::VIDEO_EXTENSIONS);
            assert_eq!((inputs.len(),errors),(14,0));
            for (i,(path,_)) in inputs.iter().enumerate() {
                eprintln!("Testing {}",path.display());
                let preset=Preset::default();
                let timeline=Timeline::new(path,&preset,&ffprobe,None).unwrap();
                assert!((timeline.main.fps-25.).abs()<0.1,"{}",path.display());
                assert!((timeline.main.video_duration-1.).abs()<0.2,"{}",path.display());
                let dest=temp.path().join(format!("legacy{i}.mp4"));
                let (args,_)=build_timeline_command(&ffmpeg,path,&preset,&dest,temp.path(),&timeline,None,None).unwrap();
                run(hidden_command(&ffmpeg).args(cpu_args(args)));
                let result=probe_media(&dest,&ffprobe).unwrap();
                assert!((result.video_duration-1.).abs()<0.2,"{}",path.display());
                assert_eq!(result.audio_streams.len(),timeline.main.audio_streams.len());
            }
        }
        let main = temp.path().join("main.mp4");
        let outro = temp.path().join("outro.mp4");
        run(hidden_command(&ffmpeg).args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=180x320:rate=10",
            "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000", "-f", "lavfi", "-i", "sine=frequency=660:sample_rate=48000",
            "-t", "4", "-map", "0:v:0", "-map", "1:a:0", "-map", "2:a:0", "-c:v", "mpeg4", "-c:a", "aac"]).arg(&main));
        run(hidden_command(&ffmpeg).args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=10",
            "-t", "2", "-c:v", "mpeg4"]).arg(&outro));
        let chapters=temp.path().join("chapters.txt");
        fs::write(&chapters,";FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=1500\ntitle=First\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=1500\nEND=4000\ntitle=Second\n").unwrap();
        let chaptered=temp.path().join("chapters.mp4");
        run(hidden_command(&ffmpeg).arg("-i").arg(&main).arg("-i").arg(&chapters).args(["-map_chapters","1","-c","copy"]).arg(&chaptered));
        let original=probe_media(&chaptered,&ffprobe).unwrap().chapters;
        assert_eq!(original,[(0.,"First".into()),(1.5,"Second".into())]);
        for case in 0..5{
            let mut p=Preset{copy_video:case<2,copy_source_params:case!=1,..Default::default()};
            if case==2{p.cuts.push((1.,2.));}
            if case==3{p.intro_enabled=true;p.intro_path=outro.display().to_string();}
            let tl=Timeline::new(&chaptered,&p,&ffprobe,None).unwrap();
            let dest=temp.path().join(format!("case{case}.mp4"));
            let (args,_)=build_timeline_command(&ffmpeg,&chaptered,&p,&dest,temp.path(),&tl,None,None).unwrap();
            run(hidden_command(&ffmpeg).args(cpu_args(args)));
            let info=probe_media(&dest,&ffprobe).unwrap();
            if case==0 || case==4 {assert_eq!(info.chapters,original);}else{assert!(info.chapters.is_empty());}
            if case==2{assert!((info.duration-3.).abs()<0.1);}
        }
        let mut preset = Preset { outro_enabled: true, outro_min_duration_enabled: true,
            outro_min_duration_minutes: 8.0, outro_path: "does-not-exist.mp4".into(), ..Preset::default() };
        // A disabled-by-threshold outro must not be opened or affect audio/geometry.
        let timeline = Timeline::new(&main, &preset, &ffprobe, None).unwrap();
        assert!(timeline.outro.is_none());
        assert!(!timeline.has_extras());
        let copy = temp.path().join("copy.mp4");
        let (args, _) = build_timeline_command(&ffmpeg, &main, &preset, &copy, temp.path(), &timeline,
            Some(SizeSample { clip: "main", start: 1.0, length: 2.0, timeline_start: 1.0 }), None).unwrap();
        assert!(args.windows(2).any(|p| p[0] == "-c:a" && p[1] == "copy"));
        run(hidden_command(&ffmpeg).args(cpu_args(args)));
        let copied = probe_media(&copy, &ffprobe).unwrap();
        assert_eq!(copied.audio_streams.len(), 2);

        {
          let mut q=preset.clone();q.fx.crop=[10,10,20,20];q.fx.rot=1;q.fx.flip=[true,false];q.fx.speed=2.;q.fx.join.push(outro.clone());
          let timeline=Timeline::new(&main,&q,&ffprobe,None).unwrap();
          let output=temp.path().join("joined.mp4");
          let(args,span)=build_timeline_command(&ffmpeg,&main,&q,&output,temp.path(),&timeline,None,None).unwrap();
          run(hidden_command(&ffmpeg).args(cpu_args(args)));
          let r=probe_media(&output,&ffprobe).unwrap();
          assert_eq!((r.width,r.height,r.audio_streams.len()),(280,160,2));
          assert!((r.duration-4.).abs()<0.15 && span==4.,"{}",r.duration);
        }
        {
          let mut rows=crate::audio::probe(&main,false).unwrap();
          let ext=temp.path().join("extract.mka");
          crate::audio::extract(&main,&rows[1],&ext).unwrap();
          let mut voice=crate::audio::probe(&ext,true).unwrap().remove(0);
          assert_eq!(voice.info.codec_name,"aac");
          {
              let mut copy=Preset {copy_video:true, ..Default::default()};
              copy.audio_plan=Some(vec![rows[0].clone(),voice.clone()]);
              let srt=temp.path().join("extra.srt");
              std::fs::write(&srt,"1\n00:00:00,100 --> 00:00:00,900\nTest\n").unwrap();
              copy.track=Some(crate::subtitles::Track::load(&srt).unwrap());
              let mut second=copy.track.as_deref().unwrap().clone();
              second.name="other.srt".into();
              second.text=second.text.replace("Test","Second");
              copy.extra_tracks.push(second);
              let tl=Timeline::new(&main,&copy,&ffprobe,None).unwrap();
              let dest=temp.path().join("copy-video.mp4");
              assert!(build_timeline_command(&ffmpeg,&main,&copy,&dest,temp.path(),&tl,None,None).is_err());
              copy.subtitles.soft=true;
              let (args,_)=build_timeline_command(&ffmpeg,&main,&copy,&dest,temp.path(),&tl,None,None).unwrap();
              assert!(args.windows(2).any(|a|a[0]=="-c:v" && a[1]=="copy"));
              assert!(!args.iter().any(|a|a.contains("[vout]") || a=="-r:v:0"));
              run(hidden_command(&ffmpeg).args(args));
              assert_eq!(crate::audio::probe(&dest,false).unwrap().len(),2);
              let tracks=hidden_command(&ffprobe).args(["-v","error","-select_streams","s","-show_entries","stream=codec_name","-of","csv=p=0"]).arg(&dest).output().unwrap();
              assert_eq!(String::from_utf8_lossy(&tracks.stdout).matches("mov_text").count(),2);
              for (i,text) in ["Test","Second"].iter().enumerate(){
                  let stream=hidden_command(&ffmpeg).arg("-i").arg(&dest).args(["-map",&format!("0:s:{i}"),"-f","srt","-"]).output().unwrap();
                  assert!(String::from_utf8_lossy(&stream.stdout).contains(text));
              }
              copy.copy_video=false;copy.subtitles.soft=false;
              let hard=temp.path().join("two-hard.mp4");
              let (args,_)=build_timeline_command(&ffmpeg,&main,&copy,&hard,temp.path(),&tl,None,None).unwrap();
              assert_eq!(args.join(" ").matches("=filename=").count(),2);
              run(hidden_command(&ffmpeg).args(cpu_args(args)));
          }
          voice.alias="Микрофон".into();voice.noise_db=Some(12);voice.ceiling_db=Some(-6);voice.default=true;voice.delay=300;voice.normalize=true;voice.gain=-2.;
          rows[0].default=false;rows[0].delay=-200;
          let mut q=preset.clone();q.audio_plan=Some(vec![rows[0].clone(),voice]);q.cuts=vec![(1.,1.5)];q.fx.speed=1.25;
          let timeline=Timeline::new(&main,&q,&ffprobe,None).unwrap();
          let output=temp.path().join("audited.mp4");
          let(args,_)=build_timeline_command(&ffmpeg,&main,&q,&output,temp.path(),&timeline,None,None).unwrap();
          run(hidden_command(&ffmpeg).args(cpu_args(args)));
          let r=crate::audio::probe(&output,false).unwrap();assert_eq!(r.len(),2);assert!(!r[0].default&&r[1].default);assert_eq!(r[1].info.title,"Микрофон");
          let info=probe_media(&output,&ffprobe).unwrap();assert!((info.duration-2.8).abs()<0.15);
          // Measure both source tones in the single exported track.
          let mut q=preset.clone();
          rows[0].delay=0;rows[0].mix=true;rows[0].gain=-12.;rows[1].gain=0.;
          q.audio_plan=Some(rows.clone());
          let timeline=Timeline::new(&main,&q,&ffprobe,None).unwrap();
          let(args,_)=build_timeline_command(&ffmpeg,&main,&q,&output,temp.path(),&timeline,None,None).unwrap();
          run(hidden_command(&ffmpeg).args(cpu_args(args)));
          let mixed=probe_media(&output,&ffprobe).unwrap();
          assert_eq!(mixed.audio_streams.len(),1);
          assert_eq!(mixed.audio_streams[0].channels,2);
          let pcm=hidden_command(&ffmpeg).args(["-v","error","-i"]).arg(&output)
            .args(["-ss","1","-t","1","-map","0:a:0","-ar","48000","-ac","1","-f","s16le","-"]).output().unwrap();
          assert!(pcm.status.success());
          let amplitude=|hz:f64|{
            let (mut x,mut y)=(0.,0.);
            for(i,sample) in pcm.stdout.chunks_exact(2).enumerate(){
                let a=i16::from_le_bytes([sample[0],sample[1]]) as f64;
                let angle=std::f64::consts::TAU*hz*i as f64/48000.;
                x+=angle.cos()*a;y+=angle.sin()*a;
            }
            x.hypot(y)
          };
          let db=20.*(amplitude(440.)/amplitude(660.)).log10();
          eprintln!("Mix 440/660: {db:.2} dB");
          assert!((db+12.).abs()<0.6);
          for muted in [true,false]{
            let mut q=preset.clone();q.audio_plan=Some(if muted{vec![]}else{vec![rows[1].clone()]});
            let timeline=Timeline::new(&main,&q,&ffprobe,None).unwrap();
            let(args,_)=build_timeline_command(&ffmpeg,&main,&q,&output,temp.path(),&timeline,None,None).unwrap();
            if !muted{assert!(args.contains(&"0:a:1".to_string()));}
            run(hidden_command(&ffmpeg).args(cpu_args(args)));
            assert_eq!(crate::audio::probe(&output,false).unwrap().len(),usize::from(!muted));
          }
        }
        preset.outro_path = outro.to_string_lossy().to_string();
        preset.outro_min_duration_minutes = 0.01;
        preset.preview_enabled = true;
        let timeline = Timeline::new(&main, &preset, &ffprobe, None).unwrap();
        assert!(timeline.outro.is_some());
        assert!(timeline.has_extras());
        let d = timeline.preview_duration;
        for (window, filename) in [
            (SizeSample { clip: "main", start: 1.0, length: 2.0, timeline_start: d + 1.0 }, "sample-main.mp4"),
            (SizeSample { clip: "outro", start: 0.0, length: 2.0, timeline_start: d + 4.0 }, "sample-outro.mp4"),
            (SizeSample { clip: "preview", start: 0.0, length: d, timeline_start: 0.0 }, "sample-preview.mp4"),
        ] {
            let output = temp.path().join(filename);
            let (args, _) = build_timeline_command(&ffmpeg, &main, &preset, &output, temp.path(), &timeline, Some(window), None).unwrap();
            run(hidden_command(&ffmpeg).args(cpu_args(args)));
            let measured = probe_media(&output, &ffprobe).unwrap();
            assert_eq!((measured.width, measured.height), (180, 320));
            assert_eq!(measured.audio_streams.len(), 2);
            assert!((measured.duration - window.length).abs() < 0.3);
            assert!(fs::metadata(output).unwrap().len() > 0);
        }
        let output = temp.path().join("full.mp4");
        let (args, dur) = build_timeline_command(&ffmpeg, &main, &preset, &output, temp.path(), &timeline, None, None).unwrap();
        run(hidden_command(&ffmpeg).args(cpu_args(args)));
        let measured = probe_media(&output, &ffprobe).unwrap();
        assert!((measured.duration - dur).abs() < 0.3);
        assert_eq!((measured.width, measured.height), (180, 320));
        preset.intro_enabled=true;
        preset.intro_path=preset.outro_path.clone();
        let timeline=Timeline::new(&main,&preset,&ffprobe,None).unwrap();
        for (ext,body) in [
            ("srt","1\n00:00:00,500 --> 00:00:09,000\nПривет, мир!\n\n2\n00:00:10,000 --> 00:00:11,000\nOut\n"),
            ("ass",r#"[Script Info]
ScriptType: v4.00+
PlayResX: 180
PlayResY: 320
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,1,1,2,10,10,10,1
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 1,0:00:00.50,0:00:09.00,Default,,0,0,0,,{\pos(90,160)\b1}Привет, мир!
"#)]{
            let sub=temp.path().join(format!("Тест, проверка.{ext}"));
            fs::write(&sub,body).unwrap();
            preset.track=Some(crate::subtitles::Track::load(&sub).unwrap());
            for soft in [false,true]{
                preset.subtitles.soft=soft;
                let output=temp.path().join(if soft {"track.mp4"}else{"burn.mp4"});
                let (args,_)=build_timeline_command(&ffmpeg,&main,&preset,&output,temp.path(),&timeline,None,None).unwrap();
                let graph=&args[args.iter().position(|v|v=="-filter_complex").unwrap()+1];
                assert_eq!(graph.matches("=filename=").count(),usize::from(!soft));
                if !soft {assert!(graph.split(';').find(|v|v.contains("=filename=")).unwrap().starts_with("[2:V:0]"));}
                run(hidden_command(&ffmpeg).args(cpu_args(args)));
                let result=hidden_command(&ffprobe).args(["-v","error","-select_streams","s","-show_packets","-show_streams","-of","json"]).arg(&output).output().unwrap();
                let parsed:Value=serde_json::from_slice(&result.stdout).unwrap();
                if soft {
                    let packets=parsed["packets"].as_array().unwrap();
                    let packets:Vec<_>=packets.iter().filter(|p|p["size"]!="2").collect(); assert_eq!(packets.len(),1);
                    assert_eq!(parsed["streams"][0]["codec_name"],"mov_text");
                    let pts=packets[0]["pts_time"].as_str().unwrap().parse::<f64>().unwrap();
                    let len=packets[0]["duration_time"].as_str().unwrap().parse::<f64>().unwrap();
                    assert!((pts-(d+2.5)).abs()<0.002 && (len-3.5).abs()<0.002,"{packets:?}");
                    assert_eq!(probe_media(&output,&ffprobe).unwrap().audio_streams.len(),2);
                }else{assert_eq!(parsed["streams"].as_array().unwrap().len(),0);}
            }
            preset.cuts=vec![(0.,0.2),(1.,2.),(3.,3.4),(3.8,4.)];
            let edited=Timeline::new(&main,&preset,&ffprobe,None).unwrap();
            assert!((edited.main_length-2.2).abs()<0.001);
            for soft in [false,true]{
                preset.subtitles.soft=soft;
                let output=temp.path().join(if soft {"cut-soft.mp4"}else{"cut.mp4"});
                let (args,expected)=build_timeline_command(&ffmpeg,&main,&preset,&output,temp.path(),&edited,None,None).unwrap();
                run(hidden_command(&ffmpeg).args(cpu_args(args)));
                let info=probe_media(&output,&ffprobe).unwrap();
                assert!((info.duration-expected).abs()<0.08,"{} vs {expected}",info.duration);
                assert_eq!(info.audio_streams.len(),2);
                if soft{
                    let data=hidden_command(&ffprobe).args(["-v","error","-select_streams","s","-show_packets","-of","json"]).arg(&output).output().unwrap();
                    let v:Value=serde_json::from_slice(&data.stdout).unwrap();
                    let cue=v["packets"].as_array().unwrap().iter().find(|p|p["size"]!="2").unwrap();
                    assert_eq!(cue["pts_time"],"2.900000");
                    assert_eq!(cue["duration_time"],"1.900000");
                }
            }
            preset.cuts.clear();
        }
    }

    // Exercise the real command builder with CPU encoding, so this test can
    // run without NVIDIA hardware. FFmpeg 7.1+ and libx264 must be installed.
    #[test]
    #[ignore = "requires FFmpeg 7.1+ with libx264 and ffprobe"]
    fn ffmpeg_geometry_smoke() {
        fn run(command: &mut Command) {
            let out = command.tuned_output().expect("could not launch FFmpeg");
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        }
        let ffmpeg = find_ffmpeg().expect("ffmpeg required");
        let ffprobe = find_ffprobe(Some(&ffmpeg)).expect("ffprobe required");
        let temp = tempfile::tempdir().unwrap();
        let landscape = temp.path().join("landscape.mp4");
        let portrait = temp.path().join("portrait.mp4");
        let rotated = temp.path().join("phone.mp4");
        let anamorphic = temp.path().join("anamorphic.mp4");
        for (path, size, sar) in [
            (&landscape, "1536x864", "1/1"),
            (&portrait, "864x1536", "1/1"),
            (&anamorphic, "1152x864", "4/3"),
        ] {
            run(hidden_command(&ffmpeg)
                .args(["-y", "-v", "error", "-f", "lavfi", "-i"])
                .arg(format!("testsrc2=size={size}:rate=5"))
                .args(["-t", "1", "-vf"]).arg(format!("setsar={sar}"))
                .args(["-c:v", "libx264", "-pix_fmt", "yuv420p"]).arg(path));
        }
        run(hidden_command(&ffmpeg)
            .args(["-y", "-v", "error", "-display_rotation", "90", "-i"])
            .arg(&landscape).args(["-c", "copy"]).arg(&rotated));

        // Exercise real downscaling. Small sources are never enlarged.
        let mut preset = Preset { resolution_mode: "720p".into(), ..Preset::default() };
        for (i, (source, expected_w, expected_h)) in [
            (&landscape, 1280, 720),
            (&portrait, 720, 1280),
            (&rotated, 720, 1280),
            (&anamorphic, 1280, 720),
            (&rotated, 720, 1280), // timeline, including attached picture
        ].into_iter().enumerate() {
            if i == 4 {
                preset.preview_enabled = true;
                preset.intro_enabled = true;
                preset.intro_path = landscape.to_string_lossy().to_string();
                preset.outro_enabled = true;
                preset.outro_path = landscape.to_string_lossy().to_string();
            }
            let output = temp.path().join(format!("out_{i}.mp4"));
            let (args, _) = build_ffmpeg_command(&ffmpeg, &ffprobe, source, &preset, &output, temp.path()).unwrap();
            let mut cpu_args = Vec::new();
            let mut iter = args.into_iter();
            while let Some(arg) = iter.next() {
                match arg.as_str() {
                    "-c:v:0" => {
                        iter.next();
                        cpu_args.extend(["-c:v:0".to_string(), "libx264".to_string()]);
                    }
                    "-preset:v:0" | "-rc:v:0" | "-cq:v:0" | "-b:v:0" => { iter.next(); }
                    _ => cpu_args.push(arg),
                }
            }
            run(hidden_command(&ffmpeg).args(cpu_args));
            let out = probe_media(&output, &ffprobe).unwrap();
            assert_eq!((out.width, out.height), (expected_w, expected_h));
            assert_eq!(out.rotation, 0.0);
            assert_eq!(out.sample_aspect_ratio, "1:1");
        }
    }
}

// SSIM/VMAF read the encoded sample directly. Only Comparison needs its
// measured duration and projected size. Reuse one timeline per CQ search.
pub(crate) fn encode_sample(exe:&Path, probe:&Path, timeline:&Timeline, source:&Path,
    p:&Preset, start:f64, length:f64, path:&Path, cancel:&AtomicBool) -> Result<()> {
    let duration = timeline.main.video_duration;
    if start >= duration { bail!(crate::settings::text("Начало за пределами видео")) }
    let window = SizeSample{clip:"main", start, length:length.min(duration-start), timeline_start:start};
    let (args,span) = build_timeline_command(exe,source,p,path,path.parent().unwrap(),timeline,Some(window),Some(cancel))?;
    run_encode_graph(exe,probe,timeline,p,args,span,path,cancel,|_,_|{},true)
}

pub fn compare_clip(source:&Path,p:&Preset,start:f64,length:f64,path:&Path,cancel:&AtomicBool)->Result<(crate::player::Reference,u64,f64)>{
 let exe=engine(p).context(crate::settings::text("Нет FFmpeg"))?;
 let probe=find_ffprobe(Some(&exe)).context(crate::settings::text("Нет ffprobe"))?;
 let timeline=Timeline::new(source,p,&probe,Some(cancel))?;
 encode_sample(&exe,&probe,&timeline,source,p,start,length,path,cancel)?;
 let info=&timeline.main;
 let duration=info.video_duration;
 let actual=probe_media_interruptible(path,&probe,Some(cancel))?;
 if actual.video_duration<=0.{bail!(crate::settings::text("Пустая проба"))}
 let projected=fs::metadata(path)?.len() as f64*duration/actual.video_duration;
 let saving=100.*(1.-projected/fs::metadata(source)?.len().max(1) as f64);
 Ok((crate::player::Reference{source:source.into(),start,rotation:info.legacy_rotation_filter(),manual:info.legacy_rotation,fps:selected_output_params(p,info).2},projected as u64,saving))
}

#[test]
#[ignore="FFmpeg with libx264"]
fn preserve_nominal_thirty()->Result<()>{
    let tmp=tempfile::tempdir()?;
    let ff=find_ffmpeg().unwrap();
    let probe=find_ffprobe(Some(&ff)).unwrap();
    for (n,rate) in ["30000/1001","2997/100","30/1","24/1"].iter().enumerate(){
        let src=tmp.path().join(format!("{n}.mp4"));
        let out=tmp.path().join(format!("out{n}.mp4"));
        anyhow::ensure!(hidden_command(&ff).args(["-v","error","-f","lavfi","-i",&format!("testsrc2=size=128x72:rate={rate}"),"-frames:v","45","-c:v","libx264"]).arg(&src).status()?.success());
        let p=Preset{codec:"libx264".into(),resolution_mode:"2160p".into(),fps_mode:"30".into(),fps:30.,..Default::default()};
        run_encode(&ff,&probe,&src,&p,&out,&AtomicBool::new(false),||{},|_,_|{})?;
        let result=hidden_command(&probe).args(["-v","error","-select_streams","v:0","-show_entries","stream=avg_frame_rate,nb_frames,width,height","-of","json"]).arg(&out).output()?;
        let data:serde_json::Value=serde_json::from_slice(&result.stdout)?;
        assert_eq!(data["streams"][0]["avg_frame_rate"],*rate);
        assert_eq!(data["streams"][0]["width"],128);
        assert_eq!(data["streams"][0]["height"],72);
        assert_eq!(data["streams"][0]["nb_frames"],"45");
    }
    Ok(())
}

#[test]
fn legacy_high_targets_follow_each_source() {
    let mut preset: Preset = serde_json::from_str(r#"{"resolution_mode":"2160p","fps_mode":"60","fps":60,"upscale_streams":2,"anime":true}"#).unwrap();
    preset.normalize();
    let info = MediaInfo { width:1920, height:1080, fps:24., ..Default::default() };
    assert_eq!(selected_output_params(&preset,&info), (1920,1080,24.));
    preset.resolution_mode="720p".into();
    assert_eq!(selected_output_params(&preset,&info), (1280,720,24.));
    preset.resolution_mode="custom".into();
    preset.width=3840;
    preset.height=2160;
    preset.fps=20.;
    assert_eq!(selected_output_params(&preset,&info), (1920,1080,20.));
}
