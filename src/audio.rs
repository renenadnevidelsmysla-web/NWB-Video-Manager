use crate::{
    media::{self, AudioStream, hidden_command},
    player::Player,
};
use anyhow::{Context, Result, ensure};
use eframe::egui;
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
};
#[derive(Clone, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct Track {
    #[serde(default)] pub mix:bool,
    #[serde(default)] pub alias:String,
    #[serde(default)] pub noise_db:Option<u8>,
    #[serde(default)] pub ceiling_db:Option<i8>,
    pub file: Option<PathBuf>,
    pub number: usize,
    pub info: AudioStream,
    pub enabled: bool,
    pub default: bool,
    pub delay: i32,
    pub gain: f64,
    pub normalize: bool,
    pub target: f64,
}
impl Track {
    pub fn timing(&self, origin: f64) -> (f64, i64) {
        let t = origin - self.delay as f64 / 1000.;
        (t.max(0.), ((-t).max(0.) * 1000.).round() as i64)
    }
    pub fn filters(&self, delay: i64) -> String {
        let mut s = String::new();
        if let Some(db)=self.noise_db {
            s+=&format!("afftdn=nr={}:nf=-40:tn=1:gs=5,",db.clamp(1,30));
        }
        if self.normalize {
            s += &format!("loudnorm=I={}:TP=-1.5:LRA=11,aresample=48000,", self.target);
        }
        if self.gain != 0. {
            s += &format!("volume={:.2}dB,", self.gain);
        }
        if let Some(db)=self.ceiling_db {
            let limit=10f64.powf(f64::from(db.clamp(-24,0))/20.);
            s+=&format!("alimiter=limit={limit:.8}:attack=5:release=100:level=0:latency=1,");
        }
        if delay > 0 {
            s += &format!("adelay={delay}:all=1,");
        }
        s
    }
    pub fn copyable(&self) -> bool {
        self.file.is_none() && self.delay == 0 && self.gain == 0. && !self.normalize && self.noise_db.is_none() && self.ceiling_db.is_none()
    }
    fn name(&self) -> String {
        if !self.alias.trim().is_empty(){return self.alias.trim().to_owned();}
        let origin = self
            .file
            .as_ref()
            .and_then(|f| f.file_name())
            .map(|x| x.to_string_lossy().to_string())
            .unwrap_or_else(|| crate::settings::text("Исходник").into());
        crate::local_format!("{} · №{}   {}   {}   {} кан.   {}","{} · #{}   {}   {}   {} {nwb_part10}   {}",[nwb_part10="ch."],
            origin,
            self.number + 1,
            self.info.language,
            self.info.codec_name.to_uppercase(),
            self.info.channels,
            self.info.title
        )
    }
}
pub fn probe(path: &Path, external: bool) -> Result<Vec<Track>> {
    let probe = media::find_ffprobe(media::find_ffmpeg().as_deref()).context(crate::settings::text("Нет ffprobe"))?;
    let out = media::output_interruptible(
        hidden_command(probe)
            .args([
                "-v",
                "error",
                "-select_streams",
                "a",
                "-show_streams",
                "-of",
                "json",
            ])
            .arg(path),
        None,
    )?;
    ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    let mut rows = vec![];
    for (n, s) in json["streams"]
        .as_array()
        .context(crate::settings::text("Нет списка потоков"))?
        .iter()
        .enumerate()
    {
        let st = |k: &str| s[k].as_str().unwrap_or("").to_string();
        let tag = |k: &str| s["tags"][k].as_str().unwrap_or("").to_string();
        let info = AudioStream {
            index: s["index"].as_u64().unwrap_or(0) as usize,
            codec_name: st("codec_name"),
            channels: s["channels"].as_u64().unwrap_or(2) as usize,
            sample_rate: st("sample_rate").parse().unwrap_or(48000),
            channel_layout: st("channel_layout"),
            bit_rate: st("bit_rate").parse().unwrap_or(0),
            language: tag("language"),
            title: match tag("title") {
                t if t.is_empty()=>match tag("handler_name") {h if h=="SoundHandler"=>String::new(), h=>h},
                t=>t
            },
        };
        rows.push(Track {
            file: external.then(|| path.to_owned()),
            number: n,
            info,
            enabled: true,
            default: !external && s["disposition"]["default"] == 1,
            target: -16.,
            ..Default::default()
        });
    }
    Ok(rows)
}
pub(crate) fn extract(path: &Path, row: &Track, to: &Path) -> Result<()> {
    let exe = media::find_ffmpeg().context(crate::settings::text("Нет FFmpeg"))?;
    let parent = to.parent().context(crate::settings::text("Нет каталога"))?;
    let tmp = tempfile::Builder::new()
        .suffix(".mka")
        .tempfile_in(parent)?
        .into_temp_path();
    let out = media::output_interruptible(
        hidden_command(exe)
            .args(["-nostdin", "-v", "error", "-y", "-i"])
            .arg(row.file.as_deref().unwrap_or(path))
            .args([
                "-map",
                &format!("0:a:{}", row.number),
                "-c:a",
                "copy",
            ])
            .args((!row.alias.trim().is_empty()).then(||["-metadata:s:a:0".to_owned(),format!("title={}",row.alias.trim())]).into_iter().flatten())
            .args(["-f","matroska"])
            .arg(&tmp),
        None,
    )?;
    ensure!(
        out.status.success() && tmp.metadata()?.len() > 0,
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    tmp.persist_noclobber(to)
        .context(crate::settings::text("Не удалось сохранить. Выберите новое имя файла"))?;
    Ok(())
}
#[derive(Default)]
pub struct Panel {
    pub mix:bool,
    pub rows: Vec<Track>,
    initialized: bool,
    pub changed: bool,
    listen: Option<usize>,
    together: bool,
    message: String,
    rx: Option<mpsc::Receiver<String>>,
}
// Keep the preview independent of the track list. On narrow windows use one
// scrolling surface, so neither the tracks nor the player trap the wheel.
pub fn layout(ui:&mut egui::Ui,player:&mut Player,settings:impl FnOnce(&mut egui::Ui,&mut Player)->PathBuf){
    let area=ui.available_rect_before_wrap();
    if area.width()<850. {
        egui::ScrollArea::vertical().id_salt("audio_single").auto_shrink([false,false]).show(ui,|ui|{
            let path=settings(ui,player);
            player.show_audio_inline(ui,&path);
        });
        return;
    }
    let gap=16.;
    let right=(area.width()*0.38).clamp(320.,760.).min(((area.height()-130.)*16./9.).max(320.));
    let mut left_rect=area;
    left_rect.max.x-=right+gap;
    let mut right_rect=area;
    right_rect.min.x=area.right()-right;
    let mut left=ui.new_child(egui::UiBuilder::new().id_salt("audio_left").max_rect(left_rect));
    left.shrink_clip_rect(left_rect);
    let path=egui::ScrollArea::vertical().id_salt("tracks").auto_shrink([false,false])
        .show(&mut left,|ui|settings(ui,player)).inner;
    let mut preview=ui.new_child(egui::UiBuilder::new().id_salt("audio_right").max_rect(right_rect));
    preview.shrink_clip_rect(right_rect);
    player.show_audio(&mut preview,&path);
    ui.advance_cursor_after_rect(area);
}

impl Panel {
    pub fn restore(rows:Vec<Track>,mix:bool)->Self{
        let mut panel=Self{rows,mix,initialized:true,changed:true,..Default::default()};
        panel.repair();
        panel
    }
    pub fn snapshot(&self) -> Option<Vec<Track>> {
        (self.changed || self.mix)
            .then(|| self.rows.iter().filter(|r| r.enabled).cloned().map(|mut r|{r.mix=self.mix;r}).collect())
    }
    fn repair(&mut self) {
        let d = self
            .rows
            .iter()
            .position(|t| t.enabled && t.default)
            .or_else(|| self.rows.iter().position(|t| t.enabled));
        for (i, r) in self.rows.iter_mut().enumerate() {
            r.default = Some(i) == d;
        }
    }
    pub fn ui(&mut self, ui: &mut egui::Ui, path: &Path, player: &mut Player) {
        if !self.initialized {
            self.initialized = true;
            match probe(path, false) {
                Ok(r) => self.rows = r,
                Err(e) => self.message = e.to_string(),
            }
            self.repair();
        }
        if let Some(rx) = &self.rx
            && let Ok(s) = rx.try_recv()
        {
            self.message = s;
            self.rx = None;
        }
        let mut play = false;

        ui.heading(crate::settings::text("Аудиодорожки"));
        ui.horizontal_wrapped(|ui| {
            if ui.button(crate::settings::text("Добавить озвучку")).clicked()
                && let Some(paths) = rfd::FileDialog::new()
                    .add_filter(
                        crate::settings::text("Аудио и видео"),
                        &[&["aac", "mp3", "wav", "flac", "opus", "ogg", "m4a", "mka", "ac3",
                            "eac3", "dts", "mp2", "wma", "aiff", "aif"][..],
                            crate::app::VIDEO_EXTENSIONS].concat(),
                    )
                    .pick_files()
            {
                for file in paths {
                    match probe(&file, true) {
                        Ok(rows) if !rows.is_empty() => {
                            self.rows.extend(rows);
                            self.changed = true;
                            self.repair();
                        }
                        Ok(_) => self.message = crate::settings::text("В файле нет звука").into(),
                        Err(e) => self.message = e.to_string(),
                    }
                }
            }
            if ui.button(crate::settings::text("Сбросить настройки")).clicked() {
                self.mix=false;self.together=false;self.initialized = false;
                self.listen = None;
                self.changed = false;
                self.rows.clear();
            }
            if self.changed && self.rows.iter().all(|r| !r.enabled) {
                ui.label(crate::settings::text("Экспорт без звука"));
            }
        });
        let enabled=self.rows.iter().any(|r|r.enabled);
        if !enabled {self.together=false;}
        if ui.add_enabled(enabled,egui::Button::new(crate::settings::pick("Слушать все","Listen to all"))
            .frame(true).selected(self.together)
            .stroke(egui::Stroke::new(1.0,crate::palette::current().accent)))
            .on_hover_text(crate::settings::pick("Вместе звучат дорожки с отметкой «В файл». Выбор не меняет экспорт.","Preview all tracks enabled for export without changing export settings.")).clicked(){
            self.together=true;play=true;
        }
        ui.checkbox(&mut self.mix,crate::settings::pick("Объединение аудиодорожек","Mix audio tracks"))
            .on_hover_text(crate::settings::pick("Все включённые дорожки будут сведены в одну при экспорте.","All enabled tracks will be mixed into one on export."));
        ui.label(crate::settings::text("Включите дорожки для экспорта. Положительная задержка сдвигает звук позже, отрицательная — раньше."));
        let mut make = None;
        let mut remove = None;

        for (i, row) in self.rows.iter_mut().enumerate() {
            let before = row.clone();
            ui.group(|ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut row.enabled, crate::settings::text("В файл"));
                    let name=row.name();
                    ui.add(egui::Label::new(egui::RichText::new(&name).strong()).truncate()).on_hover_text(name);
                    if ui.radio(row.default, crate::settings::text("Основная")).clicked() {
                        make = Some(i);
                    }
                    if ui
                        .selectable_label(!self.together && self.listen == Some(i), crate::settings::text("Слушать"))
                        .clicked()
                    {
                        self.together=false;self.listen = Some(i);
                        play = true;
                    }
                    if ui
                        .add_enabled(
                            self.rx.is_none(),
                            egui::Button::new(crate::settings::text("Извлечь без перекодирования")),
                        )
                        .clicked()
                        && let Some(mut dest) = rfd::FileDialog::new()
                            .add_filter("Matroska Audio", &["mka"])
                            .set_file_name(format!(
                                "{}_{}.mka",
                                path.file_stem().unwrap_or_default().to_string_lossy(),
                                i + 1
                            ))
                            .save_file()
                    {
                        dest.set_extension("mka");
                        let p = path.to_owned();
                        let r = row.clone();
                        let (tx, rx) = mpsc::channel();
                        self.rx = Some(rx);
                        self.message = crate::settings::text("Извлечение…").into();
                        std::thread::spawn(move || {
                            let msg = match extract(&p, &r, &dest) {
                                Ok(()) => crate::local_format!("Сохранено {}","{nwb_part0} {}",[nwb_part0="Saved"], dest.display()),
                                Err(e) => format!("{e:#}"),
                            };
                            let _ = tx.send(msg);
                        });
                    }
                    if row.file.is_some() && ui.button(crate::settings::text("Убрать")).clicked() {
                        remove = Some(i);
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(crate::settings::text("Задержка"));
                    ui.add(
                        egui::DragValue::new(&mut row.delay)
                            .range(-3600000..=3600000)
                            .suffix(crate::settings::text(" мс")),
                    );
                    ui.label(crate::settings::text("Громкость"));
                    ui.add(
                        egui::Slider::new(&mut row.gain, -60.0..=20.)
                            .step_by(0.5)
                            .suffix(crate::settings::text(" дБ")),
                    );
                    ui.checkbox(&mut row.normalize, crate::settings::text("Нормализация"));
                    if row.normalize {
                        ui.add(
                            egui::DragValue::new(&mut row.target)
                                .range(-40.0..=-6.)
                                .speed(0.5)
                                .suffix(" LUFS"),
                        );
                    }
                });
                ui.horizontal_wrapped(|ui|{
                    use crate::settings::pick;
                    ui.label(pick("Имя","Name"));
                    ui.add(egui::TextEdit::singleline(&mut row.alias).desired_width(165.).char_limit(100).hint_text(pick("Исходное название","Original name")));
                    let mut noise=row.noise_db.is_some();
                    if ui.checkbox(&mut noise,pick("Шумоподавление","Noise reduction")).changed(){row.noise_db=noise.then_some(12);}
                    if let Some(db)=&mut row.noise_db{
                        ui.add(egui::DragValue::new(db).range(1..=30).suffix(pick(" дБ"," dB"))).on_hover_text(pick("Сила подавления фонового шума","Background noise reduction"));
                    }
                    let mut limit=row.ceiling_db.is_some();
                    if ui.checkbox(&mut limit,pick("Компрессор","Compressor")).changed(){row.ceiling_db=limit.then_some(-6);}
                    if let Some(db)=&mut row.ceiling_db{
                        ui.add(egui::DragValue::new(db).range(-24..=0).suffix(" dBFS")).on_hover_text(pick("Потолок пиков после регулировки громкости. Ниже — тише.","Peak ceiling after gain. Lower values reduce loud peaks."));
                    }
                });
            });
            self.changed |= before != *row;
        }
        if let Some(i) = make {
            for (j, r) in self.rows.iter_mut().enumerate() {
                r.default = i == j;
                if r.default {
                    r.enabled = true;
                }
            }
            self.changed = true;
        }
        if let Some(i) = remove {
            self.rows.remove(i);
            self.listen = None;
            self.changed = true;
        }
        self.repair();
        if self.rows.iter().any(|r| r.enabled && !r.copyable()) {
            ui.label(
                crate::settings::text("Обработка звука требует AAC. Извлечение сохраняет исходный поток без эффектов."),
            );
        }
        if !self.message.is_empty() {
            ui.label(&self.message);
        }
        if self.listen.is_none() {
            self.listen = self
                .rows
                .iter()
                .position(|r| r.default)
                .or_else(|| (!self.rows.is_empty()).then_some(0));
        }
        if !ui.ctx().input(|i| i.pointer.primary_down()) || play {
            let mut tracks:Vec<_>=if self.together {
                self.rows.iter().filter(|r|r.enabled).cloned().collect()
            }else{self.listen.and_then(|i|self.rows.get(i)).cloned().into_iter().collect()};
            for track in &mut tracks {track.alias.clear();}
            player.audition(tracks,play);
        }

    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shifts() {
        let mut t = Track {
            delay: 250,
            ..Default::default()
        };
        assert_eq!(t.timing(0.), (0., 250));
        assert_eq!(t.timing(1.), (0.75, 0));
        t.delay = -500;
        assert_eq!(t.timing(3.), (3.5, 0));
    }
    #[test]
    fn defaults() {
        let mut p = Panel::default();
        p.rows = vec![
            Track {
                default: true,
                ..Default::default()
            },
            Track {
                enabled: true,
                ..Default::default()
            },
        ];
        p.repair();
        assert!(p.rows[1].default && !p.rows[0].default);
    }
}
#[test]
fn mix_snapshot_uses_only_selected_tracks(){
    let mut p=Panel::default();
    p.rows=vec![Track{enabled:true,gain:-3.,..Default::default()},Track{enabled:false,..Default::default()},Track{enabled:true,gain:2.,..Default::default()}];
    p.mix=true;
    let snapshot=p.snapshot().unwrap();
    assert_eq!(snapshot.len(),2);
    assert!(snapshot.iter().all(|t|t.mix));
    assert_eq!((snapshot[0].gain,snapshot[1].gain),(-3.,2.));
    let mut old=serde_json::to_value(&snapshot[0]).unwrap();
    old.as_object_mut().unwrap().remove("mix");
    assert!(!serde_json::from_value::<Track>(old).unwrap().mix);
}

#[test]
fn track_alias_and_old_queue(){
    let mut row=Track::default();
    let original=row.name();
    row.alias="  Микрофон  ".into();
    assert_eq!(row.name(),"Микрофон");
    assert!(row.copyable());
    row.alias=" ".into();
    assert_eq!(row.name(),original);
    let mut json=serde_json::to_value(&row).unwrap();
    for field in ["alias","noise_db","ceiling_db"]{json.as_object_mut().unwrap().remove(field);}
    let old:Track=serde_json::from_value(json).unwrap();
    assert!(old.copyable() && old.filters(0).is_empty());
    row.noise_db=Some(12);
    assert!(!row.copyable());
    row.ceiling_db=Some(-6);
    row.gain=-3.;
    let chain=row.filters(0);
    assert!(chain.find("afftdn").unwrap()<chain.find("volume").unwrap());
    assert!(chain.find("volume").unwrap()<chain.find("alimiter").unwrap());
}
