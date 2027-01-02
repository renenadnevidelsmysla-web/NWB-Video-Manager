mod formats;
mod sidecars;
mod project;
mod jobs;
mod workspace;
use crate::media::{self, MediaInfo, find_ffmpeg, find_ffprobe};
use crate::models::{OutputFormat, Preset, QueueTask, Watermark};
use crate::worker::{WorkerEvent, WorkerHandle, start_worker};
use eframe::egui;
use egui::{Color32, RichText, Vec2};
use rfd::FileDialog;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;

fn filename_field(ui:&mut egui::Ui, name:&str, text:&mut String) {
    ui.add(egui::TextEdit::singleline(text).id(egui::Id::new(("filename",name))).desired_width(130.));
}

#[test]
fn paste_into_filename_fields() {
    let ctx=egui::Context::default();
    let mut prefix=String::new();
    let mut suffix=String::new();
    for (field,value) in [("prefix","Ёлки_"),("suffix","_1080p")] {
        for paste in [false,true] {
            let mut input=egui::RawInput::default();
            if paste {input.events.push(egui::Event::Paste(value.to_owned()));}
            let mut output=ctx.run_ui(input,|ui|{
                if !paste {ui.memory_mut(|m|m.request_focus(egui::Id::new(("filename",field))));}
                filename_field(ui,"prefix",&mut prefix);
                filename_field(ui,"suffix",&mut suffix);
            });
            output.textures_delta.clear();
        }
    }
    assert_eq!(prefix,"Ёлки_");
    assert_eq!(suffix,"_1080p");
}

pub(crate) const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4","mkv","mov","avi","m4v","webm","ts","mxf","flv","wmv","mpg","mpeg","mpe",
    "mts","m2ts","m2v","vob","3gp","3g2","ogv","asf","divx","f4v","rm","rmvb","dv",
    "mjpeg","mjpg","h264","h265","hevc","av1","ivf","m2t","m1v","mod","tod","y4m","wtv","mkv3d",
    "vro","m2p","m2ps","mpv","mpv2","mpeg1","mpeg2","m2tp",
    "dat","evo",
    "trp","tp","tts","dvr-ms","dif","dvx","xvid","qt","hdmov","3gpp","3gpp2","3gp2",
    "ogm","ogx","rv","rmv","fli","flc","bik","smk","nuv","amv","h261","h263","264","265",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum MainTab { Convert, Audio, Subtitles, Edit, Compare, Queue, Stats }

#[derive(Clone, Copy, PartialEq, Eq)]
enum PreviewPurpose { Primary, Batch }

struct PreviewPicker {
    source: PathBuf,
    selected: usize,
    textures: Vec<Option<egui::TextureHandle>>,
    done: usize,
    failed: usize,
    status: String,
    rx: Receiver<PreviewEvent>,
    cancel: Arc<AtomicBool>,
    join: Option<thread::JoinHandle<()>>,
    preview_dir: PathBuf,
    purpose: PreviewPurpose,
}

enum PreviewEvent {
    Frame { index: usize, path: Option<PathBuf> },
    Finished,
}

struct WatermarkEditor {
    value: Watermark,
    index: Option<usize>,
}

struct EstimateRequest {
    key: String,
    rx: Receiver<Result<media::SizeEstimate, String>>,
    cancel: Arc<AtomicBool>,
    join: thread::JoinHandle<()>,
}

struct ToolbarIcons {
    folder: egui::TextureHandle,
    add_video: egui::TextureHandle,
    add_queue: egui::TextureHandle,
    start_queue: egui::TextureHandle,
    stop_queue: egui::TextureHandle,
}

impl ToolbarIcons {
    fn new(ctx: &egui::Context) -> Self {
        fn load(ctx: &egui::Context, name: &str, bytes: &[u8]) -> egui::TextureHandle {
            // The PNG assets are compiled into the executable; no separate
            // asset directory or installed icon/symbol font is needed at runtime.
            let rgba = image::load_from_memory(bytes).expect("Invalid embedded toolbar icon").into_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            let image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
            ctx.load_texture(name, image, egui::TextureOptions::LINEAR)
        }
        Self {
            folder:load(ctx,"toolbar_folder",include_bytes!("../assets/icons/add_folder.png")),
            add_video: load(ctx, "toolbar_add_video", include_bytes!("../assets/icons/add_video.png")),
            add_queue: load(ctx, "toolbar_add_queue", include_bytes!("../assets/icons/add_queue.png")),
            start_queue: load(ctx, "toolbar_start_queue", include_bytes!("../assets/icons/start_queue.png")),
            stop_queue: load(ctx, "toolbar_stop_queue", include_bytes!("../assets/icons/stop_queue.png")),
        }
    }
}

fn action_button(icon: &egui::TextureHandle, label: &'static str) -> egui::Button<'static> {
    let solid=label==crate::settings::text("Начать обработку") || label==crate::settings::text("Остановить");
    let ink=if solid { Color32::WHITE } else {crate::palette::ink()};
    // The atom tuple preserves the explicit 28-point image size; the
    // image_and_text convenience constructor caps icons to the text height.
    egui::Button::new((
        egui::Image::new((icon.id(), Vec2::splat(28.0))).tint(if icon.name()=="toolbar_folder" || icon.name()=="toolbar_add_video" {Color32::WHITE} else {ink}),
        RichText::new(label).strong().color(ink),
    )).frame(true)
}

pub struct NwbVideoApp {
    active:usize, source_query:String, estimate_checked:Option<std::time::Instant>,audio:HashMap<PathBuf,crate::audio::Panel>, audio_player:crate::player::Player,
    auto:crate::quality::Auto,
    player: crate::player::Player,
    tracks: HashMap<PathBuf,Vec<Arc<crate::subtitles::Track>>>,
    frames: HashMap<PathBuf,usize>,
    edit_warning:bool,
    omitted:Vec<PathBuf>,
    edits: HashMap<PathBuf,crate::edit::Editor>,

    softsubs:HashMap<PathBuf,crate::softsubs::Panel>,
    toolbar_icons: ToolbarIcons,
    settings:crate::settings::Settings,
    config_dir: PathBuf,
    caption_library:crate::captions::Library,
    presets: Vec<Preset>,
    current_preset: usize,
    preset: Preset,
    before_animation: Option<Box<Preset>>,
    input_paths: Vec<PathBuf>,
    input_selected: HashSet<PathBuf>,
    roots:HashMap<PathBuf,PathBuf>,
    scans:Vec<Receiver<(crate::batch::Imports,usize)>>,
    monitor:crate::monitor::Monitor,
    dirty:bool,
    queue: Vec<QueueTask>,
    queue_selected: HashSet<String>,
    jobs: jobs::View,
    pending_project: Option<project::Pending>,
    sidecars:sidecars::Search,
    depth_refresh:bool, depth:crate::hardware::Depth,hardware:crate::hardware::Hardware, compare:crate::compare::Compare,
    tab: MainTab,
    recovery: bool,
    confirm_exit: bool,
    stopping_for_exit: bool,
    worker: Option<WorkerHandle>,
    worker_rx: Receiver<WorkerEvent>,
    worker_tx: Sender<WorkerEvent>,
    copy_warning: bool,
    status: String,
    preview_picker: Option<PreviewPicker>,
    preview_cache: Option<tempfile::TempDir>,
    pending_batch: Vec<PathBuf>,
    pending_batch_index: usize,
    batch_preset: Option<Preset>,
    watermark_editor: Option<WatermarkEditor>,
    selected_watermark: Option<usize>,
    new_preset_dialog: Option<String>,
    delete_preset_confirmation: bool,
    preset_name_error: String,
    estimate_cache: HashMap<PathBuf, MediaInfo>,
    estimate_request: Option<EstimateRequest>,
    estimate_pending: Option<(String, std::time::Instant)>,
    detailed_size: bool,
    recent_sizes: std::collections::VecDeque<(String, media::SizeEstimate)>,
    estimate_result: Option<(String, Result<media::SizeEstimate, String>)>,
}

impl NwbVideoApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_theme(egui::Theme::Dark);
        let mut style = (*cc.egui_ctx.style_of(egui::Theme::Dark)).clone();
        style.visuals = egui::Visuals::dark();
        style.spacing.item_spacing = Vec2::new(8.0, 7.0);
        style.spacing.button_padding = Vec2::new(10.0, 7.0);
        crate::interface::theme(&mut style);
        cc.egui_ctx.set_style_of(egui::Theme::Dark, style);

        let config_dir = dirs::config_dir().unwrap_or_else(|| std::env::current_dir().unwrap_or_default()).join("VideoForge");
        let _ = fs::create_dir_all(&config_dir);
        let (worker_tx, worker_rx) = mpsc::channel();
        let mut app = Self {
            toolbar_icons: ToolbarIcons::new(&cc.egui_ctx),
            caption_library:crate::captions::Library::load(&config_dir),
            settings:crate::settings::Settings::load(&config_dir,&cc.egui_ctx),
            config_dir,
            presets: vec![Preset{auto_cq:true,..Default::default()}],
            current_preset: 0, copy_warning:false,
            preset: Preset::default(),
            before_animation: None,
            edits:Default::default(), player: Default::default(), tracks:Default::default(),frames:Default::default(),edit_warning:false,omitted:vec![],softsubs:Default::default(),
            input_paths: Vec::new(),
            input_selected: HashSet::new(),
            roots:Default::default(),scans:vec![],monitor:Default::default(),dirty:false,queue: Vec::new(),
            queue_selected: HashSet::new(), jobs:Default::default(),pending_project:None,sidecars:Default::default(),
            active:0,source_query:String::new(),estimate_checked:None,audio:Default::default(),audio_player:Default::default(),auto:Default::default(),depth_refresh:true,depth:Default::default(),hardware:Default::default(),compare:Default::default(),tab: MainTab::Convert,
            recovery:false, confirm_exit:false, stopping_for_exit:false, worker: None,
            worker_rx,
            worker_tx,
            status: crate::settings::text("Готово. Перетащите видео в окно или нажмите «Добавить видео».").into(),
            preview_picker: None,
            preview_cache: None,
            pending_batch: Vec::new(),
            pending_batch_index: 0,
            batch_preset: None,
            watermark_editor: None,
            selected_watermark: None,
            new_preset_dialog: None,
            delete_preset_confirmation: false,
            preset_name_error: String::new(),
            estimate_cache: HashMap::new(),
            estimate_request: None,
            estimate_pending: None,
            detailed_size: false,
            recent_sizes: Default::default(),
            estimate_result: None,
        };
        app.load_presets();
        app.preset = app.presets.get(app.current_preset).cloned().unwrap_or_default();
        app.preset.normalize();
        if !cfg!(test){
            app.hardware.experiments=app.settings.experimental;
            app.hardware.scan(&app.preset.codec);
            app.monitor.history=crate::batch::Record::read(&app.config_dir);
            match crate::batch::load(&app.config_dir,&app.monitor.history){
                Ok(q)=>{
                    app.recovery = q.iter().any(|t| t.active_run && jobs::pending(t));
                    if app.recovery { app.tab = MainTab::Queue; }
                    app.queue=q;
                },
                Err(e)=>app.monitor.error=crate::local_format!("Ошибка чтения очереди: {e}","{nwb_part0} {e}",[nwb_part0="Could not load queue:"]),
            }
        }
        app
    }

    fn presets_file(&self) -> PathBuf { self.config_dir.join("presets.json") }
    fn load_presets(&mut self) {
        if let Ok(data) = fs::read_to_string(self.presets_file()) {
            if let Ok(value) = serde_json::from_str::<Value>(&data) {
                if let Some(items) = value.get("presets").and_then(Value::as_array) {
                    let mut presets: Vec<Preset> = items.iter().filter_map(|v|{
                        let mut p:Preset=serde_json::from_value(v.clone()).ok()?;
                        if v.get("auto_cq").is_none() && p.name=="Стандарт" && p.cq==23 {p.auto_cq=true;}
                        Some(p)
                    }).collect();
                    for p in &mut presets { p.normalize(); }
                    if !presets.is_empty() { self.presets = presets; }
                }
            }
        }
        if self.presets.is_empty() { self.presets.push(Preset::default()); }
        self.current_preset = 0;
    }

    fn save_presets(&mut self) {
        let payload = json!({ "version": 1, "presets": self.presets });
        match serde_json::to_vec_pretty(&payload) {
            Ok(bytes) => if let Err(error) = fs::write(self.presets_file(), bytes) { self.status = crate::local_format!("Не удалось сохранить пресеты: {error}","{nwb_part0} {error}",[nwb_part0="Could not save presets:"]); },
            Err(error) => self.status = crate::local_format!("Не удалось сериализовать пресеты: {error}","{nwb_part0} {error}",[nwb_part0="Could not serialize presets:"]),
        }
    }

    fn save_current_preset(&mut self) {
        if self.current_preset < self.presets.len() {
            self.presets[self.current_preset] = self.preset.clone();
            self.save_presets();
            self.status = crate::local_format!("Пресет «{}» сохранён.","{nwb_part0}{}{nwb_part2}",[nwb_part0="Preset “",nwb_part2="” saved."], self.preset.name);
        }
    }

    fn apply_preset(&mut self, i:usize){
        let enabled=self.preset.preview_enabled;
        self.auto.close();
        self.before_animation=None;
        self.preset=self.presets[i].clone();
        self.depth_refresh=true;
        if let Some(path)=self.input_paths.get(self.active){
            self.preset.preview_enabled=enabled;
            self.preset.preview_frame_index=self.frames.get(path).copied().unwrap_or(0);
        }
    }

    fn change_preset(&mut self, new_index: usize) {
        if new_index >= self.presets.len() || new_index == self.current_preset { return; }
        self.current_preset = new_index;
        self.apply_preset(new_index);
        self.preset.normalize();
        self.invalidate_estimate();
    }

    fn add_files_dialog(&mut self) {
        let paths = FileDialog::new().add_filter(crate::settings::text("Видео"), VIDEO_EXTENSIONS).pick_files();
        if let Some(paths) = paths { self.add_input_paths(paths); }
    }

    fn save_queue(&mut self) -> bool {
        if self.dirty && !cfg!(test){
            if let Err(e)=crate::batch::save(&self.config_dir,&self.queue){
                self.monitor.error=crate::local_format!("Ошибка сохранения очереди: {e}","{nwb_part0} {e}",[nwb_part0="Could not save queue:"]);
                self.dirty=false;
                self.status=self.monitor.error.clone();
                return false;
            }
            self.dirty=false;
        }
        true
    }
    fn add_input_paths(&mut self, paths: Vec<PathBuf>) {
        if paths.iter().any(|p|p.is_dir()){
            let (tx,rx)=mpsc::channel();
            self.scans.push(rx);
            self.status=crate::settings::text("Поиск видео в папках…").into();
            thread::spawn(move||{let _=tx.send(crate::batch::scan(paths,VIDEO_EXTENSIONS));});
            return
        }
        self.import(paths.into_iter().map(|p|(p,None)).collect());
    }
    fn import(&mut self,paths:crate::batch::Imports){
        let mut known:HashSet<_>=self.input_paths.iter().cloned().collect();
        let mut added = 0;
        for (path,root) in paths {
            if root.is_none() && !path.is_file(){continue}
            if let Some(root)=root{self.roots.entry(path.clone()).or_insert(root);}
            if !known.insert(path.clone()){continue}

            self.input_paths.push(path);
            added += 1;
        }
        if added==0{self.status=crate::settings::text("Новых видео не найдено").into();}
        if added > 0 {
            self.depth_refresh=true;
            self.auto.warnings.clear();self.auto.matched.clear();self.auto.close();
            if self.preset.auto_cq && self.preset.needs_encoder() && self.worker.is_none(){
                self.compare.suspend();self.tab=MainTab::Convert;
            }
            self.activate(self.input_paths.len()-1);
            self.input_selected.clear();
            self.status = crate::local_format!("Добавлено файлов: {added}","{nwb_part0} {added}",[nwb_part0="Files added:"]);
            self.estimate_cache.clear();
            self.invalidate_estimate();
        }
    }

    fn remove_selected_inputs(&mut self) {
        let old=self.input_paths.get(self.active).cloned();
        self.roots.retain(|p,_|!self.input_selected.contains(p));
        self.input_paths.retain(|p| !self.input_selected.contains(p));
        self.audio.retain(|p,_|!self.input_selected.contains(p));
        self.edits.retain(|p,_|!self.input_selected.contains(p));
        self.frames.retain(|p,_|!self.input_selected.contains(p));
        self.tracks.retain(|p,_|!self.input_selected.contains(p));
        self.softsubs.retain(|p,_|!self.input_selected.contains(p));
        let next=old.and_then(|path| self.input_paths.iter().position(|p|p==&path))
            .unwrap_or(self.active.min(self.input_paths.len().saturating_sub(1)));
        self.depth_refresh=true;
        self.activate(next);
        self.input_selected.clear();
        self.estimate_cache.clear();
        self.invalidate_estimate();
    }

    fn choose_output_dir(&mut self) {
        let initial = if self.preset.output_dir.trim().is_empty() { None } else { Some(PathBuf::from(&self.preset.output_dir)) };
        let mut dialog = FileDialog::new();
        if let Some(path) = initial.as_ref() { dialog = dialog.set_directory(path); }
        if let Some(path) = dialog.pick_folder() { self.preset.output_dir = path.to_string_lossy().to_string(); }
    }

    fn choose_timeline_file(&mut self, intro: bool) {
        if let Some(path) = FileDialog::new().add_filter(crate::settings::text("Видео"), VIDEO_EXTENSIONS).pick_file() {
            if intro { self.preset.intro_path = path.to_string_lossy().to_string(); }
            else { self.preset.outro_path = path.to_string_lossy().to_string(); }
        }
    }

    fn ready(&self)->bool{!self.auto.busy() && !self.depth.busy() && self.worker.is_none() && !self.compare.busy() && (self.preset.output_format==OutputFormat::Gif || self.depth.allows(&self.hardware,&self.preset.codec))}

    fn start_preview_picker(&mut self, source: PathBuf, selected: usize, purpose: PreviewPurpose) {
        self.stop_estimate_and_wait();
        let ffmpeg = find_ffmpeg();
        let ffprobe = find_ffprobe(ffmpeg.as_deref());
        let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg, ffprobe) else {
            self.status = crate::settings::text("Для просмотра кадров необходимы FFmpeg и ffprobe.").into();
            return;
        };
        let (tx, rx) = mpsc::channel();
        let info = if let Some(info) = self.estimate_cache.get(&source) {
            info.clone()
        } else {
            match media::probe_media(&source, &ffprobe) {
                Ok(info) => {
                    self.estimate_cache.insert(source.clone(), info.clone());
                    info
                }
                Err(error) => { self.status = crate::local_format!("Не удалось прочитать видео: {error}","{nwb_part0} {error}",[nwb_part0="Could not read video:"]); return; }
            }
        };
        if self.preview_cache.is_none() {
            match tempfile::Builder::new().prefix("nwb-preview-").tempdir() {
                Ok(dir) => self.preview_cache = Some(dir),
                Err(error) => { self.status = crate::local_format!("Не удалось создать кэш превью: {error}","{nwb_part0} {error}",[nwb_part0="Could not create preview cache:"]); return; }
            }
        }
        let cuts=self.edits.get(&source).map_or(&[][..],|e|e.cuts.as_slice());
        let timestamps=media::preview_timestamps(&info,cuts);
        let preview_dir = self.preview_cache.as_ref().unwrap().path().join(preview_cache_key(&source,cuts));
        if let Err(error) = fs::create_dir_all(&preview_dir) {
            self.status = crate::local_format!("Не удалось создать кэш превью: {error}","{nwb_part0} {error}",[nwb_part0="Could not create preview cache:"]);
            return;
        }
        let cache_complete = (0..30).all(|i| {
            let path = preview_dir.join(format!("frame_{i:02}.jpg"));
            path.is_file() && fs::metadata(path).map(|meta| meta.len() > 0).unwrap_or(false)
        });
        let cancel = Arc::new(AtomicBool::new(false));
        let join = if cache_complete {
            for i in 0..30 {
                let _ = tx.send(PreviewEvent::Frame { index: i, path: Some(preview_dir.join(format!("frame_{i:02}.jpg"))) });
            }
            let _ = tx.send(PreviewEvent::Finished);
            None
        } else {
            let source_for_thread = source.clone();
            let cancel_thread = Arc::clone(&cancel);
            let output_dir = preview_dir.clone();
            Some(thread::spawn(move || {
                let frame_tx = tx.clone();
                media::extract_preview_grid(ffmpeg, source_for_thread, info, output_dir, timestamps, cancel_thread, move |index, path, _| {
                    let _ = frame_tx.send(PreviewEvent::Frame { index, path });
                });
                let _ = tx.send(PreviewEvent::Finished);
            }))
        };
        self.preview_picker = Some(PreviewPicker {
            source, selected: selected.min(29), textures: (0..30).map(|_| None).collect(),
            done: 0, failed: 0, status: if cache_complete { crate::settings::text("Загрузка кадров из кэша…").into() } else { crate::settings::text("Извлечение кадров…").into() }, rx, cancel,
            join, preview_dir, purpose,
        });
    }

    fn open_primary_preview(&mut self) {
        if self.input_paths.is_empty() {
            self.status = crate::settings::text("Сначала добавьте хотя бы одно исходное видео в список.").into();
            return;
        }
        self.start_preview_picker(self.input_paths[self.active].clone(), self.preset.preview_frame_index, PreviewPurpose::Primary);
    }

    fn attach_tracks(&self,source:&Path,p:&mut Preset){
        let mut rows=self.tracks.get(source).into_iter().flatten();
        p.excluded_subs=self.softsubs.get(source).map(|panel|panel.excluded.clone()).unwrap_or_default();
        p.track=rows.next().cloned();
        p.extra_tracks=rows.map(|t|t.as_ref().clone()).collect();
        if let Some(&frame)=self.frames.get(source){p.preview_frame_index=frame;}
        else if self.input_paths.get(self.active).is_some_and(|first|first!=source){p.preview_frame_index=0;}
    }
    fn enqueue(&mut self,source:PathBuf,mut preset:Preset){
        if preset.auto_cq && let Some(&cq)=self.auto.matched.get(&crate::quality::signature(&source,&preset)){
            preset.cq=cq;preset.auto_cq=false;
        }
        self.attach_tracks(&source,&mut preset);preset.audio_plan=self.audio.get(&source).and_then(|a|a.snapshot());
        preset.cuts=self.edits.get(&source).map(|e|e.cuts.clone()).unwrap_or_default();
        if let Some(e)=self.edits.get(&source){preset.fx=e.studio.fx.clone();}
        if !preset.cuts.is_empty()||preset.fx!=Default::default(){preset.delete_source_after=false;}
        if !preset.fx.join.is_empty(){preset.mass_compression=false;}
        preset.prepare_copy();
        crate::batch::apply_tree(&mut preset,&source,self.roots.get(&source));
        self.monitor.countdown=None;self.dirty=true;
        self.queue.push(QueueTask::new(source,preset));
    }
    fn incompatible_subs(&mut self) -> bool {
        self.conflicts(false)
    }

    fn conflicts(&mut self,one:bool)->bool{
        let sources=if one{&self.input_paths[self.active..=self.active]}else{&self.input_paths[..]};
        if self.preset.copy_video && (self.preset.preview_enabled || (self.preset.intro_enabled && !self.preset.intro_path.is_empty()) || (self.preset.outro_enabled && !self.preset.outro_path.is_empty()) ||
           !self.preset.watermarks.is_empty() || sources.iter().any(|path|self.edits.get(path).is_some_and(|e|e.studio.fx!=Default::default()))){
            self.edit_warning=true;
            return true;
        }
        if self.preset.copy_video && !self.preset.subtitles.soft && sources.iter().any(|p|self.tracks.contains_key(p)) {
            self.copy_warning = true;
            return true;
        }
        false
    }
    fn begin_queue_batch(&mut self) {
        if self.preview_picker.is_some() || !self.scans.is_empty() || self.incompatible_subs() {return;}
        if self.input_paths.is_empty() {
            self.status = crate::settings::text("Сначала добавьте видео в список источников.").into();
            return;
        }
        if self.worker.is_some() {
            self.status = crate::settings::text("Нельзя добавлять задания во время обработки очереди.").into();
            return;
        }
        let snapshot = self.preset.clone();
        let files = self.input_paths.clone();
        self.pending_batch.clear();
        self.pending_batch_index = 0;
        self.batch_preset = Some(snapshot.clone());
        if snapshot.preview_enabled && !snapshot.copy_video {
            self.pending_batch = files;
            self.open_next_batch_preview();
        } else {
            for path in files { self.enqueue(path,snapshot.clone()); }
            self.status = crate::local_format!("В очередь добавлено заданий: {}","{nwb_part0} {}",[nwb_part0="Jobs added:"], self.input_paths.len());
        }
    }

    fn open_next_batch_preview(&mut self) {
        // Drain already chosen frames iteratively in import order, even for very large batches.
        while let Some(path)=self.pending_batch.get(self.pending_batch_index).cloned(){
            if self.frames.contains_key(&path) || self.input_paths.get(self.active)==Some(&path){
                if let Some(preset)=self.batch_preset.clone(){ self.enqueue(path,preset); }
            }else{
                self.start_preview_picker(path,0,PreviewPurpose::Batch);
                if self.preview_picker.is_some(){ return; }
            }
            self.pending_batch_index+=1;
        }
        self.pending_batch.clear();
        self.pending_batch_index=0;
        self.batch_preset=None;
        self.status=crate::settings::text("Добавление заданий в очередь завершено.").into();
    }

    fn finish_preview(&mut self, accepted: bool, selected: usize) {
        let Some(picker) = self.preview_picker.take() else { return; };
        picker.cancel.store(true, Ordering::Relaxed);
        if let Some(join) = picker.join { let _ = join.join(); }
        let _keep_cache_dir = picker.preview_dir.clone();
        if accepted { self.frames.insert(picker.source.clone(),selected.min(29)); }
        if self.input_paths.get(self.active)!=Some(&picker.source) && picker.purpose==PreviewPurpose::Primary {return;}
        match picker.purpose {
            PreviewPurpose::Primary => {
                if accepted {
                    self.preset.preview_frame_index = selected.min(29);
                    self.preset.preview_enabled = true;
                    self.status = crate::local_format!("Выбран кадр превью №{}.","{nwb_part0} {} {nwb_part2}",[nwb_part0="Preview frame",nwb_part2="selected."], selected + 1);
                }
            }
            PreviewPurpose::Batch => {
                if accepted {
                    if let Some(mut preset) = self.batch_preset.clone() {
                        preset.preview_frame_index = selected.min(29);
                        self.enqueue(picker.source,preset);
                    }
                }
                self.pending_batch_index += 1;
                self.open_next_batch_preview();
            }
        }
    }

    fn fill_empty_queue(&mut self) {
        if self.queue.is_empty() {
            for path in self.input_paths.clone(){self.enqueue(path,self.preset.clone());}
        }
    }

    fn start_queue(&mut self) {
        self.try_start(None);
    }

    fn try_start(&mut self,delete:Option<bool>) {
        if self.worker.is_some() || self.preview_picker.is_some() || !self.scans.is_empty() { return; }
        if self.queue.is_empty() && self.incompatible_subs() {return;}
        let auto_fill=self.queue.is_empty();
        self.fill_empty_queue();
        if self.queue.is_empty(){
            self.status=crate::settings::text("Сначала добавьте видео в список источников.").into();
            return;
        }
        // Keep failed automatic starts editable. No stale preset snapshot survives a failed check.
        let mut pending:Vec<_>=if auto_fill{std::mem::take(&mut self.queue)}
            else{self.queue.iter().filter(|t|jobs::pending(t)).cloned().collect()};
        if pending.is_empty() {
            self.tab=MainTab::Queue;
            self.status = crate::settings::text("Нет заданий, ожидающих обработки.").into();
            return;
        }
        if !self.settings.experimental && pending.iter().any(|t|t.preset.needs_encoder() && crate::hardware::experimental(&t.preset.codec)){
            self.status=crate::settings::pick("Включите экспериментальные кодеки в настройках","Enable experimental codecs in Settings").into();return;
        }
        if pending.iter().any(|t|t.preset.prefix.contains(['/','\\']) || t.preset.suffix.contains(['/','\\'])){
            self.status=crate::settings::pick("Проверьте префикс и суффикс имени файла","Check the filename prefix and suffix").into();return;
        }
        if pending.iter().any(|t|t.preset.hard_conflict()){self.copy_warning=true;return;}
        if self.auto.busy()||self.compare.busy()||pending.iter().any(|t|t.preset.needs_encoder() && !self.hardware.ok(&t.preset.codec,false)){self.status=crate::settings::text("Проверьте кодировщики заданий и дождитесь завершения пробы").into();return}
        let deletes=pending.iter().filter(|t|t.preset.delete_source_after).count();
        if deletes>0 && delete.is_none(){self.jobs.review=deletes;return;}
        if delete==Some(false){ for t in &mut pending{t.preset.delete_source_after=false;} }
        if auto_fill {self.queue=pending.clone();}else if delete==Some(false){
            for t in self.queue.iter_mut().filter(|t|jobs::pending(t)){t.preset.delete_source_after=false;}
        }
        self.jobs.reset_search();
        self.dirty=true;
        self.stop_estimate_and_wait();
        for t in &mut self.queue { t.active_run = jobs::pending(t); }
        if !self.save_queue() {
            for t in &mut self.queue { t.active_run = false; }
            return;
        }
        self.monitor.begin(pending.len());
        self.worker = Some(start_worker(pending, self.worker_tx.clone(),self.config_dir.clone()));
        self.status = crate::settings::text("Очередь запущена…").into();
        self.tab = MainTab::Queue;
    }

    fn stop_queue(&mut self) {
        if let Some(worker) = &self.worker {
            worker.stop();
            self.status = crate::settings::text("Запрошена остановка текущего задания…").into();
        }
    }

    fn poll_worker(&mut self) {
        while let Ok(event) = self.worker_rx.try_recv() {
            match event {
                WorkerEvent::TaskStarted { id, preset_name } => {
                    if let Some(task) = self.queue.iter_mut().find(|t| t.id == id) {
                        task.progress=0;task.fps=None;task.status = "Обработка".into();
                        task.result = crate::local_format!("Пресет: {preset_name}","{nwb_part0} {preset_name}",[nwb_part0="Preset:"]);
                    }
                }
                WorkerEvent::TaskPhase { id, message } => {
                    if let Some(task) = self.queue.iter_mut().find(|t| t.id == id) {
                        task.result = message;
                    }
                }
                WorkerEvent::Progress { id, percent, fps } => {
                    if let Some(task) = self.queue.iter_mut().find(|t| t.id == id) {
                        self.monitor.sample(fps,percent);task.progress = percent;
                        task.fps = Some(fps);
                    }
                }
                WorkerEvent::ChaptersOmitted(path)=>self.omitted.push(path),
                WorkerEvent::LogError(e)=>self.monitor.error=crate::local_format!("Ошибка записи истории: {e}","{nwb_part0} {e}",[nwb_part0="Could not write history:"]),
                WorkerEvent::TaskFinished(r) => {
                    if let Some(task)=self.queue.iter_mut().find(|t|t.id==r.id){
                        task.status=r.status.clone();
                        task.result=r.message.clone();
                        task.output=r.output.clone();
                        if let Some(out)=&task.output{
                            task.sizes=Some((r.input,r.bytes));
                            task.progress=100;
                            task.result=format!("{} · {}",r.message,out.display());
                        }
                    }
                    if self.stopping_for_exit && r.status == "Остановлено"
                        && let Some(task) = self.queue.iter_mut().find(|t| t.id == r.id) {
                        jobs::retry(task);
                        task.active_run = true;
                    }
                    self.monitor.record(r);
                }
                WorkerEvent::QueueFinished => {
                    self.dirty=true;
                    for t in &mut self.queue {
                        t.active_run = self.stopping_for_exit && jobs::pending(t);
                    }
                    self.confirm_exit = false;
                    let drained=self.worker.as_ref().is_some_and(|w|w.finish_current.load(Ordering::Acquire));
                    let remaining=self.queue.iter().any(jobs::pending);
                    self.monitor.end(drained||remaining||self.worker.as_ref().is_none_or(|w|w.cancel.load(Ordering::Relaxed)));
                    if let Some(mut worker) = self.worker.take() {
                        if let Some(join) = worker.join.take() { let _ = join.join(); }
                    }
                    self.status = if remaining {crate::settings::pick("Остались задания. Нажмите «Начать обработку» для продолжения.","Jobs remain. Start processing to continue.")}else{crate::settings::text("Обработка очереди завершена.")}.into();
                }
            }
        }
    }

    fn invalidate_estimate(&mut self) {
        self.estimate_checked=None;
        if let Some(request) = &self.estimate_request {
            request.cancel.store(true, Ordering::Relaxed);
        }
        self.estimate_pending = None;
        self.estimate_result = None;
    }

    fn stop_estimate_and_wait(&mut self) {
        if let Some(request) = self.estimate_request.take() {
            request.cancel.store(true, Ordering::Relaxed);
            let _ = request.join.join();
        }
        self.estimate_pending = None;
    }

    fn estimate_key(&self) -> Option<String> {
        let source = self.input_paths.get(self.active)?;
        let mut preset = self.preset.clone();
        // Non-encoding preferences do not invalidate a measured estimate.
        preset.name.clear();
        preset.prefix.clear();
        preset.suffix.clear();
        preset.output_dir.clear();
        preset.save_to_source_folder = false;
        preset.save_file_dates = false;
        preset.delete_source_after = false;
        preset.mass_compression = false;
        preset.extra.clear();
        // CQ already embodies the profile and is the value the encoder sees.
        preset.quality_mode = 1;
        preset.auto_cq = false;
        if preset.preview_enabled && let Some(&index) = self.frames.get(source) {
            preset.preview_frame_index = index;
        }
        let mut key = format!("{}|{}",self.detailed_size,serde_json::to_string(&preset).ok()?);
        fn append_file(key: &mut String, path: &Path) {
            key.push_str(&format!("|{:?}", path));
            if let Ok(meta) = fs::metadata(path) {
                key.push_str(&format!("|{}|{:?}", meta.len(), meta.modified().ok()));
            }
        }
        append_file(&mut key, source);
        let audio = self.audio.get(source).and_then(|a|a.snapshot());
        key.push_str(&format!("{audio:?}"));
        for path in audio.iter().flatten().filter_map(|row|row.file.as_ref()) {
            append_file(&mut key,path);
        }
        if let Some(editor) = self.edits.get(source) {
            key.push_str(&format!("|{:?}{:?}",editor.cuts,editor.studio.fx));
            for path in &editor.studio.fx.join { append_file(&mut key,path); }
        }
        if let Some(track)=self.tracks.get(source) {
            use std::hash::{Hash,Hasher};
            let mut h=std::collections::hash_map::DefaultHasher::new();
            for t in track {t.text.hash(&mut h);t.ass.hash(&mut h);}
            key.push_str(&format!("|{}:{}",track.len(),h.finish()));
        }
        if preset.intro_enabled { append_file(&mut key, Path::new(&preset.intro_path)); }
        if preset.outro_enabled { append_file(&mut key, Path::new(&preset.outro_path)); }
        for wm in &preset.watermarks { append_file(&mut key, Path::new(&wm.font_path)); }
        Some(key)
    }

    fn poll_estimate(&mut self) {
        let active = self.preset.needs_encoder() && self.tab == MainTab::Convert && (!self.auto.open || self.preset.auto_cq) && self.ready() && self.preview_picker.is_none();
        if !active && self.estimate_request.is_none(){self.estimate_pending=None;return;}
        if active && self.estimate_checked.is_some_and(|t|t.elapsed().as_millis()<90){return;}
        self.estimate_checked=active.then(std::time::Instant::now);
        let key=if active{self.estimate_key()}else{None};
        if self.estimate_result.as_ref().is_some_and(|(k,_)|Some(k)!=key.as_ref()){self.estimate_result=None;}
        if let Some(request) = &self.estimate_request {
            if !active || key.as_ref() != Some(&request.key) {
                request.cancel.store(true, Ordering::Relaxed);
            }
        }
        let completed = self.estimate_request.as_ref().and_then(|request| match request.rx.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(crate::settings::text("Поток оценки завершился").into())),
            Err(mpsc::TryRecvError::Empty) => None,
        });
        if let Some(result) = completed {
            if let Some(request) = self.estimate_request.take() {
                let _ = request.join.join();
                if !request.cancel.load(Ordering::Relaxed) && key.as_ref() == Some(&request.key) {
                    if let Ok(value) = &result {
                        if self.recent_sizes.len() >= 32 { self.recent_sizes.pop_front(); }
                        self.recent_sizes.push_back((request.key.clone(), value.clone()));
                    }
                    self.estimate_result = Some((request.key, result));
                }
            }
        }
        let Some(key) = key.filter(|_| active) else { self.estimate_pending = None; return; };
        if self.estimate_result.as_ref().is_some_and(|(k, _)| k == &key) { return; }
        if let Some((_,value)) = self.recent_sizes.iter().rev().find(|(k,_)| k==&key) {
            self.estimate_result = Some((key,Ok(value.clone())));
            self.estimate_pending = None;
            return;
        }
        if self.estimate_pending.as_ref().is_none_or(|(k, _)| k != &key) {
            self.estimate_pending = Some((key.clone(), std::time::Instant::now()));
        }
        if self.estimate_request.is_some()
            || self.estimate_pending.as_ref().is_some_and(|(_, since)| since.elapsed() < std::time::Duration::from_millis(250)) { return; }
        let ffmpeg = media::engine(&self.preset);
        let ffprobe = find_ffprobe(ffmpeg.as_deref());
        let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg, ffprobe) else {
            self.estimate_result = Some((key, Err(crate::settings::text("Комплект FFmpeg не найден").into())));
            return;
        };
        let source = self.input_paths[self.active].clone();
        let mut preset = self.preset.clone();
        self.attach_tracks(&source,&mut preset);preset.audio_plan=self.audio.get(&source).and_then(|a|a.snapshot());
        preset.cuts=self.edits.get(&source).map(|e|e.cuts.clone()).unwrap_or_default();
        if let Some(e)=self.edits.get(&source){preset.fx=e.studio.fx.clone();}
        if !preset.cuts.is_empty()||preset.fx!=Default::default(){preset.delete_source_after=false;}
        if !preset.fx.join.is_empty(){preset.mass_compression=false;}
        preset.prepare_animation();
        let cancel = Arc::new(AtomicBool::new(false));
        let thread_cancel = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let calculate = if self.detailed_size {media::estimate_output_size} else {media::preview_size};
        let join = thread::spawn(move || {
            let result = calculate(&ffmpeg, &ffprobe, &source, &preset, &thread_cancel)
                .map_err(|e| format!("{e:#}"));
            let _ = tx.send(result);
        });
        self.estimate_request = Some(EstimateRequest { key, rx, cancel, join });
    }

    fn estimated_size_text(&self) -> String {
        if self.input_paths.is_empty() { return crate::settings::text("Примерный размер: добавьте видео").into(); };
        if let Some((_, result)) = self.estimate_result.as_ref() {
            match result {
                Ok(value) => crate::local_format!("Выбранное видео: {} × {} · около {} (исходник {}) · проба {:.0} из {:.0} сек","{nwb_part0} {} × {} {nwb_part4} {} {nwb_part6} {}{nwb_part8} {:.0} {nwb_part10} {:.0} s",[nwb_part0="Selected video:",nwb_part4="· about",nwb_part6="(source",nwb_part8=") · sampled",nwb_part10="of"],
                    value.width, value.height, media::size_text(value.bytes), media::size_text(value.original_bytes),
                    value.sample_seconds, value.total_seconds),
                Err(error) => crate::local_format!("Оценка размера не удалась: {}","{nwb_part0} {}",[nwb_part0="Size estimate failed:"], error.lines().next().unwrap_or(crate::settings::text("неизвестная ошибка"))),
            }
        } else if self.worker.is_some() || self.preview_picker.is_some() {
            crate::settings::text("Оценка размера приостановлена").into()
        } else {
            crate::settings::text("Примерный размер: пробное кодирование…").into()
        }
    }

    fn open_add_watermark(&mut self) { self.watermark_editor = Some(WatermarkEditor { value: Watermark::default(), index: None }); }
    fn open_edit_watermark(&mut self, index: usize) {
        if let Some(value) = self.preset.watermarks.get(index).cloned() {
            self.selected_watermark = Some(index);
            self.watermark_editor = Some(WatermarkEditor { value, index: Some(index) });
        }
    }

    fn draw_top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("NWB").strong().size(19.).color(crate::palette::current().accent));
            ui.label(RichText::new("VIDEO").strong().size(19.).color(crate::palette::ink()));
            ui.separator();
            self.project_menu(ui);
            ui.label(RichText::new(crate::settings::text("Пресет:")).strong());
            let mut selected = self.current_preset;
            egui::ComboBox::from_id_salt("preset_selector")
                .selected_text(self.presets.get(self.current_preset).map(|p| crate::settings::text(p.name.as_str())).unwrap_or(crate::settings::pick("Из проекта","From project")))
                .width(160.0)
                .show_ui(ui, |ui| {
                    for (i, preset) in self.presets.iter().enumerate() {
                        ui.selectable_value(&mut selected, i, crate::settings::text(&preset.name));
                    }
                });
            if selected != self.current_preset { self.change_preset(selected); }
            if ui.add_enabled(self.current_preset<self.presets.len(),egui::Button::new(crate::settings::text("Сохранить"))).clicked() { self.save_current_preset(); }
            if ui.button(crate::settings::text("Сохранить как…")).clicked() { self.new_preset_dialog = Some(String::new()); self.preset_name_error.clear(); }
            if ui.add_enabled(self.current_preset<self.presets.len(),egui::Button::new(crate::settings::text("Удалить"))).clicked() { self.delete_preset_confirmation = true; }
        });
        // Keep the four main actions on their own row so preset controls do
        // not squeeze them off the toolbar, even at the minimum window width.
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if ui.add(action_button(&self.toolbar_icons.add_video, crate::settings::text("Добавить видео"))).clicked() {
                self.add_files_dialog();
            }
            if ui.add(action_button(&self.toolbar_icons.folder,crate::settings::text("Добавить папку"))).clicked() && let Some(p)=FileDialog::new().pick_folder(){self.add_input_paths(vec![p]);}
            if ui.add_enabled(self.preview_picker.is_none() && self.scans.is_empty() && (self.ready() || (self.preset.copy_video && self.worker.is_none())), action_button(&self.toolbar_icons.add_queue, crate::settings::text("Добавить в очередь"))).clicked() {
                self.begin_queue_batch();
            }
            if ui.add_enabled(self.worker.is_none() && !self.auto.busy() && !self.compare.busy() && self.scans.is_empty() && self.preview_picker.is_none() && (!self.preset.needs_encoder() || !self.queue.is_empty() || (!self.depth.busy() && (!self.hardware.busy() || self.depth.allows(&self.hardware,&self.preset.codec)))), action_button(&self.toolbar_icons.start_queue, crate::settings::text("Начать обработку")).fill(crate::palette::current().primary)).clicked() {
                self.start_queue();
            }
            if ui.add_enabled(self.worker.is_some(), action_button(&self.toolbar_icons.stop_queue, crate::settings::text("Остановить")).fill(Color32::from_rgb(144,54,70))).clicked() {
                self.stop_queue();
            }
            if let Some(worker)=&self.worker{
                let pending=worker.finish_current.load(Ordering::Acquire);
                if ui.selectable_label(pending,crate::settings::pick("Остановить после файла","Stop after this file")).clicked(){
                    worker.finish_current.store(!pending,Ordering::Release);
                }
            }
        });
    }

    fn quality_panel(&mut self,ui:&mut egui::Ui){
        let Some(path)=self.input_paths.get(self.active).cloned() else{return};
        if !self.preset.auto_cq && !self.auto.open { return; }
        let sig=crate::quality::signature(&path,&self.preset);
        if self.preset.auto_cq && self.auto.attempted!=sig {
            self.auto.close();
            if let Some(&cq)=self.auto.matched.get(&sig){
                self.preset.cq=cq;
                self.invalidate_estimate();
                self.auto.status=self.auto.warnings.get(&sig).cloned().unwrap_or_default();
                self.auto.open=!self.auto.status.is_empty();
                self.auto.attempted=sig;
                return;
            }
            if !self.ready() || self.preview_picker.is_some(){return;}
            // Let poll_estimate reap the cancelled child without blocking the UI.
            self.invalidate_estimate();
            if self.estimate_request.is_some() { return; }
            self.auto.attempted=sig.clone();
            self.auto.quick(self.preset.quality_mode);
        }
        if !self.auto.open{return;}
        if self.preset.auto_cq && !self.auto.busy() && self.auto.matched.contains_key(&sig) {
            if let Some(msg)=self.auto.warnings.get(&sig) { ui.colored_label(crate::palette::warning(),msg); }
            else if !self.auto.status.is_empty() { ui.label(&self.auto.status); }
            return;
        }
        let mut p=self.preset.clone();
        self.attach_tracks(&path,&mut p);
        p.audio_plan=self.audio.get(&path).and_then(|a|a.snapshot());
        if let Some(e)=self.edits.get(&path){p.cuts=e.cuts.clone();p.fx=e.studio.fx.clone();}
        let ready=self.ready();
        p.prepare_animation();
        if let Some(choice)=self.auto.ui(ui,&path,&p,ready){
            self.preset.cq=choice.cq;self.preset.resolution_mode=choice.resolution_mode;
            self.invalidate_estimate();
            if p.auto_cq{
                self.auto.matched.insert(sig,choice.cq);
            }
        }else if p.auto_cq && !self.auto.busy() && ready && !self.auto.matched.contains_key(&sig){
            self.preset.auto_cq=false;
            self.auto.close();
            self.status=if self.auto.status.is_empty(){crate::settings::text("Цель не достигнута").into()}else{self.auto.status.clone()};
        }
    }

    fn draw_convert_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            crate::interface::card(ui).show(ui,|ui| {
                if ui.add_enabled(!self.preset.output_format.animation(),egui::Checkbox::new(&mut self.preset.copy_video, RichText::new(crate::settings::pick("Копировать видео","Copy video")).strong().color(crate::palette::ink()))).changed() {
                    self.invalidate_estimate();
                    if self.preset.copy_video {
                        if !self.incompatible_subs() {self.preset.subtitles.soft=true;}
                    }
                }
                if self.preset.copy_video {
                    ui.checkbox(&mut self.preset.smart,"Smart Rendering");
                    ui.label(crate::settings::pick("Использовать в случае, если что-то не получается","Use if something isn’t working"));
                    ui.checkbox(&mut self.preset.copy_source_params,crate::settings::pick("Сохранить метаданные и главы","Keep metadata and chapters"));
                    if !self.preset.subtitles.soft && self.input_paths.iter().any(|p| self.tracks.contains_key(p)) {
                        ui.colored_label(crate::palette::warning(), Preset::copy_error());
                    }
                }
                ui.separator();
                ui.heading(crate::settings::text("Исходные видео"));
                if self.input_paths.is_empty() {
                    if crate::interface::import_area(ui,self.settings.reduce_motion){self.add_files_dialog();}
                } else {
                    ui.horizontal_wrapped(|ui|{
                        ui.colored_label(crate::palette::current().accent,format!("{}  {}",crate::settings::pick("Файлов","Files"),self.input_paths.len()));
                        ui.weak(crate::settings::text("Перетащите сюда видео или папки с видео."));
                    });
                }
                let mut remove_input=None;
                egui::ScrollArea::vertical().max_height(130.0).show_rows(ui,ui.spacing().interact_size.y.max(ui.text_style_height(&egui::TextStyle::Button)+2.*ui.spacing().button_padding.y),self.input_paths.len(),|ui,range| {
                    for index in range {
                        let path=self.input_paths[index].clone();
                        let selected = self.input_selected.contains(&path);
                        let label = path.file_name().unwrap_or_default().to_string_lossy().to_string();
                        let title=if index==self.active{RichText::new(label).strong().color(crate::palette::current().accent)}else{RichText::new(label)};
                        let response=ui.horizontal(|ui|{
                            let (_,rect)=ui.allocate_space(Vec2::splat(25.));
                            if crate::interface::remove_icon(ui,rect,ui.scope_id().with(("remove-input",&path)),self.preview_picker.is_none()){remove_input=Some(path.clone());}
                            ui.add(egui::Button::selectable(selected,title).truncate()).on_hover_text(path.display().to_string())
                        }).inner;
                        let mut play=response.double_clicked_by(egui::PointerButton::Primary);
                        let mut reveal=None;
                        response.context_menu(|ui|{
                            if ui.button(crate::settings::text("Показать исходный файл")).clicked(){
                                reveal=Some(&path); ui.close();
                            }
                            let outputs:Vec<_>=self.queue.iter().rev()
                                .filter(|t|t.source==path).filter_map(|t|t.output.as_ref()).collect();
                            let label=crate::settings::text("Показать итоговый файл");
                            if outputs.len()>1 {
                                ui.menu_button(label,|ui|{
                                    for out in outputs {
                                        if ui.button(out.display().to_string()).clicked(){
                                            reveal=Some(out); ui.close();
                                        }
                                    }
                                });
                            } else if ui.add_enabled(!outputs.is_empty(),egui::Button::new(label)).clicked(){
                                reveal=outputs.first().copied(); ui.close();
                            }
                            if ui.button(crate::settings::text("Воспроизвести")).clicked(){
                                play=true; ui.close();
                            }
                        });
                        if play { reveal=Some(&path); }
                        if let Some(file)=reveal && let Err(e)=crate::batch::shell(file,play){
                            self.status=e.to_string();
                        }
                        if response.clicked() {
                            self.activate(index);
                            if ui.input(|i| i.modifiers.ctrl) {
                                if selected { self.input_selected.remove(&path); } else { self.input_selected.insert(path.clone()); }
                            } else {
                                self.input_selected.clear(); self.input_selected.insert(path.clone());
                            }
                        }
                    }

                });
                if let Some(path)=remove_input{
                    let mut selected=std::mem::take(&mut self.input_selected);
                    selected.remove(&path);
                    self.input_selected.insert(path);
                    self.remove_selected_inputs();
                    self.input_selected=selected;
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button(crate::settings::text("Убрать выбранное")).clicked() { self.remove_selected_inputs(); }
                    if ui.button(crate::settings::text("Очистить список")).clicked() {
                        self.audio.clear();self.active=0;self.audio_player=Default::default();self.player=Default::default();self.edits.clear(); self.tracks.clear();self.frames.clear();self.preset.preview_frame_index=0;self.preset.preview_enabled=false; self.softsubs.clear();  self.roots.clear();self.scans.clear();self.input_paths.clear();self.depth_refresh=true;self.sidecars=Default::default(); self.input_selected.clear(); self.estimate_cache.clear(); self.invalidate_estimate();
                    }
                });
            });

            crate::interface::card(ui).show(ui,|ui| {
                let width = ui.available_width();
                let screen = (width * 0.41).clamp(340.0, 720.0);
                let scale=crate::settings::font_scale(ui);
                let left=width-screen-ui.spacing().item_spacing.x;
                let stacked=left<460.*scale;
                let screen=if stacked{width.min(720.)}else{screen};
                let controls=if stacked {width}else{left};
                let layout=if stacked {egui::Layout::top_down(egui::Align::Min)}else{egui::Layout::left_to_right(egui::Align::Min)};
                ui.with_layout(layout,|ui| {
                ui.vertical(|ui| {
                ui.set_width(controls);
                ui.heading(RichText::new(crate::settings::text("Видео")).color(crate::palette::ink()));
                self.format_picker(ui);
                let animated=self.preset.output_format.animation();
                let gif=self.preset.output_format==OutputFormat::Gif;
                if self.preset.copy_video {
                    ui.heading(format!("{} · {}",crate::settings::pick("Исходный видеопоток","Original video stream"),self.preset.output_format.label()));
                    self.folder_controls(ui);
                    ui.label(crate::settings::pick("Кодек, разрешение и частота кадров сохраняются.","Codec, resolution and frame rate are preserved."));
                } else {
                egui::Grid::new(("video_settings_grid",scale.to_bits(),stacked,gif)).max_col_width((controls - 174.*scale - 28.).max(260.)).num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                    if !gif {
                    ui.colored_label(crate::palette::ink(), crate::settings::text("Кодек"));
                    let mut title=crate::hardware::label(&self.preset.codec);
                    if self.depth.busy() || (self.hardware.busy() && !self.depth.allows(&self.hardware,&self.preset.codec)){title.push_str(" …")}else if !self.depth.allows(&self.hardware,&self.preset.codec){title.push_str(" ×")}
                    ui.vertical(|ui|{
                    ui.horizontal_wrapped(|ui|{
                        let width=((ui.available_width()-2.*ui.spacing().item_spacing.x)/3.).max(112.);
                        for (mode,label) in [crate::settings::text("Качество"),crate::settings::text("Оптимальный"),crate::settings::text("Экономичный")].into_iter().enumerate(){
                            let active=self.preset.auto_cq && self.preset.quality_mode==mode;
                            if ui.add_enabled(!animated || mode!=0,egui::Button::new(label).min_size(egui::vec2(width,34.)).selected(active)).clicked(){
                                self.auto.close();
                                self.preset.auto_cq=true;
                                self.preset.quality_mode=mode;
                            }
                        }
                    });
                    let mut below=false;
                    ui.horizontal(|ui|{egui::ComboBox::from_id_salt("codec").selected_text(title).show_ui(ui,|ui|{
                        for c in crate::hardware::CODECS{
                            if !self.preset.allows_codec(c) || (crate::hardware::experimental(c) && !self.settings.experimental){continue;}
                            ui.add_enabled_ui(self.depth.allows(&self.hardware,c),|ui|{ui.selectable_value(&mut self.preset.codec,c.into(),crate::hardware::label(c));});
                        }
                        if ui.button(crate::settings::text("Проверка оборудования")).clicked(){self.hardware.report=true;}
                    });
                        below=ui.available_width()<crate::cq::label_width(ui,&self.preset)+18.;
                        if !below {ui.add_space(16.);crate::cq::label(ui,&self.preset);}
                    });
                    if below {crate::cq::label(ui,&self.preset);}
                    }); ui.end_row();

                    ui.colored_label(crate::palette::ink(), crate::settings::text("Качество"));
                    ui.vertical(|ui| {
                        let before=self.preset.cq;
                        crate::cq::control(ui,&mut self.preset,false);
                        if self.preset.cq!=before {self.preset.auto_cq=false;self.auto.close();}
                        ui.horizontal_wrapped(|ui|{
                            if ui.add_enabled(!self.input_paths.is_empty(), egui::Button::new(crate::settings::text("Пересчитать"))).clicked() {
                                self.recent_sizes.clear();
                                if self.preset.auto_cq && let Some(path)=self.input_paths.get(self.active){
                                    crate::quality::reset_scores();
                                    self.auto.warnings.remove(&crate::quality::signature(path,&self.preset));
                                    self.auto.matched.remove(&crate::quality::signature(path,&self.preset));
                                    self.auto.close();
                                }
                                self.invalidate_estimate();
                            }
                            if ui.checkbox(&mut self.detailed_size, crate::settings::pick(
                                "Подробная оценка размера","Detailed size estimate")).changed() {
                                self.invalidate_estimate();
                            }
                        });
                        self.quality_panel(ui);
                        ui.weak(self.estimated_size_text());
                        if let Some((_,Ok(v)))=&self.estimate_result && v.original_bytes>0{
                            let saved=(1.-v.bytes as f64/v.original_bytes as f64)*100.;
                            let color=if saved<0.{crate::palette::warning()}else{crate::palette::current().accent};
                            let label=if saved<0.{crate::settings::pick("Прирост размера","Estimated size increase")}else{crate::settings::pick("Примерная экономия","Estimated savings")};
                            ui.colored_label(color,format!("{label}  {:.1}%",saved.abs()));
                        }
                    }); ui.end_row();

                    ui.colored_label(crate::palette::ink(), crate::settings::text("Сложность / preset"));
                    ui.horizontal_wrapped(|ui|{
                    egui::ComboBox::from_id_salt("nvenc_preset").selected_text(format!("{} — {}", self.preset.nvenc_preset, nvenc_speed_label(&self.preset.nvenc_preset))).show_ui(ui, |ui| {
                        for n in 1..=7 { let key = format!("p{n}"); ui.selectable_value(&mut self.preset.nvenc_preset, key.clone(), format!("{key} — {}", nvenc_speed_label(&key))); }
                    });
                    let c=&self.preset.codec;
                    let supported=!crate::hardware::extras(c).is_empty();
                    ui.add_enabled_ui(supported,|ui|{
                        ui.checkbox(&mut self.preset.improve,crate::settings::pick("Улучшить сжатие","Improve compression"))
                            .on_hover_text(if supported {crate::hardware::extras(c).join(" ")}else{crate::settings::pick("Недоступно для этого кодировщика","Unavailable for this encoder").to_string()});
                    });
                    }); ui.end_row();
                    }
                    ui.colored_label(crate::palette::ink(),crate::settings::text("Папка результата"));
                    self.folder_controls(ui);
                    ui.end_row();
                    let (side,rate)=self.depth.limit;
                    let side=if animated {side.min(720)}else{side};
                    let rate=if gif {rate.min(50.)}else{rate};
                    if !gif {
                        ui.colored_label(crate::palette::ink(), crate::settings::text("Параметры источника"));
                        let label = if animated {crate::settings::pick("Сохранить цвет и 10 бит","Preserve color and 10-bit depth")}
                            else {crate::settings::pick("Сохранить метаданные (цвет / 10-bit / главы)","Preserve metadata (color / 10-bit / chapters)")};
                        if ui.checkbox(&mut self.preset.copy_source_params,label).changed(){self.depth.preserve=self.preset.copy_source_params;}
                        ui.end_row();
                    }
                    ui.colored_label(crate::palette::ink(), crate::settings::text("Разрешение"));
                    let source_label=if animated {crate::settings::pick("Как в исходнике","Same as source")}else{crate::settings::text("Как в источнике")};
                    let selected=if self.preset.resolution_mode=="source" {source_label}else{resolution_label(&self.preset.resolution_mode)};
                    egui::ComboBox::from_id_salt("resolution").selected_text(selected).show_ui(ui, |ui| {
                        for (key, label) in [("source", source_label), ("2160p", "2160p (4K)"), ("1440p", "1440p (2K)"), ("1080p", "1080p (Full HD)"), ("720p", "720p (HD)"), ("576p","576p"), ("480p","480p"), ("360p","360p"), ("custom", crate::settings::text("Пользовательское"))] {
                            if animated && matches!(key,"2160p"|"1440p"|"1080p") {continue;}
                            let enabled=key=="source" || side>=key.trim_end_matches('p').parse::<u32>().unwrap_or(2);
                            if ui.add_enabled_ui(enabled,|ui|ui.selectable_value(&mut self.preset.resolution_mode, key.into(), label)).inner.changed() && key=="custom" {
                                let v=self.preset.width.min(self.preset.height).min(side);
                                self.preset.width=v;self.preset.height=v;
                            }
                        }
                    }); ui.end_row();
                    if self.preset.resolution_mode=="custom" {
                    ui.colored_label(crate::palette::ink(), crate::settings::text("Разрешение"));
                    ui.horizontal_wrapped(|ui| {
                        // Read the shorter side of old custom presets. Keep
                        // the original JSON fields for backwards compatibility.
                        let mut short_side = self.preset.width.min(self.preset.height);
                        if ui.add_enabled(self.preset.resolution_mode == "custom",
                            egui::DragValue::new(&mut short_side).range(2..=side.max(2)).clamp_existing_to_range(false).suffix(" px")).changed()
                        {
                            self.preset.width = short_side;
                            self.preset.height = short_side;
                        }
                    }); ui.end_row();
                    }
                    ui.colored_label(crate::palette::ink(), "FPS");
                    egui::ComboBox::from_id_salt("fps_mode").selected_text(fps_label(&self.preset.fps_mode)).show_ui(ui, |ui| {
                        for (key, label) in [("source", crate::settings::text("Как в источнике")), ("23.976", "23.976"), ("24", "24"), ("25", "25"), ("30", "30"), ("50", "50"), ("59.94", "59.94"), ("60", "60"), ("120", "120"), ("custom", crate::settings::text("Пользовательское"))] {
                            let enabled=key=="source" || rate+0.0001>=media::effective_fps(rate,key.parse::<f64>().unwrap_or(1.));
                            if ui.add_enabled_ui(enabled,|ui|ui.selectable_value(&mut self.preset.fps_mode, key.into(), label)).inner.changed() && key=="custom" {
                                self.preset.fps=self.preset.fps.min(rate);
                            }
                        }
                    }); ui.end_row();
                    if !gif || self.preset.fps_mode=="custom" {
                    ui.colored_label(crate::palette::ink(), crate::settings::text("Свой FPS"));
                    ui.add_enabled(self.preset.fps_mode == "custom", egui::DragValue::new(&mut self.preset.fps).range(1.0..=rate.max(1.)).clamp_existing_to_range(false).speed(0.1).max_decimals(3)); ui.end_row();
                    }
                    if self.preset.fps_mode!="source" && self.preset.fps_mode!="custom" {
                        self.preset.fps=self.preset.fps_mode.parse().unwrap_or(30.);
                    }
                });
                }
                });
                ui.vertical(|ui| {
                    ui.set_width(screen);
                    self.player.show(ui, self.input_paths.get(self.active), screen);
                    self.output_plan(ui);
                });
                });
            });

            if !self.preset.output_format.animation() {
            crate::interface::card(ui).show(ui,|ui| {
                ui.heading(RichText::new(crate::settings::text("Аудио")).color(crate::palette::ink()));
                if self.preset.copy_video {ui.weak(crate::settings::pick("Внешние и обработанные дорожки сохраняются в AAC.","External and processed tracks are encoded as AAC."));}
                ui.horizontal_wrapped(|ui| {
                    ui.label(crate::settings::text("Режим"));
                    egui::ComboBox::from_id_salt("audio_mode").selected_text(if self.preset.audio_mode == "aac" { crate::settings::text("Сжать в AAC (все дорожки)") } else { crate::settings::text("Копировать без перекодирования (все дорожки)") }).show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.preset.audio_mode, "copy".into(), crate::settings::text("Копировать без перекодирования (все дорожки)"));
                        ui.selectable_value(&mut self.preset.audio_mode, "aac".into(), crate::settings::text("Сжать в AAC (все дорожки)"));
                    });
                    ui.add_enabled_ui(self.preset.audio_mode == "aac", |ui| {
                        ui.label(crate::settings::text("Битрейт AAC"));
                        egui::ComboBox::from_id_salt("audio_bitrate").selected_text(&self.preset.audio_bitrate).show_ui(ui, |ui| {
                            for rate in ["96k", "128k", "160k", "192k", "256k", "320k"] { ui.selectable_value(&mut self.preset.audio_bitrate, rate.into(), rate); }
                        });
                    });
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(crate::settings::text("Громкость итоговых дорожек"));
                    ui.add(egui::Slider::new(&mut self.preset.audio_volume_db, -20.0..=20.0).step_by(1.0).show_value(false));
                    ui.label(crate::local_format!("{}{:.0} дБ","{}{:.0} dB", if self.preset.audio_volume_db > 0.0 { "+" } else { "" }, self.preset.audio_volume_db));
                });
            });

            }
            if !self.preset.copy_video {
            crate::interface::card(ui).show(ui,|ui| {
                ui.heading(RichText::new(crate::settings::text("Общий таймлайн")).color(crate::palette::ink()));
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut self.preset.preview_enabled, crate::settings::text("Добавить статичный кадр-превью в начало ролика"));
                    if ui.add_enabled(!self.input_paths.is_empty(), egui::Button::new(crate::settings::text("Выбрать кадр из 30…"))).clicked() { self.open_primary_preview(); }
                    ui.weak(if self.preset.preview_enabled { crate::local_format!("Выбран кадр №{} (из 30)","{nwb_part0} {} {nwb_part2}",[nwb_part0="Frame",nwb_part2="of 30"], self.preset.preview_frame_index + 1) } else { crate::settings::text("Кадр не выбран").into() });
                });
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut self.preset.intro_enabled, crate::settings::text("Добавить видео перед началом основного ролика"));
                    ui.add_enabled(self.preset.intro_enabled, egui::TextEdit::singleline(&mut self.preset.intro_path).desired_width(330.0));
                    if ui.add_enabled(self.preset.intro_enabled, egui::Button::new(crate::settings::text("Обзор…"))).clicked() { self.choose_timeline_file(true); }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut self.preset.outro_enabled, crate::settings::text("Добавить видео после конца основного ролика"));
                    ui.add_enabled(self.preset.outro_enabled, egui::TextEdit::singleline(&mut self.preset.outro_path).desired_width(330.0));
                    if ui.add_enabled(self.preset.outro_enabled, egui::Button::new(crate::settings::text("Обзор…"))).clicked() { self.choose_timeline_file(false); }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.add_enabled(self.preset.outro_enabled, egui::Checkbox::new(&mut self.preset.outro_min_duration_enabled, crate::settings::text("Только если основной ролик длиннее")));
                    ui.add_enabled(self.preset.outro_enabled && self.preset.outro_min_duration_enabled,
                        egui::DragValue::new(&mut self.preset.outro_min_duration_minutes).range(0.0..=100_000.0).speed(0.1).max_decimals(2).suffix(crate::settings::text(" мин")));
                });
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(crate::settings::text("Водяные знаки")).strong());
                    if ui.button(crate::settings::text("Добавить водяной знак")).clicked() { self.open_add_watermark(); }
                    if ui.add_enabled(self.selected_watermark.is_some_and(|i| i < self.preset.watermarks.len()), egui::Button::new(crate::settings::text("Изменить"))).clicked() {
                        if let Some(index) = self.selected_watermark { self.open_edit_watermark(index); }
                    }
                    if ui.add_enabled(self.selected_watermark.is_some_and(|i| i < self.preset.watermarks.len()), egui::Button::new(crate::settings::text("Удалить"))).clicked() {
                        if let Some(index) = self.selected_watermark.take() {
                            if index < self.preset.watermarks.len() { self.preset.watermarks.remove(index); }
                            self.selected_watermark = None;
                        }
                    }
                });
                for (i, wm) in self.preset.watermarks.iter().enumerate() {
                    ui.horizontal_wrapped(|ui| {
                        let label = crate::local_format!("{}  ·  {}%  ·  {:.1} сек","{}  ·  {}%  ·  {:.1} s", wm.text.replace('\n', " "), wm.opacity, wm.duration);
                        if ui.selectable_label(self.selected_watermark == Some(i), label).clicked() { self.selected_watermark = Some(i); }
                        ui.weak(watermark_position_label(&wm.position));
                    });
                }
                if self.preset.watermarks.is_empty() { ui.weak(crate::settings::text("Нет водяных знаков")); }
            });

            }
            crate::interface::card(ui).show(ui,|ui| {
                ui.heading(RichText::new(crate::settings::text("Файлы и сохранение")).color(crate::palette::ink()));
                ui.checkbox(&mut self.preset.save_file_dates, crate::settings::text("Сохранять даты создания и изменения исходного файла"));
                if self.preset.needs_encoder() && !self.preset.output_format.animation() {ui.checkbox(&mut self.preset.delete_source_after, crate::settings::text("Удалить исходное видео после успешного кодирования"));
                }
                self.preset.batch.ui(ui);
                if self.preset.needs_encoder() && !self.preset.output_format.animation() {
                ui.checkbox(&mut self.preset.mass_compression, crate::settings::text("Режим массового сжатия"))
                    .on_hover_text(crate::settings::text("Пробная оценка перед кодированием. Результат сохраняется только если фактически меньше оригинала."));
                ui.colored_label(crate::palette::current().muted, crate::settings::text("Хорошо помогает при сжатии огромного числа файлов – если итоговый файл будет весить больше оригинала, то сжатие не будет происходить"));
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label(crate::settings::text("Имя файла"));
                    ui.label(crate::settings::text("Префикс")); filename_field(ui,"prefix",&mut self.preset.prefix);
                    ui.label(crate::settings::text("Суффикс")); filename_field(ui,"suffix",&mut self.preset.suffix);
                });

            });
        });
    }

    fn draw_subtitles(&mut self, ui:&mut egui::Ui) {
        let Some(current)=self.input_paths.get(self.active).cloned() else{
            self.player.pause();
            ui.label(crate::settings::text("Добавьте видео, затем выберите для него файл ASS или SRT."));
            return;
        };
        ui.horizontal_wrapped(|ui|{
            if ui.button(crate::settings::text("Импорт ASS / SRT")).clicked() && let Some(files)=FileDialog::new().add_filter(crate::settings::text("Субтитры"),&["ass","srt"]).pick_files(){
                for file in files { self.import_track(&current,&file); }
            }
            self.find_sidecars(ui);
            if self.tracks.contains_key(&current) && ui.button(crate::settings::text("Убрать субтитры")).clicked(){
                self.tracks.remove(&current);
                self.invalidate_estimate();
            }
        });
        let track=self.tracks.get(&current).and_then(|v|v.first()).cloned();
        if let Some(t)=&track {ui.label(crate::local_format!("{}   ·   Реплик {}   ·   Привязано файлов {} из {}","{}   {nwb_part2} {}   {nwb_part4} {} {nwb_part6} {}",[nwb_part2="·   Cues:",nwb_part4="·   Linked files:",nwb_part6="of"],t.name,t.count,self.tracks.len(),self.input_paths.len()));}
        else { ui.weak(crate::settings::text("Субтитры не выбраны. Перетащите файл ASS или SRT в окно.")); }
        ui.separator();
        let width=(ui.available_width()-450.).clamp(340.,980.).min(((ui.available_height()-170.)*16./9.).max(340.));
        ui.horizontal_top(|ui|{
            ui.vertical(|ui|{
                ui.set_width(425.);
                egui::ScrollArea::vertical().id_salt("styles").show(ui,|ui|{
                    ui.heading(crate::settings::pick("Импортируемые субтитры","Imported subtitles"));
                    if let Some(rows)=self.tracks.get_mut(&current){
                        let mut remove=None;
                        let mut select=None;
                        for (i,t) in rows.iter().enumerate(){
                            ui.push_id(i,|ui|ui.horizontal(|ui|{
                                if ui.button("×").on_hover_text(crate::settings::pick("Убрать","Remove")).clicked(){remove=Some(i);}
                                if ui.selectable_label(i==0,format!("{} · {}",t.name,t.count)).clicked(){select=Some(i);}
                            }));
                        }
                        if let Some(i)=select{rows.swap(0,i);}
                        if let Some(i)=remove{rows.remove(i);}
                        if rows.is_empty(){self.tracks.remove(&current);}
                        if remove.is_some() || select.is_some(){self.invalidate_estimate();}
                    }
                    ui.weak(if self.preset.subtitles.soft && self.preset.output_format==OutputFormat::Mkv {
                        crate::settings::pick("Каждый файл станет отдельной дорожкой MKV.","Each file becomes a separate MKV track.")
                    }else if self.preset.subtitles.soft{
                        crate::settings::pick("Каждый файл станет отдельной дорожкой. Выберите строку для предпросмотра. Стили ASS могут измениться.","Each file becomes a separate track. Select a row to preview. ASS styles may change.")
                    }else{crate::settings::pick("Все дорожки будут вшиты одновременно. Реплики могут перекрываться.","All tracks will be burned in together. Cues can overlap.")});
                    ui.separator();
                    if let Some(t)=self.softsubs.entry(current.clone()).or_default().ui(ui,&current,track.as_deref(),self.player.cursor().0){
                        let rows=self.tracks.entry(current.clone()).or_default();
                        if rows.first().is_some_and(|old|old.name==t.name){rows[0]=t;}else{rows.insert(0,t);}
                        if self.preset.copy_video {self.preset.subtitles.soft=true;}
                        self.invalidate_estimate();
                    }
                    ui.separator();
                    ui.heading(crate::settings::text("Экспорт"));
                    let was_soft=self.preset.subtitles.soft;
                    self.caption_library.presets(ui,&mut self.preset.subtitles);
                    ui.separator();
                    if self.preset.copy_video && was_soft && !self.preset.subtitles.soft {
                        self.copy_warning=true;
                        self.preset.subtitles.soft=true;
                    }
                    self.preset.subtitles.ui(ui,track.as_ref().is_some_and(|t|t.ass),&mut self.caption_library,self.preset.copy_video,&mut self.copy_warning);
                    ui.separator();
                    ui.weak(crate::settings::text("Файл субтитров относится к выбранному видео. Режим и оформление общие для текущего набора. Время отсчитывается от начала основного видео."));
                });
            });
            ui.vertical(|ui|{
                ui.set_width(width);
                let overlay=self.tracks.get(&current).map(|rows|(if self.preset.subtitles.soft{rows[..1].to_vec()}else{rows.clone()},self.preset.subtitles.clone(),self.preset.resolution_mode.clone(),self.preset.width.min(self.preset.height)));
                self.player.show_track(ui,Some(&current),width,overlay);
            });
        });
    }

    fn import_track(&mut self,source:&Path,file:&Path) {
        match crate::subtitles::Track::load(file) {
            Ok(t)=>{
                self.status=crate::local_format!("Добавлены субтитры «{}»","{nwb_part0} {}",[nwb_part0="Subtitles added:"],t.name);
                let rows=self.tracks.entry(source.to_owned()).or_default();
                if !rows.contains(&t){rows.push(t);}
                if self.preset.copy_video {self.preset.subtitles.soft=true;}
                self.invalidate_estimate();
            }
            Err(e)=>self.status=crate::local_format!("Ошибка импорта субтитров. {e:#}","{nwb_part0} {e:#}",[nwb_part0="Subtitle import failed."]),
        }
    }

    fn draw_queue_tab(&mut self, ui: &mut egui::Ui) {
        self.queue_dashboard(ui);
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(self.worker.is_none(),egui::Button::new(crate::settings::text("Убрать выбранные из очереди"))).clicked() {
                self.dirty=true;
                self.queue.retain(|task| !self.queue_selected.contains(&task.id) || task.status == "Обработка");
                self.queue_selected.clear();
            }
            if ui.button(crate::settings::text("Очистить завершённые")).clicked() {
                self.dirty=true;
                self.queue.retain(|task| !matches!(task.status.as_str(),"Готово"|"Пропущено"));
                self.queue_selected.clear();
            }
            if ui.add_enabled(self.worker.is_none() && !self.queue.is_empty(),
                egui::Button::new(crate::settings::pick("Очистить всё","Clear all"))).clicked() {
                self.jobs.clear_all = true;
            }
            if ui.add_enabled(self.worker.is_none(),egui::Button::new(crate::settings::text("Повторить ошибки и остановленные"))).clicked(){
                for t in &mut self.queue{jobs::retry(t);}
                self.jobs.reset_search();
                self.queue_selected.clear();self.dirty=true;
            }
            ui.checkbox(&mut self.monitor.shutdown,crate::settings::text("Выключить ПК после успешного завершения"));
            ui.label(crate::local_format!("Заданий: {}","{nwb_part0} {}",[nwb_part0="Jobs:"], self.queue.len()));
        });
        ui.separator();
        let indices=self.jobs.matches(&self.queue);
        let mut remove=None;
        let (before,after)=indices.iter().filter_map(|&i|self.queue[i].sizes).fold((0u64,0u64),|(a,b),(x,y)|(a.saturating_add(x),b.saturating_add(y)));
        if before>0{
            ui.horizontal_wrapped(|ui|{
                ui.strong(crate::settings::pick("По показанным результатам","Visible results"));
                ui.label(format!("{} → {}",media::size_text(before),media::size_text(after)));
                ui.colored_label(if before>=after{crate::palette::current().accent}else{crate::palette::warning()},jobs::savings(before,after));
            });
        }
        let mut action=None;
        egui::ScrollArea::both().auto_shrink([false, false]).show_viewport(ui, |ui,viewport| {
            let scale=crate::settings::font_scale(ui);
            let row_h=(ui.text_style_height(&egui::TextStyle::Body)*2.+10.).max(42.);
            let widths = [82.*scale, 200., 114.*scale, 108.*scale, 144.*scale,248.*scale,(ui.available_width()-250.-696.*scale).max(260.*scale)];
            let total = widths.iter().sum::<f32>() + 6. * ui.spacing().item_spacing.x;
            ui.horizontal(|ui| {
                for (title,w) in ["№",crate::settings::text("Видео"),crate::settings::text("Пресет"),crate::settings::text("Статус"),crate::settings::text("Прогресс"),crate::settings::pick("Размер и экономия","Size and savings"),crate::settings::text("Результат / ошибка")].into_iter().zip(widths) {
                    ui.add_sized([w,26.*scale], egui::Label::new(RichText::new(title).strong()));
                }
            });
            let step=row_h+ui.spacing().item_spacing.y;
            let first=((viewport.min.y/step) as usize).saturating_sub(2).min(indices.len());
            let end=((viewport.max.y/step).ceil() as usize+2).min(indices.len());
            ui.set_min_width(total);
            ui.add_space(step*first as f32);
            for &index in &indices[first..end] {
                let task=&self.queue[index];
                let selected = self.queue_selected.contains(&task.id);
                let (_,rect)=ui.allocate_space(egui::vec2(total,row_h));
                let mut body=rect;
                body.min.x+=30.;
                let response=ui.interact(body,ui.scope_id().with(("queue-row",&task.id)),egui::Sense::click());
                if !ui.is_rect_visible(rect){continue}
                let fill = match (selected,response.hovered()) {
                    (true,true) => crate::palette::current().selected,
                    (true,false) => crate::palette::current().selected,
                    (_,true) => crate::palette::current().hover,
                    _ => egui::Color32::from_white_alpha(if index%2==0 {6} else {12}),
                };
                ui.painter().rect_filled(rect,4.,fill);
                let button=egui::Rect::from_center_size(rect.left_center()+Vec2::new(15.,0.),Vec2::splat(25.));
                if crate::interface::remove_icon(ui,button,ui.scope_id().with(("remove-job",&task.id)),self.worker.is_none() || task.is_finished()){remove=Some(index);}
                let hover=crate::interface::motion(ui,response.id.with("row"),if selected||response.hovered(){1.}else{0.},self.settings.reduce_motion);
                if hover>0. {
                    ui.painter().rect_filled(egui::Rect::from_center_size(rect.left_center()+Vec2::new(2.,0.),Vec2::new(3.,rect.height()*hover)),2.,crate::palette::current().accent);
                }
                if response.clicked() {
                    if !ui.input(|i| i.modifiers.ctrl) { self.queue_selected.clear(); }
                    if !self.queue_selected.insert(task.id.clone()) { self.queue_selected.remove(&task.id); }
                }
                let mut play=response.double_clicked_by(egui::PointerButton::Primary);
                let mut reveal=None;
                response.context_menu(|ui|{
                    use crate::settings::pick;
                    if self.worker.is_none() {
                        if jobs::pending(task) && ui.button(pick("Обработать первым","Process first")).clicked(){action=Some((index,true));ui.close();}
                        if jobs::failed(task) && ui.button(pick("Повторить задание","Retry job")).clicked(){action=Some((index,false));ui.close();}
                    }
                    if !task.result.is_empty() && ui.button(pick("Копировать результат или ошибку","Copy result or error")).clicked(){
                        ui.ctx().copy_text(task.result.clone());ui.close();
                    }
                    if ui.button(crate::settings::text("Показать исходный файл")).clicked(){reveal=Some(&task.source);ui.close();}
                    if ui.add_enabled(task.output.is_some(),egui::Button::new(crate::settings::text("Показать итоговый файл"))).clicked(){reveal=task.output.as_ref();ui.close();}
                    if ui.button(crate::settings::text("Воспроизвести")).clicked(){play=true;ui.close();}
                });
                if play{reveal=Some(task.output.as_ref().filter(|p|p.is_file()).unwrap_or(&task.source));}
                if let Some(path)=reveal && let Err(e)=crate::batch::shell(path,play){self.status=e.to_string();}
                let subs=task.preset.track.as_ref().map(|t|format!("\n{} · {}",t.name,if task.preset.subtitles.soft{"soft"}else{"hard"})).unwrap_or_default();
                let edits=if task.preset.cuts.is_empty(){String::new()}else{crate::local_format!("\nВырезов: {}","\n{nwb_part2} {}",[nwb_part2="Cuts:"],task.preset.cuts.len())};
                response.on_hover_text(format!("{}{subs}{edits}\n{}",task.source.display(),task.result));
                let progress = task.fps.map(|v| crate::local_format!("{}%  |  {v:.1} кадр/с","{}%  /  {v:.1} fps",task.progress))
                    .unwrap_or_else(|| format!("{}%", task.progress));
                let sizes=task.sizes.map(|(a,b)|format!("{} → {}\n{}",media::size_text(a),media::size_text(b),jobs::savings(a,b))).unwrap_or_else(||"—".into());
                let mut x = rect.left();
                for (i,(value,w)) in [(index+1).to_string(), task.source.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                        format!("{} · {}",task.preset.output_format.label(), if task.preset.copy_video {crate::settings::pick("Копирование","Copy")} else {crate::settings::text(&task.preset.name)}),crate::settings::text(&task.status).into(),progress,sizes,crate::settings::text(&task.result).into()].into_iter().zip(widths).enumerate() {
                    let cell = egui::Rect::from_min_size(egui::pos2(x,rect.top()),egui::vec2(w,row_h));
                    let painter = ui.painter().with_clip_rect(cell);
                    if i==4 {
                        let mut bar = cell.shrink(3.);
                        let fraction=(task.progress as f32/100.).clamp(0.,1.);
                        let displayed=crate::interface::motion(ui,egui::Id::unique(("task-progress",&task.id)),fraction,self.settings.reduce_motion);
                        bar.set_width(bar.width()*displayed);
                        painter.rect_filled(bar,5.,if crate::palette::ink()!=Color32::WHITE {crate::palette::current().selected} else if task.progress==100 {crate::palette::current().primary} else {crate::palette::current().selected});
                    }
                    painter.text(cell.left_center()+egui::vec2(if i==0{31.}else{6.},0.), egui::Align2::LEFT_CENTER,value,
                        egui::TextStyle::Body.resolve(ui.style()),ui.visuals().text_color());
                    x += w + ui.spacing().item_spacing.x;
                }
            }
            ui.add_space(step*(indices.len()-end) as f32);
            if indices.is_empty() && !self.queue.is_empty(){ui.weak(crate::settings::pick("Нет подходящих заданий","No matching jobs"));}
            if self.queue.is_empty() { ui.weak(crate::settings::text("Очередь пуста. Добавьте исходные видео и нажмите «Добавить в очередь».")); }
        });
        if let Some(index)=remove{
            let task=self.queue.remove(index);
            self.queue_selected.remove(&task.id);
            self.dirty=true;
        }else if let Some((index,first))=action {self.update_job(index,first);}
    }

    fn draw_new_preset_dialog(&mut self, ctx: &egui::Context) {
        if self.new_preset_dialog.is_none() { return; }
        let mut draft = self.new_preset_dialog.clone().unwrap_or_default();
        let mut close = false;
        let mut create = false;
        egui::Window::new(crate::settings::text("Новый пресет")).collapsible(false).resizable(true).vscroll(true).anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO).show(ctx, |ui| {
            ui.label(crate::settings::text("Название пресета:"));
            ui.text_edit_singleline(&mut draft);
            if !self.preset_name_error.is_empty() { ui.colored_label(crate::palette::warning(), &self.preset_name_error); }
            ui.horizontal(|ui| {
                if ui.button(crate::settings::text("Создать")).clicked() { create = true; }
                if ui.button(crate::settings::text("Отмена")).clicked() { close = true; }
            });
        });
        if create {
            let candidate = draft.trim().to_string();
            if candidate.is_empty() {
                self.preset_name_error = crate::settings::text("Введите название пресета.").into();
            } else if self.presets.iter().any(|p| p.name.eq_ignore_ascii_case(&candidate)) {
                self.preset_name_error = crate::settings::text("Пресет с таким названием уже существует.").into();
            } else {
                self.preset.name = candidate;
                self.presets.push(self.preset.clone());
                self.current_preset = self.presets.len() - 1;
                self.save_presets();
                close = true;
            }
        }
        if close { self.new_preset_dialog = None; }
        else { self.new_preset_dialog = Some(draft); }
    }

    fn draw_delete_preset_dialog(&mut self, ctx: &egui::Context) {
        if self.delete_preset_confirmation {
            let mut close = false;
            egui::Window::new(crate::settings::text("Удалить пресет")).collapsible(false).resizable(true).vscroll(true).anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO).show(ctx, |ui| {
                if self.presets.len() <= 1 { ui.label(crate::settings::text("Нельзя удалить последний пресет.")); }
                else { ui.label(crate::local_format!("Удалить пресет «{}»?","{nwb_part0}{}”?",[nwb_part0="Delete preset “"], self.preset.name)); }
                ui.horizontal(|ui| {
                    if ui.add_enabled(self.presets.len() > 1, egui::Button::new(crate::settings::text("Удалить"))).clicked() {
                        self.presets.remove(self.current_preset);
                        self.current_preset = self.current_preset.min(self.presets.len() - 1);
                        self.apply_preset(self.current_preset);
                        self.save_presets();
                        close = true;
                    }
                    if ui.button(crate::settings::text("Отмена")).clicked() { close = true; }
                });
            });
            if close { self.delete_preset_confirmation = false; }
        }
    }

    fn draw_watermark_editor(&mut self, ctx: &egui::Context) {
        let Some(mut editor) = self.watermark_editor.as_ref().map(|value| WatermarkEditor {
            value: value.value.clone(), index: value.index,
        }) else { return; };
        let mut close = false;
        let mut save_value: Option<(Watermark, Option<usize>)> = None;
        let mut validation_error = false;
        egui::Window::new(crate::settings::text("Параметры водяного знака")).collapsible(false).resizable(true).vscroll(true).default_width(540.0).show(ctx, |ui| {
            ui.label(crate::settings::text("Текст"));
            ui.add(egui::TextEdit::multiline(&mut editor.value.text).desired_rows(3));
            ui.horizontal(|ui| {
                ui.label(crate::settings::text("Файл шрифта"));
                ui.add(egui::TextEdit::singleline(&mut editor.value.font_path).desired_width(310.0));
                if ui.button(crate::settings::text("Выбрать .ttf/.otf…")).clicked() {
                    if let Some(path) = FileDialog::new().add_filter(crate::settings::text("Шрифт"), &["ttf", "otf"]).pick_file() { editor.value.font_path = path.to_string_lossy().to_string(); }
                }
            });
            egui::Grid::new("watermark_grid").num_columns(2).show(ui, |ui| {
                ui.label(crate::settings::text("Непрозрачность")); ui.add(egui::Slider::new(&mut editor.value.opacity, 0..=100).suffix(" %")); ui.end_row();
                ui.label(crate::settings::text("Видимость за один показ")); ui.add(egui::DragValue::new(&mut editor.value.duration).range(0.1..=600.0).speed(0.1).suffix(crate::settings::text(" сек"))); ui.end_row();
                ui.label("Fade in"); ui.add(egui::DragValue::new(&mut editor.value.fade_in).range(0.0..=30.0).speed(0.1).suffix(crate::settings::text(" сек"))); ui.end_row();
                ui.label("Fade out"); ui.add(egui::DragValue::new(&mut editor.value.fade_out).range(0.0..=30.0).speed(0.1).suffix(crate::settings::text(" сек"))); ui.end_row();
                ui.label(crate::settings::text("Размер шрифта (для 1080p)")); ui.add(egui::DragValue::new(&mut editor.value.font_size).range(8..=200)); ui.end_row();
                ui.label(crate::settings::text("Положение"));
                egui::ComboBox::from_id_salt("watermark_position").selected_text(watermark_position_label(&editor.value.position)).show_ui(ui, |ui| {
                    for (key, label) in [("top-left", crate::settings::text("Слева сверху")), ("top-right", crate::settings::text("Справа сверху")), ("bottom-left", crate::settings::text("Слева снизу")), ("bottom-right", crate::settings::text("Справа снизу")), ("center", crate::settings::text("По центру"))] { ui.selectable_value(&mut editor.value.position, key.into(), label); }
                }); ui.end_row();
                ui.label(crate::settings::text("Обводка")); ui.checkbox(&mut editor.value.outline, crate::settings::text("Чёрная обводка текста")); ui.end_row();
                ui.label(crate::settings::text("Толщина обводки")); ui.add(egui::DragValue::new(&mut editor.value.outline_width).range(0..=12)); ui.end_row();
            });
            ui.weak(crate::settings::text("Размер шрифта, толщина обводки и отступ масштабируются относительно короткой стороны кадра (база 1080p). Позиции и fade сохраняются в пресете."));
            ui.horizontal(|ui| {
                if ui.button(crate::settings::text("Сохранить")).clicked() {
                    if editor.value.text.trim().is_empty() { validation_error = true; }
                    else { save_value = Some((editor.value.clone(), editor.index)); close = true; }
                }
                if ui.button(crate::settings::text("Отмена")).clicked() { close = true; }
            });
        });
        if validation_error { self.status = crate::settings::text("Введите текст водяного знака.").into(); }
        if let Some((value, Some(index))) = save_value {
            if index < self.preset.watermarks.len() { self.preset.watermarks[index] = value; self.selected_watermark = Some(index); }
        } else if let Some((value, None)) = save_value {
            self.preset.watermarks.push(value);
            self.selected_watermark = Some(self.preset.watermarks.len() - 1);
        }
        if close { self.watermark_editor = None; }
        else { self.watermark_editor = Some(editor); }
    }

    fn draw_preview_picker(&mut self, ctx: &egui::Context) {
        let Some(picker) = &mut self.preview_picker else { return; };
        while let Ok(event) = picker.rx.try_recv() {
            match event {
                PreviewEvent::Frame { index, path } => {
                    picker.done += 1;
                    if let Some(path) = path {
                        match image::open(&path) {
                            Ok(image) => {
                                let image = image.to_rgba8();
                                let size = [image.width() as usize, image.height() as usize];
                                let color = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
                                picker.textures[index] = Some(ctx.load_texture(format!("preview_{index}_{}", picker.done), color, egui::TextureOptions::LINEAR));
                            }
                            Err(_) => picker.failed += 1,
                        }
                    } else { picker.failed += 1; }
                    picker.status = crate::local_format!("Извлечение кадров… {}/30","{nwb_part0} {}/30",[nwb_part0="Extracting frames…"], picker.done);
                }
                PreviewEvent::Finished => {
                    picker.status = crate::local_format!("Готово — загружено кадров: {}/30","{nwb_part0} {}/30",[nwb_part0="Frames loaded:"], 30 - picker.failed);
                }
            }
        }
        let mut outcome: Option<(bool, usize)> = None;
        egui::Window::new(crate::settings::text("Выбор кадра превью"))
            .collapsible(false)
            .resizable(true)
            .default_size([980.0, 730.0])
            .min_size([380.0, 270.0])
            .show(ctx, |ui| {
                ui.label(crate::settings::text("Выберите один из 30 кадров, равномерно взятых со всей длительности исходного видео. Кадр станет статичным превью в самом начале итогового ролика."));
                ui.horizontal(|ui| {
                    ui.label(&picker.status);
                    ui.add(egui::ProgressBar::new(picker.done as f32 / 30.0).desired_width(260.0).text(format!("{}/30", picker.done)));
                });
                let cols=((ui.available_width()+10.)/170.).floor().clamp(1.,12.) as usize;
                egui::ScrollArea::vertical().auto_shrink([false,false]).max_height((ui.available_height()-56.).max(70.)).show(ui, |ui| {
                    egui::Grid::new("preview_grid").num_columns(cols).spacing([10.0, 10.0]).show(ui, |ui| {
                        for index in 0..30 {
                            ui.vertical(|ui| {
                                if let Some(texture) = &picker.textures[index] {
                                    let response = ui.add(egui::Image::new((texture.id(), Vec2::new(160.0, 90.0))).sense(egui::Sense::click()));
                                    if response.clicked() { picker.selected = index; }
                                    if response.hovered() { response.on_hover_text(crate::local_format!("Кадр {}","{nwb_part0} {}",[nwb_part0="Frame"], index + 1)); }
                                } else {
                                    ui.add_sized([160.0, 90.0], egui::Spinner::new());
                                }
                                ui.radio_value(&mut picker.selected, index, crate::local_format!("Кадр {:02}","{nwb_part0} {:02}",[nwb_part0="Frame"], index + 1));
                            });
                            if (index+1) % cols == 0 { ui.end_row(); }
                        }
                    });
                });
                ui.horizontal(|ui| {
                    if ui.button(crate::settings::text("Отмена")).clicked() { outcome = Some((false, picker.selected)); }
                    if ui.add_enabled(picker.done > picker.failed, egui::Button::new(RichText::new(crate::settings::text("Использовать выбранный кадр")).strong())).clicked() {
                        outcome = Some((true, picker.selected));
                    }
                });
            });
        if let Some((accepted, selected)) = outcome { self.finish_preview(accepted, selected); }
    }
}

impl eframe::App for NwbVideoApp {
    // eframe 0.38 separates process/event polling from UI drawing.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if (!self.preset.needs_encoder() || self.input_paths.is_empty()) && self.auto.open { self.auto.close(); }
        self.auto.poll();
        self.poll_worker();
        let saved = self.save_queue();
        if self.worker.is_some() && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_exit = !self.stopping_for_exit;
        }
        if self.stopping_for_exit && self.worker.is_none() {
            self.stopping_for_exit = false;
            if saved { ctx.send_viewport_cmd(egui::ViewportCommand::Close); }
        }
        for i in (0..self.scans.len()).rev(){
            match self.scans[i].try_recv(){
                Ok((items,n))=>{self.scans.remove(i);self.import(items);if n>0{self.status+=&crate::local_format!(" · Недоступно: {n}"," {nwb_part0} {n}",[nwb_part0="· Unavailable:"]);}}
                Err(mpsc::TryRecvError::Disconnected)=>{self.scans.remove(i);self.status=crate::settings::text("Ошибка обхода папки").into();}
                _=>{}
            }
        }
        if std::mem::take(&mut self.depth_refresh){
            self.depth.update(&self.input_paths);
        }else{self.depth.poll();}
        self.depth.preserve=self.preset.copy_source_params;
        if !self.input_paths.is_empty() && !self.depth.busy() && media::limit_to_sources(&mut self.preset,self.depth.limit) {
            self.status=crate::settings::text("Как в источнике").into();
        }
        self.compare.poll(self.input_paths.get(self.active));
        if self.hardware.poll() && self.preset.output_format!=OutputFormat::Gif && !self.depth.allows(&self.hardware,&self.preset.codec){
            let family=self.preset.codec.split('_').next().unwrap_or("");
            if let Some(c)=crate::hardware::CODECS.into_iter().filter(|c|self.preset.allows_codec(c) && (!crate::hardware::experimental(c)||self.settings.experimental) && self.depth.allows(&self.hardware,c)).max_by_key(|c|c.starts_with(family)){
                self.preset.codec=c.into();self.status=crate::local_format!("Выбран доступный кодировщик {}","{nwb_part0} {}",[nwb_part0="Available encoder selected:"],crate::hardware::label(c));
            }else{self.status=crate::settings::text("Нет доступных кодировщиков. В меню кодека откройте «Проверка оборудования».").into();}
        }
        self.poll_estimate();
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.review_project(&ctx);
        self.review_sidecars(&ctx);
        self.review_deletion(&ctx);
        if self.edit_warning {
            egui::Modal::new(egui::Id::unique("edit-copy")).show(&ctx,|ui|{
                ui.set_max_width(405.);
                ui.heading(crate::settings::pick("Монтаж требует перекодирования","Edits require encoding"));
                ui.label(crate::settings::pick("Чтобы применить монтаж, превью, заставки или водяные знаки, отключите копирование и запустите обработку снова.","Turn off copying and start again to apply edits, preview frames, intros, outros or watermarks."));
                if ui.button(crate::settings::pick("Отключить копирование","Turn off copying")).clicked(){self.preset.copy_video=false;self.edit_warning=false;}
                if ui.button(crate::settings::text("Отмена")).clicked(){self.edit_warning=false;}
            });
        }
        if !self.omitted.is_empty(){
            egui::Window::new(crate::settings::pick("Главы не сохранятся","Chapters will be omitted")).vscroll(true).collapsible(false).show(&ctx,|ui|{
                ui.set_max_width(430.);
                ui.label(crate::settings::pick("При монтаже, добавлении превью, интро или аутро исходные тайминги глав не переносятся.","Editing or adding a preview, intro or outro prevents preserving the original chapter timings."));
                egui::ScrollArea::vertical().max_height(150.).show(ui,|ui|{for p in &self.omitted{ui.label(p.display().to_string());}});
                if ui.button("OK").clicked(){self.omitted.clear();}
            });
        }
        if self.copy_warning {
            egui::Window::new(RichText::new(crate::settings::pick("Хардсабы требуют перекодирования","Burning subtitles requires encoding")).color(crate::palette::ink()).strong().size(18.))
                .collapsible(false).resizable(true).vscroll(true).anchor(egui::Align2::CENTER_CENTER,egui::Vec2::ZERO)
                .show(&ctx,|ui|{
                    ui.set_width(425.);
                    ui.add_space(6.);
                    ui.label(RichText::new(Preset::copy_error()).color(crate::palette::ink()).size(15.));
                    ui.add_space(8.);
                    if ui.add(egui::Button::new(RichText::new("OK").strong().color(Color32::WHITE)).fill(crate::palette::current().primary).min_size(Vec2::new(88.,34.))).clicked()
                        || ui.input(|i|i.key_pressed(egui::Key::Escape)){self.copy_warning=false;}
                });
        }
        // RawInput contains DroppedFileHandle values in egui 0.38:
        // use the path() trait method instead of the old optional field.
        let dropped = ctx.input(|i| {
            i.raw.dropped_files.iter().map(|file| file.path().to_path_buf()).collect::<Vec<_>>()
        });
        let (subs,videos): (Vec<_>,Vec<_>)=dropped.into_iter().partition(|p|!p.is_dir() && p.extension().and_then(|v|v.to_str()).is_some_and(|x|x.eq_ignore_ascii_case("ass")||x.eq_ignore_ascii_case("srt")));
        if !videos.is_empty(){self.add_input_paths(videos);}
        if !subs.is_empty() && self.preset.output_format.animation() {
            self.status=crate::settings::pick("Для субтитров выберите MP4 или MKV.","Choose MP4 or MKV for subtitles.").into();
        } else if !subs.is_empty(){
            self.tab=MainTab::Subtitles;
            if let Some(src)=self.input_paths.get(self.active).cloned(){
                for file in subs {self.import_track(&src,&file);}
            }else{self.status=crate::settings::text("Выберите видео и импортируйте один файл субтитров.").into();}
        }

        if self.compare.fullscreen {
            if self.tab != MainTab::Compare || self.input_paths.is_empty() || ctx.input(|i|i.key_pressed(egui::Key::Escape)) {
                self.compare.fullscreen=false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            } else {
                let ready=self.ready();
                egui::CentralPanel::default().show(ui,|ui|self.compare.show(ui,&mut self.preset,ready));
                return;
            }
        }
        // Edge panels must be laid out BEFORE the central panel; otherwise
        // the central tab can occupy the space intended for the status bar.
        if self.hardware.report{
            let mut open=true;
            egui::Window::new(crate::settings::text("Оборудование")).open(&mut open).resizable(true).default_size([680.,430.]).min_size([330.,190.]).scroll([true,true]).show(&ctx,|ui|{
                self.hardware.ui(ui);
                if ui.add_enabled(self.worker.is_none()&&!self.compare.busy()&&!self.hardware.busy(),egui::Button::new(crate::settings::text("Проверить заново"))).clicked(){
                    self.stop_estimate_and_wait();self.hardware.scan(&self.preset.codec);
                }
            });self.hardware.report=open;
        }
        self.monitor.timer(&ctx);
        self.settings.show(&ctx,&self.config_dir);
        if self.settings.download.refresh && !self.hardware.busy(){self.settings.download.refresh=false;self.hardware.experiments=self.settings.experimental;self.hardware.scan(&self.preset.codec);}
        if self.hardware.experiments!=self.settings.experimental && !self.hardware.busy(){
            self.hardware.experiments=self.settings.experimental;self.hardware.scan(&self.preset.codec);
        }
        if !self.settings.experimental && crate::hardware::experimental(&self.preset.codec){self.preset.codec="hevc_nvenc".into();}
        let toolbar_limit=ui.available_height()*0.32;
        egui::Panel::top("toolbar").show(ui, |ui| {
            let top=ui.max_rect().right_top()+Vec2::new(-38.,2.);
            let mut slot=ui.new_child(egui::UiBuilder::new().id_salt("gear").max_rect(egui::Rect::from_min_size(top,Vec2::splat(34.))));
            self.settings.gear(&mut slot);
            ui.set_max_width((ui.available_width()-42.).max(100.));
            ui.set_max_height(toolbar_limit.max(155.));
            egui::ScrollArea::vertical().id_salt("actions_scroll").max_height(toolbar_limit.max(155.)).auto_shrink([false,true]).show(ui,|ui|self.draw_top_bar(ui));
        });
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.colored_label(crate::palette::current().accent,concat!("NWB VIDEO ", env!("CARGO_PKG_VERSION")));
                if self.worker.is_some() && let Some(task)=self.queue.iter().find(|t|t.status=="Обработка"){
                    if ui.available_width()>660.{
                        ui.label(self.monitor.eta());
                        ui.strong(task.fps.map(|v|format!("{v:.1} fps")).unwrap_or_default());
                    }
                    let value=crate::interface::motion(ui,egui::Id::unique(("footer-progress",&task.id)),task.progress as f32/100.,self.settings.reduce_motion);
                    ui.add(egui::ProgressBar::new(value).desired_width(128.).fill(crate::palette::current().selected).text(format!("{}%",task.progress)));
                }
                ui.separator();
                if self.monitor.error.is_empty(){ui.add(egui::Label::new(crate::settings::text(&self.status)).truncate()).on_hover_text(&self.status);}else{ui.colored_label(crate::palette::warning(),&self.monitor.error);}
            });
        });
        let animated=self.preset.output_format.animation();
        let native_gif=self.preset.output_format==OutputFormat::Gif;
        if (animated && matches!(self.tab,MainTab::Audio|MainTab::Subtitles)) || (native_gif && self.tab==MainTab::Compare) {
            self.tab=MainTab::Convert;
        }
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if crate::interface::tab(ui,self.tab==MainTab::Convert,crate::settings::text("Конвертация"),self.settings.reduce_motion) { self.tab = MainTab::Convert; }
                ui.add_enabled_ui(!animated, |ui| {
                if crate::interface::tab(ui,self.tab==MainTab::Audio,crate::settings::text("Аудио"),self.settings.reduce_motion){self.tab=MainTab::Audio;}
                if crate::interface::tab(ui,self.tab==MainTab::Subtitles,crate::settings::text("Субтитры"),self.settings.reduce_motion){self.tab=MainTab::Subtitles;}
                });
                if crate::interface::tab(ui,self.tab==MainTab::Edit,crate::settings::text("Редактирование"),self.settings.reduce_motion){self.tab=MainTab::Edit;}
                if !native_gif && crate::interface::tab(ui,self.tab==MainTab::Compare,crate::settings::text("Сравнение"),self.settings.reduce_motion) && self.tab!=MainTab::Compare{
                    self.stop_estimate_and_wait();self.compare.poll(self.input_paths.get(self.active));
                    if matches!(self.tab,MainTab::Convert|MainTab::Edit){self.compare.enter(self.player.cursor());}
                    self.tab=MainTab::Compare;
                }
                if crate::interface::tab(ui,self.tab==MainTab::Queue,crate::settings::text("Очередь"),self.settings.reduce_motion) { self.tab = MainTab::Queue; }
                if crate::interface::tab(ui,self.tab==MainTab::Stats,crate::settings::text("Статистика"),self.settings.reduce_motion){self.tab=MainTab::Stats;}

            });
            ui.separator();
            if !matches!(self.tab,MainTab::Queue|MainTab::Stats){self.source_bar(ui);}
            if self.tab!=MainTab::Audio{self.audio_player.pause();}
            if self.tab!=MainTab::Compare{self.compare.pause();}
            if self.tab!=MainTab::Edit{self.player.set_skips(&[]);self.player.effects(Default::default());}
            let scale=crate::settings::font_scale(ui);
            let min_h=match self.tab{
                MainTab::Audio=>360.+160.*scale,
                MainTab::Stats|MainTab::Queue=>260.+145.*scale,
                _=>0.,
            };
            let mut draw_content=|ui:&mut egui::Ui|{
            match self.tab {
                MainTab::Convert => self.draw_convert_tab(ui),
                MainTab::Audio=>{
                    self.player.pause();
                    if let Some(src)=self.input_paths.get(self.active){
                        let mut settings=|ui:&mut egui::Ui,player:&mut crate::player::Player|{
                            self.audio.entry(src.clone()).or_default().ui(ui,src,player);
                            src.clone()
                        };
                        crate::audio::layout(ui,&mut self.audio_player,&mut settings);
                    }else{ui.label(crate::settings::text("Добавьте видео во вкладке «Конвертация»"));}
                }
                MainTab::Subtitles => self.draw_subtitles(ui),
                MainTab::Edit => {
                    if let Some(path)=self.input_paths.get(self.active).cloned(){

                        let editor=self.edits.entry(path.clone()).or_default();
                        let before=(editor.cuts.clone(),editor.studio.fx.clone());
                        egui::ScrollArea::vertical().id_salt("edit_scroll").show(ui,|ui|editor.ui(ui,&mut self.player,&path));
                        let changed=before!=(editor.cuts.clone(),editor.studio.fx.clone());
                        let split=std::mem::take(&mut editor.studio.split);
                        if split && self.worker.is_none() {
                            let split_fx=editor.studio.fx.clone();let split_cuts=editor.cuts.clone();
                            let dur=self.player.cursor().1;
                            let mut bounds=vec![0.];bounds.extend_from_slice(&editor.studio.marks);bounds.push(dur);
                            let mut added=0;
                            for (i,pair) in bounds.windows(2).enumerate(){
                                let mut p=self.preset.clone();
                                let mut cuts=split_cuts.clone();
                                if pair[0]>0.{cuts.push((0.,pair[0]));}
                                if pair[1]<dur{cuts.push((pair[1],dur));}
                                p.cuts=crate::edit::merged(cuts);
                                if crate::edit::retained(&p.cuts,dur,self.player.source_fps.max(1.)).is_empty(){continue}
                                p.fx=split_fx.clone();self.attach_tracks(&path,&mut p);p.audio_plan=self.audio.get(&path).and_then(|a|a.snapshot());p.delete_source_after=false;p.mass_compression=false;
                                p.prepare_copy();p.suffix.push_str(&format!("_part{:02}",i+1));p.name.push_str(&crate::local_format!(" · часть {}"," {nwb_part0} {}",[nwb_part0="· part"],i+1));
                                crate::batch::apply_tree(&mut p,&path,self.roots.get(&path));self.monitor.countdown=None;self.dirty=true;self.queue.push(QueueTask::new(path.clone(),p));added+=1;
                            }
                            self.status=crate::local_format!("В очередь добавлено частей: {added}","{nwb_part0} {added}",[nwb_part0="Parts added to queue:"]);
                        }
                        if split && self.worker.is_some(){self.status=crate::settings::text("Нельзя добавлять задания во время обработки очереди.").into();}
                        if changed{self.invalidate_estimate();}
                    }else{self.player.pause();ui.label(crate::settings::text("Добавьте видео для редактирования."));}
                },
                MainTab::Compare=>{
                    self.player.pause();
                    if ui.add_enabled(!animated && !self.input_paths.is_empty(),egui::Button::new(crate::settings::text("Автоподбор качества"))).clicked(){self.compare.suspend();self.auto.close();self.preset.auto_cq=false;self.auto.open=true;self.tab=MainTab::Convert;return;}

                    let ready=self.ready(); let before=(self.preset.cq,self.preset.nvenc_preset.clone());
                    egui::ScrollArea::vertical().id_salt("compare_scroll").show(ui,|ui|self.compare.show(ui,&mut self.preset,ready)); if std::mem::take(&mut self.compare.quick_requested){self.compare.suspend();self.auto.close();self.preset.auto_cq=true;self.preset.quality_mode=1;self.tab=MainTab::Convert;} if before.0!=self.preset.cq{self.preset.auto_cq=false;self.auto.close();} if before!=(self.preset.cq,self.preset.nvenc_preset.clone()){self.invalidate_estimate();}
                }
                MainTab::Stats=>{self.player.pause();self.monitor.ui(ui,&self.queue);},
                MainTab::Queue => { self.player.pause(); self.draw_queue_tab(ui); },
            }
            };
            if ui.available_height()<min_h {
                egui::ScrollArea::vertical().id_salt("large_text_content").show(ui,|ui|{
                    ui.set_height(min_h);
                    draw_content(ui);
                });
            } else {draw_content(ui);}
        });

        self.draw_new_preset_dialog(&ctx);
        self.draw_delete_preset_dialog(&ctx);
        self.draw_watermark_editor(&ctx);
        self.draw_preview_picker(&ctx);
        self.settings.av1_notice(&ctx,&self.config_dir,!self.preset.copy_video && self.preset.codec.starts_with("av1_"));
        self.render_dialogs(&ctx);
    }
}

impl Drop for NwbVideoApp {
    fn drop(&mut self) {
        self.stop_estimate_and_wait();
        if let Some(mut worker) = self.worker.take() {
            worker.stop();
            if let Some(join) = worker.join.take() { let _ = join.join(); }
        }
        self.poll_worker();self.save_queue();
        if let Some(picker) = &mut self.preview_picker {
            picker.cancel.store(true, Ordering::Relaxed);
            if let Some(join) = picker.join.take() { let _ = join.join(); }
        }
        if let Some(cache) = self.preview_cache.take() { let _ = cache.close(); }
    }
}

fn preview_cache_key(source: &Path,cuts:&[crate::edit::Span]) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for (a,b) in cuts{a.to_bits().hash(&mut hasher);b.to_bits().hash(&mut hasher);}
    "display_geometry_v2".hash(&mut hasher);
    source.to_string_lossy().hash(&mut hasher);
    if let Ok(metadata) = fs::metadata(source) {
        metadata.len().hash(&mut hasher);
        if let Ok(modified) = metadata.modified() {
            if let Ok(age) = modified.duration_since(std::time::UNIX_EPOCH) { age.as_nanos().hash(&mut hasher); }
        }
    }
    format!("{:016x}", hasher.finish())
}

pub(crate) fn nvenc_speed_label(preset: &str) -> &'static str {
    match preset { "p1" => crate::settings::text("максимальная скорость"), "p2" => crate::settings::text("очень быстро"), "p3" => crate::settings::text("быстро"), "p4" => crate::settings::text("баланс"), "p5" => crate::settings::text("качество / скорость"), "p6" => crate::settings::text("высокое качество"), "p7" => crate::settings::text("максимальное качество"), _ => crate::settings::text("качество / скорость") }
}

fn resolution_label(value: &str) -> &'static str {
    match value { "2160p" | "3840x2160" => "2160p (4K)", "1440p" | "2560x1440" => "1440p (2K)", "1080p" | "1920x1080" => "1080p (Full HD)", "720p" | "1280x720" => "720p (HD)", "576p"=>"576p", "480p"=>"480p", "360p"=>"360p", "custom" => crate::settings::text("Пользовательское"), _ => crate::settings::text("Как в источнике") }
}

fn fps_label(value: &str) -> &'static str {
    match value { "23.976" => "23.976", "24" => "24", "25" => "25", "30" => "30", "50" => "50", "59.94" => "59.94", "60" => "60", "120" => "120", "source" => crate::settings::text("Как в источнике"), _ => crate::settings::text("Пользовательское") }
}

fn watermark_position_label(value: &str) -> &'static str {
    match value { "top-left" => crate::settings::text("Слева сверху"), "top-right" => crate::settings::text("Справа сверху"), "bottom-left" => crate::settings::text("Слева снизу"), "center" => crate::settings::text("По центру"), _ => crate::settings::text("Справа снизу") }
}

#[test]
fn player_is_below_inputs_in_video_group() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = egui::Context::default();
    let mut app = NwbVideoApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
    app.config_dir = dir.path().to_owned();
    for codec in ["av1_nvenc","hevc_nvenc"] {
    app.preset.codec = codec.into();
    for width in [1576., 1000., 1010., 1100., 1260., 1520., 1702., 2048.] {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width,900.))),
            ..Default::default()
        };
        let draw = |ui: &mut egui::Ui| { app.draw_convert_tab(ui); };
        let mut draw = draw;
        for _ in 0..3 { ctx.run_ui(input.clone(), &mut draw).textures_delta.clear(); }
        let mut output = ctx.run_ui(input, draw);
        output.textures_delta.clear();
        let pos = |label: &str| output.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos),
            _ => None,
        }).unwrap_or_else(|| panic!("Missing {label}"));
        let screen = output.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.fill == Color32::BLACK && r.rect.width() >= 340. => Some(r.rect.min),
            _ => None,
        }).unwrap();
        let quality=output.shapes.iter().find_map(|s|match &s.shape{
            egui::Shape::Text(t) if t.galley.text()=="ОЧЕНЬ ВЫСОКОЕ КАЧЕСТВО"=>Some(t),
            _=>None,
        }).unwrap();
        assert!(quality.pos.y+quality.galley.size().y<=pos("CQ").y,"overlap at {width}");
        assert!(quality.pos.x+quality.galley.size().x<screen.x,"player at {width}");
        let mesh=output.shapes.iter().find_map(|s|match &s.shape {
            egui::Shape::Mesh(m) if m.vertices.len()==10 && m.vertices[0].color==crate::cq::COLORS[0]=>Some(m),
            _=>None,
        }).unwrap();
        assert_eq!(mesh.indices.len(),24);
        assert!(mesh.vertices[8].pos.x-mesh.vertices[0].pos.x>200.);
        assert!(mesh.vertices[8].pos.x<screen.x);
        assert!(pos("GIF").y < pos(crate::settings::text("Кодек")).y);
        assert!(pos(crate::settings::text("Папка результата")).y > pos(crate::settings::text("Сложность / preset")).y);
        assert!(pos(crate::settings::text("Свой FPS")).y - pos(crate::settings::text("Кодек")).y < 600.);
        let video = pos(crate::settings::text("Видео"));
        eprintln!("width {width}, player {screen:?}, video {video:?}");
        assert!(screen.y > pos(crate::settings::text("Очистить список")).y);
        assert!((screen.y-video.y).abs() < 5.);
        assert!(screen.x > width/2.);
        assert!(output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.rect.width() >= 340.0 && (r.rect.left()-screen.x).abs()<1.0 && r.rect.right() <= width && r.fill == egui::Color32::BLACK)));
    }
    }
}

#[test]
fn queue_clicks_and_hover() {
    use egui::{Event, Modifiers, PointerButton, RawInput, Shape};
    let dir = tempfile::tempdir().unwrap();
    let ctx = egui::Context::default();
    let mut app = NwbVideoApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
    app.config_dir = dir.path().to_owned();
    for name in ["first.mp4", "second.mp4"] {
        app.queue.push(QueueTask::new(name.into(), Preset::default()));
    }
    let draw = |app: &mut NwbVideoApp, events: Vec<Event>, ctrl| {
        let input = RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1260.,900.))),
            events: std::iter::once(Event::ModifiersChanged(Modifiers { ctrl, ..Default::default() })).chain(events).collect(), ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| app.draw_queue_tab(ui));
        out.textures_delta.clear();
        out.shapes
    };
    let shapes = draw(&mut app, vec![], false);
    for (index, name) in ["first.mp4", "second.mp4"].into_iter().enumerate() {
        let mut pos = shapes.iter().find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == name => Some(t.pos),
            _ => None,
        }).unwrap();
        pos.x = if index == 0 { 125. } else { 720. };
        pos.y += 5.;
        let hover = draw(&mut app, vec![Event::PointerMoved(pos)], index==1);
        assert!(hover.iter().any(|s| matches!(&s.shape, Shape::Rect(r) if r.rect.contains(pos) && r.fill==crate::palette::current().hover)));
        for pressed in [true,false] {
            draw(&mut app, vec![Event::PointerButton {
                pos, button: PointerButton::Primary, pressed,
                modifiers: Modifiers {ctrl:index==1, ..Default::default()}
            }],index==1);
        }
        assert!(app.queue_selected.contains(&app.queue[index].id));
        assert_eq!(app.queue_selected.len(), index+1);
    }
    let pos=shapes.iter().find_map(|s|match &s.shape{
        Shape::Text(t) if t.galley.text()=="first.mp4"=>Some(egui::pos2(15.,t.pos.y+6.)),
        _=>None,
    }).unwrap();
    for pressed in [true,false]{
        draw(&mut app,vec![Event::PointerMoved(pos),Event::PointerButton{pos,button:PointerButton::Primary,pressed,modifiers:Default::default()}],false);
    }
    assert_eq!(app.queue.len(),1);
    assert_eq!(app.queue[0].source,PathBuf::from("second.mp4"));
    assert_eq!(app.queue_selected.len(),1);
}

#[test]
fn preset_requires_explicit_save() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = NwbVideoApp::new(&eframe::CreationContext::_new_kittest(egui::Context::default()));
    app.config_dir=dir.path().to_owned();
    app.presets=vec![Preset::default(),Preset{name:"B".into(),..Default::default()}];
    app.preset=app.presets[0].clone();
    app.preset.cq=42;
    app.save_current_preset();
    app.preset.cq=10;
    app.change_preset(1);
    app.change_preset(0);
    assert_eq!(app.preset.cq,42);
    app.preset.cq=12;
    let path=app.presets_file();
    drop(app);
    let data:Value=serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(data["presets"][0]["cq"],42);
}

#[test]
fn subtitles_are_local_to_each_queued_video() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = NwbVideoApp::new(&eframe::CreationContext::_new_kittest(egui::Context::default()));
    app.config_dir=dir.path().to_owned();
    let a=dir.path().join("a.mp4");
    let b=dir.path().join("b.mp4");
    let file=dir.path().join("тест.srt");
    fs::write(&file,"1\n00:00:00,000 --> 00:00:01,000\nПервый").unwrap();
    app.input_paths=vec![a.clone(),b];
    app.preset.preview_enabled=false;
    app.preset.subtitles.soft=true;
    app.import_track(&a,&file);
    app.begin_queue_batch();
    fs::write(&file,"1\n00:00:00,000 --> 00:00:01,000\nВторой").unwrap();
    app.import_track(&a,&file);
    assert!(app.queue[0].preset.track.as_ref().unwrap().text.contains("Первый"));
    assert!(app.queue[1].preset.track.is_none());
    app.enqueue(a.clone(),app.preset.clone());
    let saved=serde_json::to_vec(&app.queue[2]).unwrap();
    let task:QueueTask=serde_json::from_slice(&saved).unwrap();
    assert_eq!(task.preset.imports().count(),2);
    assert!(app.queue[0].preset.extra_tracks.is_empty());
    assert_eq!(media::build_output_path(&a,&app.queue[0].preset).unwrap().extension().unwrap(),"mp4");
    assert_eq!(media::build_output_path(&a,&app.queue[1].preset).unwrap().extension().unwrap(),"mp4");
    assert!(!serde_json::to_string(&app.queue[0].preset).unwrap().contains("Первый"));
}

#[test]
fn queued_edits_are_independent(){
    let dir=tempfile::tempdir().unwrap();
    let mut app=NwbVideoApp::new(&eframe::CreationContext::_new_kittest(egui::Context::default()));
    app.config_dir=dir.path().to_owned();
    let source=PathBuf::from("edited.mp4");
    let preset=Preset{delete_source_after:true,..Default::default()};
    app.edits.entry(source.clone()).or_default().cuts.push((1.,4.));
    app.enqueue(source.clone(),preset.clone());
    app.edits.clear();
    app.enqueue(source,preset);
    assert_eq!(app.queue[0].preset.cuts,[(1.,4.)]);
    assert!(!app.queue[0].preset.delete_source_after);
    assert!(app.queue[1].preset.cuts.is_empty());
    assert!(app.queue[1].preset.delete_source_after);
}

#[test]
fn scaled_layout_and_gear(){
    use eframe::App;
    use egui::{Event,Modifiers,PointerButton,RawInput,Shape};
    let ctx=egui::Context::default();
    let mut app=NwbVideoApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
    let mut frame=eframe::Frame::_new_kittest();
    let dir=tempfile::tempdir().unwrap();
    app.config_dir=dir.path().to_owned();
    for (width,height) in [(1260.,900.),(640.,450.),(420.,300.)] {
        let mut draw=|events:Vec<Event>|{
            let mut out=ctx.run_ui(RawInput{
                screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,Vec2::new(width,height))),
                events,..Default::default()
            },|ui|app.ui(ui,&mut frame));
            out.textures_delta.clear();out.shapes
        };
        for _ in 0..3{draw(vec![]);}
        let initial=draw(vec![]);
        let has=|shapes:&[egui::epaint::ClippedShape],s:&str|shapes.iter().any(|e|matches!(&e.shape,Shape::Text(t) if t.galley.text()==s));
        assert!(has(&initial,"Добавить видео"),"width {width}");
        assert!(!has(&initial,"Оборудование"));
        let pos=egui::pos2(width-25.,23.);
        for pressed in [true,false]{
            draw(vec![Event::PointerMoved(pos),Event::PointerButton{pos,button:PointerButton::Primary,pressed,modifiers:Modifiers::default()}]);
        }
        for _ in 0..3{draw(vec![]);}
        let settings=draw(vec![]);
        assert!(has(&settings,"Язык / Language"),"settings at {width}");
        assert!(!has(&settings,"300%"));
        assert!(has(&settings,"Что происходит?"));
        for pressed in [true,false]{
            draw(vec![Event::PointerMoved(pos),Event::PointerButton{pos,button:PointerButton::Primary,pressed,modifiers:Modifiers::default()}]);
        }
    }
}

#[test]
fn typography_preserves_player_and_icon_dimensions() {
    use eframe::App;
    use egui::{RawInput, Shape};
    let ctx=egui::Context::default();
    let mut app=NwbVideoApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
    let mut frame=eframe::Frame::_new_kittest();
    let dir=tempfile::tempdir().unwrap();
    app.config_dir=dir.path().to_owned();
    for width in [1000.,1260.,2048.,3840.] {
        let mut original=None;
        for step in 0..2 {
            let input=RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,Vec2::new(width,3600.))),..Default::default()};
            let mut draw=||{
                let mut out=ctx.run_ui(input.clone(),|ui|app.ui(ui,&mut frame));
                out.textures_delta.clear();
                out.shapes
            };
            for _ in 0..3{draw();}
            let shapes=draw();
            let player=shapes.iter().find_map(|s| match &s.shape{
                Shape::Rect(r) if r.fill==Color32::BLACK && r.rect.width()>=330. =>Some(r.rect),
                _=>None,
            }).expect("video preview");
            let icon=shapes.iter().find_map(|s| match &s.shape{
                Shape::Mesh(m) if m.texture_id==app.toolbar_icons.add_video.id()=>Some(m.calc_bounds().size()),
                Shape::Rect(r) if r.fill_texture_id()==app.toolbar_icons.add_video.id()=>Some(r.rect.size()),
                _=>None,
            }).expect("toolbar icon");
            eprintln!("{width} {step}: {player:?} {icon:?}");
            let (base,base_icon)=*original.get_or_insert((player.size(),icon));
            assert!((base-player.size()).length()<2.);
            assert_eq!(base_icon,icon);
            assert!(player.right()<=width+1.);
            assert_eq!(ctx.zoom_factor(),1.);
        }
    }
}

#[test]
fn start_fills_only_empty_queue(){
    let ctx=egui::Context::default();
    let mut app=NwbVideoApp::new(&eframe::CreationContext::_new_kittest(ctx));
    app.input_paths=vec!["one.mp4".into(),"two.mp4".into()];
    app.preset.cq=31;
    app.fill_empty_queue();
    app.preset.cq=15;
    app.fill_empty_queue();
    assert_eq!(app.queue.len(),2);
    assert!(app.queue.iter().all(|t|t.preset.cq==31));
}

#[test]
fn copy_warning_white_title_and_body() {
    use eframe::App;
    let ctx=egui::Context::default();
    let mut app=NwbVideoApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
    let mut frame=eframe::Frame::_new_kittest();
    app.copy_warning=true;
    for i in 0..6 {
        let mut out=ctx.run_ui(egui::RawInput{
            screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,Vec2::new(1000.,720.))),
            time:Some(i as f64 * 0.1),..Default::default()
        },|ui|app.ui(ui,&mut frame));
        out.textures_delta.clear();
        if i!=5 {continue}
        for label in ["Хардсабы требуют перекодирования",Preset::copy_error()] {
            let text=out.shapes.iter().find_map(|s|match &s.shape{
                egui::Shape::Text(t) if t.galley.text()==label=>Some(t),_=>None,
            }).unwrap_or_else(||panic!("Missing: {label}"));
            assert!(text.opacity_factor>=0.99);
            for section in &text.galley.job.sections {
                let color=text.override_text_color.unwrap_or(section.format.color);
                assert_eq!(if color==Color32::PLACEHOLDER{text.fallback_color}else{color},Color32::WHITE);
            }
        }
    }
}

#[test]
fn edit_copy_guard_and_frame_per_source(){
    let mut app=NwbVideoApp::new(&eframe::CreationContext::_new_kittest(egui::Context::default()));
    let a=PathBuf::from("a.mp4");
    let b=PathBuf::from("b.mp4");
    app.input_paths=vec![a.clone(),b.clone()];
    app.preset=Preset{copy_video:true,..Default::default()};
    app.edits.entry(a.clone()).or_default().cuts.push((1.,2.));
    app.begin_queue_batch();
    assert!(!app.edit_warning && app.queue[0].preset.cuts==[(1.,2.)]);app.queue.clear();
    app.preset.preview_enabled=true;
    app.frames.insert(a.clone(),19);
    app.frames.insert(b.clone(),2);
    app.presets=vec![Preset::default(),Preset::default()];
    app.current_preset=0;
    app.change_preset(1);
    assert!(app.preset.preview_enabled);
    assert_eq!(app.preset.preview_frame_index,19);
    app.fill_empty_queue();
    assert_eq!(app.queue[0].preset.cuts,[(1.,2.)]);
    assert_eq!(app.queue[1].preset.preview_frame_index,2);
}

#[test]
fn optimal_is_per_source_and_encoder(){
    let mut app=NwbVideoApp::new(&eframe::CreationContext::_new_kittest(egui::Context::default()));
    let p=Preset{auto_cq:true,..Default::default()};
    let path=PathBuf::from("a.mp4");
    app.auto.matched.insert(crate::quality::signature(&path,&p),29);
    app.enqueue(path.clone(),p.clone());
    app.enqueue("b.mp4".into(),p.clone());
    app.enqueue(path,Preset{improve:true,..p});
    assert_eq!(app.queue[0].preset.cq,29);
    assert!(!app.queue[0].preset.auto_cq);
    assert!(app.queue[1].preset.auto_cq && app.queue[2].preset.auto_cq);
}

#[test]
fn size_cache_identifies_the_actual_export() {
    let mut app=NwbVideoApp::new(&eframe::CreationContext::_new_kittest(egui::Context::default()));
    let dir = tempfile::tempdir().unwrap();
    let source=dir.path().join("video.mp4");
    std::fs::write(&source,b"test").unwrap();
    app.input_paths.push(source.clone());
    let key=app.estimate_key().unwrap();
    app.preset.quality_mode=2;
    app.preset.auto_cq=false;
    assert_eq!(app.estimate_key().unwrap(),key);
    app.detailed_size=true;
    assert_ne!(app.estimate_key().unwrap(),key);
    app.detailed_size=false;
    app.preset.cq+=1;
    assert_ne!(app.estimate_key().unwrap(),key);
    app.preset.cq-=1;
    std::fs::write(&source,b"changed").unwrap();
    assert_ne!(app.estimate_key().unwrap(),key);
}
