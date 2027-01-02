use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Watermark {
    pub text: String,
    pub font_path: String,
    pub opacity: u8,
    pub duration: f64,
    pub fade_in: f64,
    pub fade_out: f64,
    pub font_size: u32,
    pub position: String,
    pub outline: bool,
    pub outline_width: u32,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Default for Watermark {
    fn default() -> Self {
        Self {
            text: "© Автор".into(),
            font_path: r"C:\Windows\Fonts\arial.ttf".into(),
            opacity: 55,
            duration: 12.0,
            fade_in: 1.0,
            fade_out: 1.0,
            font_size: 36,
            position: "bottom-right".into(),
            outline: true,
            outline_width: 2,
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Preset {
    #[serde(skip_serializing_if="OutputFormat::is_default")]
    pub output_format: OutputFormat,
    pub improve:bool,
    #[serde(default="optimal_mode")] pub quality_mode:usize,
    pub auto_cq:bool,
    #[serde(default,skip_serializing_if="Vec::is_empty")]
    pub excluded_subs: Vec<usize>,
    #[serde(default,skip_serializing_if="Vec::is_empty")]
    pub extra_tracks: Vec<crate::subtitles::Track>,
    pub copy_video: bool,
    pub smart: bool,
    #[serde(skip)] pub audio_plan:Option<Vec<crate::audio::Track>>,
    #[serde(skip)] pub fx:crate::studio::Fx,
    #[serde(skip)]
    pub cuts: Vec<crate::edit::Span>,
    pub subtitles: crate::subtitles::Style,
    #[serde(skip)]
    pub track: Option<std::sync::Arc<crate::subtitles::Track>>,
    pub name: String,
    pub codec: String,
    #[serde(deserialize_with="crate::cq::read")]
    pub cq: u8,
    pub nvenc_preset: String,
    pub copy_source_params: bool,
    pub save_file_dates: bool,
    pub resolution_mode: String,
    pub width: u32,
    pub height: u32,
    pub fps_mode: String,
    pub fps: f64,
    pub audio_mode: String,
    pub audio_bitrate: String,
    pub audio_volume_db: f64,
    pub prefix: String,
    pub suffix: String,
    pub output_dir: String,
    pub save_to_source_folder: bool,
    pub delete_source_after: bool,
    pub intro_enabled: bool,
    pub intro_path: String,
    pub outro_enabled: bool,
    pub outro_path: String,
    pub outro_min_duration_enabled: bool,
    pub outro_min_duration_minutes: f64,
    pub batch: crate::batch::Rules,
    pub mass_compression: bool,
    pub preview_enabled: bool,
    pub preview_frame_index: usize,
    pub watermarks: Vec<Watermark>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Default for Preset {
    fn default() -> Self {
        Self {
            name: "Стандарт".into(),
            output_format: OutputFormat::Mp4,
            improve:false,quality_mode:1,auto_cq:false,excluded_subs:vec![],extra_tracks:vec![],copy_video:false,smart:false, audio_plan:None,fx: Default::default(),cuts: vec![],
            subtitles: Default::default(), track: None,
            codec: "hevc_nvenc".into(),
            cq: 23,
            nvenc_preset: "p5".into(),
            copy_source_params: true,
            save_file_dates: false,
            resolution_mode: "source".into(),
            width: 1920,
            height: 1080,
            fps_mode: "source".into(),
            fps: 30.0,
            audio_mode: "copy".into(),
            audio_bitrate: "192k".into(),
            audio_volume_db: 0.0,
            prefix: String::new(),
            suffix: "_encoded".into(),
            output_dir: String::new(),
            save_to_source_folder: false,
            delete_source_after: false,
            intro_enabled: false,
            intro_path: String::new(),
            outro_enabled: false,
            outro_path: String::new(),
            outro_min_duration_enabled: false,
            outro_min_duration_minutes: 8.0,
            batch: Default::default(),
            mass_compression: false,
            preview_enabled: false,
            preview_frame_index: 0,
            watermarks: Vec::new(),
            extra: BTreeMap::new(),
        }
    }
}

/// GIF-style clips are explicitly silent HEVC in MP4. Gif always means GIF89a.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputFormat {
    #[default]
    Mp4,
    Mkv,
    GifVideo,
    Gif,
}
impl OutputFormat {
    fn is_default(&self) -> bool { *self == Self::Mp4 }
    pub fn animation(self) -> bool { matches!(self, Self::GifVideo | Self::Gif) }
    pub fn ext(self) -> &'static str {
        match self { Self::Mkv => "mkv", Self::Gif => "gif", _ => "mp4" }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Mp4 => "MP4", Self::Mkv => "MKV",
            Self::GifVideo => "GIF · H.265 (.mp4)", Self::Gif => "GIF",
        }
    }
}
impl Preset {
    pub fn min_cq(&self) -> u8 { if self.output_format.animation() {28} else {1} }
    pub fn needs_encoder(&self) -> bool { !self.copy_video && self.output_format != OutputFormat::Gif }
    pub fn allows_codec(&self, codec: &str) -> bool {
        !self.output_format.animation() || codec.starts_with("hevc_")
    }
    pub fn constrain_animation(&mut self) {
        if !self.output_format.animation() { return; }
        self.copy_video = false;
        self.smart = false;
        // A silent animation is not a replacement for the original with sound.
        self.delete_source_after = false;
        self.mass_compression = false;
        if self.output_format==OutputFormat::Gif && self.fps_mode!="source"
            && self.fps_mode.parse::<f64>().unwrap_or(self.fps)>50.0 {
            self.fps_mode="source".into();
        }
        self.quality_mode = self.quality_mode.clamp(1, 2);
        self.cq = self.cq.clamp(28, 51);
        if !self.allows_codec(&self.codec) { self.codec = "hevc_nvenc".into(); }
        match self.resolution_mode.as_str() {
            "source" | "720p" | "576p" | "480p" | "360p" => (),
            "custom" => {
                let short = self.width.min(self.height).clamp(2,720);
                self.width = short;
                self.height = short;
            }
            _ => self.resolution_mode = "source".into(),
        }
    }

    /// Only strip per-clip edits in the export snapshot. Switching formats in
    /// the editor must leave every audio mix and subtitle track intact.
    pub fn prepare_animation(&mut self) {
        if !self.output_format.animation() { return; }
        self.constrain_animation();
        if self.output_format == OutputFormat::Gif { self.auto_cq = false; }
        self.track = None;
        self.extra_tracks.clear();
        self.excluded_subs.clear();
        self.audio_plan = Some(Vec::new());
    }
    pub fn imports(&self)->impl Iterator<Item=&crate::subtitles::Track>{
        self.track.as_deref().into_iter().chain(self.extra_tracks.iter())
    }
    pub fn hard_conflict(&self) -> bool {
        !self.output_format.animation() && self.copy_video && self.track.is_some() && !self.subtitles.soft
    }
    pub fn copy_error() -> &'static str {
        crate::settings::pick("Чтобы встроить хардсабы в кадры, снимите галочку «Копировать видео» во вкладке конвертации. Для копирования выберите «Софтсабы».",
            "To burn subtitles into frames, uncheck Copy video on the conversion tab. To keep the video stream, select soft subtitles.")
    }
    pub fn prepare_copy(&mut self) {
        self.prepare_animation();
        if !self.copy_video { return; }
        self.mass_compression=false;
        self.delete_source_after=false;
        self.fps_mode="source".into();
        self.resolution_mode="source".into();
    }

    /// Threshold applies only to the original main video, strictly greater.
    pub fn use_outro(&self, main_duration: f64) -> bool {
        self.outro_enabled && !self.outro_path.trim().is_empty()
            && (!self.outro_min_duration_enabled
                || main_duration > self.outro_min_duration_minutes * 60.0)
    }

    pub fn normalize(&mut self) {
        self.outro_min_duration_minutes = if self.outro_min_duration_minutes.is_finite() {
            self.outro_min_duration_minutes.clamp(0.0, 100_000.0)
        } else { 8.0 };
        // Drop obsolete model options captured by serde(flatten) in old presets.
        self.extra.remove("anime");
        self.extra.remove("upscale_streams");
        self.cq = self.cq.clamp(1,51);
        self.width = self.width.clamp(2, 16384);
        self.height = self.height.clamp(2, 16384);
        self.fps = self.fps.clamp(1.0, 240.0);
        self.audio_volume_db = self.audio_volume_db.clamp(-20.0, 20.0);
        self.preview_frame_index = self.preview_frame_index.min(29);
        if !crate::hardware::CODECS.contains(&self.codec.as_str()) {
            self.codec = "hevc_nvenc".into();
        }
        if !matches!(self.nvenc_preset.as_str(), "p1" | "p2" | "p3" | "p4" | "p5" | "p6" | "p7") {
            self.nvenc_preset = "p5".into();
        }
        if !matches!(self.audio_mode.as_str(), "copy" | "aac") {
            self.audio_mode = "copy".into();
        }
        if !matches!(self.audio_bitrate.as_str(), "96k" | "128k" | "160k" | "192k" | "256k" | "320k") {
            self.audio_bitrate = "192k".into();
        }
        self.constrain_animation();
        self.watermarks.retain(|w| !w.text.trim().is_empty());
    }
}

#[derive(Clone, Debug)]
#[derive(serde::Serialize,serde::Deserialize)]
pub struct QueueTask {
    // Persisted before spawning FFmpeg. Completed records take precedence.
    #[serde(default)]
    pub active_run: bool,
    #[serde(default)] pub sizes:Option<(u64,u64)>,
    pub id: String,
    pub source: PathBuf,
    #[serde(with="crate::batch::snapshot")]
    pub preset: Preset,
    pub status: String,
    pub progress: u8,
    pub fps: Option<f64>,
    pub result: String,
    pub output: Option<PathBuf>,
}

impl QueueTask {
    pub fn new(source: PathBuf, mut preset: Preset) -> Self {
        preset.prepare_animation();
        Self {
            active_run:false, sizes:None,
            id: uuid::Uuid::new_v4().simple().to_string(),
            source,
            preset,
            status: "В очереди".into(),
            progress: 0,
            fps: None,
            result: String::new(),
            output: None,
        }
    }

    pub fn is_finished(&self) -> bool {
        self.status == "Пропущено" || self.status == "Готово" || self.status == "Ошибка" || self.status == "Остановлено"
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn outro_threshold_strict_and_legacy_presets() {
        let old: Preset = serde_json::from_str(r#"{"outro_enabled":true,"outro_path":"outro.mp4"}"#).unwrap();
        assert!(!old.mass_compression);
        assert!(old.use_outro(1.0));
        let p = Preset { outro_min_duration_enabled: true, ..old };
        assert!(!p.use_outro(479.99));
        assert!(!p.use_outro(480.0));
        assert!(p.use_outro(480.01));
        let off = Preset { outro_enabled: false, ..p };
        assert!(!off.use_outro(999.0));
    }
}

fn optimal_mode()->usize{1}
