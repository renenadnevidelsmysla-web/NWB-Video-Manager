use crate::{
    media,
    settings::pick,
    subtitles::{Track, timestamp},
};
use anyhow::{Context, Result, ensure};
use eframe::egui;
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, mpsc},
};

#[derive(Clone, Debug)]
struct Stream {
    index: usize,
    codec: String,
    lang: String,
    title: String,
    default: bool,
    forced: bool,
}
impl Stream {
    fn ext(&self) -> &'static str {
        match self.codec.as_str() {
            "ass" | "ssa" => "ass",
            "subrip" | "mov_text" | "webvtt" | "text" | "microdvd" | "sami" | "subviewer" => "srt",
            _ => "mks",
        }
    }
    fn label(&self) -> String {
        format!(
            "#{} · {} · {}  {}",
            self.index, self.lang, self.codec, self.title
        )
    }
}
fn run(c: &mut Command) -> Result<Vec<u8>> {
    let out = media::output_interruptible(c, None)?;
    ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(out.stdout)
}
fn ff() -> Result<Command> {
    let mut c = media::hidden_command(media::find_ffmpeg().context("FFmpeg")?);
    c.args(["-nostdin", "-v", "error", "-y"]);
    Ok(c)
}
fn probe(path: &Path) -> Result<Vec<Stream>> {
    let exe = media::find_ffprobe(media::find_ffmpeg().as_deref()).context("ffprobe")?;
    let data = run(media::hidden_command(exe)
        .args([
            "-v",
            "error",
            "-select_streams",
            "s",
            "-show_streams",
            "-of",
            "json",
        ])
        .arg(path))?;
    let j: serde_json::Value = serde_json::from_slice(&data)?;
    j["streams"]
        .as_array()
        .context("streams")?
        .iter()
        .map(|s| {
            Ok(Stream {
                index: s["index"].as_u64().context("index")? as usize,
                codec: s["codec_name"].as_str().unwrap_or("?").into(),
                lang: s["tags"]["language"].as_str().unwrap_or("und").into(),
                title: s["tags"]["title"]
                    .as_str()
                    .or(s["tags"]["handler_name"].as_str())
                    .unwrap_or("")
                    .into(),
                default: s["disposition"]["default"] == 1,
                forced: s["disposition"]["forced"] == 1,
            })
        })
        .collect()
}
fn output_track(cmd: &mut Command, s: &Stream, to: &Path) {
    let codec = match s.codec.as_str() {
        "ass" | "ssa" | "subrip" => "copy",
        _ if s.ext() == "srt" => "subrip",
        _ => "copy",
    };
    let fmt = if s.ext() == "mks" {
        "matroska"
    } else {
        s.ext()
    };
    cmd.args(["-map", &format!("0:{}", s.index), "-c:s", codec, "-f", fmt]).arg(to);
}

fn extract_batch(path: &Path, rows: &[Stream], dir: &Path) -> Result<()> {
    let mut cmd = ff()?;
    cmd.args(["-vn", "-an", "-dn", "-i"]).arg(path);
    for row in rows {
        output_track(&mut cmd, row, &dir.join(format!("{}.{}", row.index, row.ext())));
    }
    run(&mut cmd)?;
    Ok(())
}

#[derive(Default)]
struct Cache {
    stamp: Option<(PathBuf, u64, std::time::SystemTime)>,
    dir: Option<tempfile::TempDir>,
}
impl Cache {
    fn get(&mut self, path: &Path, s: &Stream, rows: &[Stream]) -> Result<PathBuf> {
        let meta = path.metadata()?;
        let stamp = (path.to_owned(), meta.len(), meta.modified()?);
        if self.stamp.as_ref() != Some(&stamp) {
            self.dir = Some(tempfile::tempdir()?);
            self.stamp = Some(stamp);
        }
        let root = self.dir.as_ref().context("Subtitle cache")?.path();
        let name = |r: &Stream| format!("{}.{}", r.index, r.ext());
        let target = root.join(name(s));
        if target.is_file() { return Ok(target); }
        let mut batch = vec![s.clone()];
        if s.ext() != "mks" {
            batch.extend(rows.iter().filter(|r| r.index != s.index && r.ext() != "mks"
                && !root.join(name(r)).exists()).take(7).cloned());
        }
        // Never publish partial outputs. Retry just the selected track on batch failure.
        let stage = tempfile::tempdir_in(root)?;
        if let Err(e) = extract_batch(path, &batch, stage.path()) {
            if batch.len() == 1 { return Err(e); }
            batch.truncate(1);
            extract_batch(path, &batch, stage.path())?;
        }
        let after = path.metadata()?;
        ensure!(after.len() == meta.len() && after.modified()? == meta.modified()?,
            "{}", pick("Видео изменилось. Повторите операцию.", "Video changed. Try again."));
        for row in &batch {
            let from = stage.path().join(name(row));
            if from.metadata().is_ok_and(|m| m.len() > 0) {
                std::fs::rename(from, root.join(name(row)))?;
            }
        }
        ensure!(target.is_file(), "{}", pick("Дорожка пуста", "Empty stream"));
        Ok(target)
    }
}

fn read_track(file: &Path, s: &Stream) -> Result<Track> {
    let mut t = (*Track::load(file)?).clone();
    t.name = s.label();
    Ok(t)
}
#[cfg(test)]
fn load(path: &Path, s: &Stream) -> Result<Track> {
    let mut cache = Cache::default();
    read_track(&cache.get(path, s, &[])?, s)
}
// Remux only. The original is never opened for writing.
fn remux(path: &Path, remove: Option<&Stream>, add: Option<&Track>, out: &Path) -> Result<()> {
    let rows = probe(path)?;
    if let Some(old) = remove {
        ensure!(
            rows.iter()
                .any(|r| r.index == old.index && r.codec == old.codec),
            "{}",
            pick("Обновите список дорожек", "Refresh tracks")
        );
    }
    let dir = tempfile::tempdir()?;
    let mut c = ff()?;
    c.arg("-i").arg(path);
    if let Some(t) = add {
        let file = dir
            .path()
            .join(if t.ass { "edited.ass" } else { "edited.srt" });
        std::fs::write(&file, &t.text)?;
        c.arg("-i").arg(file);
    }
    c.args([
        "-map",
        "0:v", "-map", "0:a?", "-map", "0:s?",
        "-c",
        "copy",
        "-map_chapters",
        "0",
        "-map_metadata",
        "0",
    ]);
    if let Some(old) = remove {
        c.args(["-map", &format!("-0:{}", old.index)]);
    }
    let mut n = 0;
    for r in &rows {
        if remove.is_some_and(|s| s.index == r.index) {
            continue;
        }
        n += 1;
    }
    if add.is_some() {
        c.args(["-map", "1:s:0"]);
        if let Some(r) = remove {
            let flag = match (r.default, r.forced) {
                (true, true) => "default+forced",
                (true, false) => "default",
                (false, true) => "forced",
                _ => "0",
            };
            c.args([
                format!("-metadata:s:s:{n}"),
                format!("language={}", r.lang),
                format!("-metadata:s:s:{n}"),
                format!("title={}", r.title),
                format!("-disposition:s:{n}"),
                flag.into(),
            ]);
        }
    }
    run(c.args(["-c:s","mov_text","-movflags","+faststart","-f","mp4"]).arg(out))?;
    ensure!(
        probe(out)?.len() == n + usize::from(add.is_some()),
        "{}",
        pick("Ошибка проверки дорожек", "Track verification failed")
    );
    Ok(())
}
fn save(to: &Path, write: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let msg = pick("Выберите новое имя файла", "Choose a new file name");
    ensure!(!to.exists(), "{msg}");
    let tmp = tempfile::NamedTempFile::new_in(to.parent().context("folder")?)?.into_temp_path();
    write(&tmp)?;
    tmp.persist_noclobber(to).context(msg)?;
    Ok(())
}
fn target(path: &Path, ext: &str, suffix: &str) -> Option<PathBuf> {
    let name = format!("{}-{suffix}.{ext}", path.file_stem()?.to_string_lossy());
    let mut p = rfd::FileDialog::new()
        .set_file_name(name)
        .add_filter(ext, &[ext])
        .save_file()?;
    p.set_extension(ext);
    Some(p)
}

enum Done {
    List(Vec<Stream>),
    Edit(Track, Stream),
    Saved(PathBuf),
}
#[derive(Default)]
pub struct Panel {
    pub excluded: Vec<usize>,
    cache: Arc<std::sync::Mutex<Cache>>,
    rows: Option<Vec<Stream>>,
    rx: Option<mpsc::Receiver<Result<Done>>>,
    msg: String,
    draft: Option<Track>,
    replace: Option<Stream>,
}
impl Panel {
    fn start(&mut self, job: impl FnOnce() -> Result<Done> + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.msg.clear();
        std::thread::spawn(move || {
            let _ = tx.send(job());
        });
    }
    fn poll(&mut self) {
        let Some(rx) = &self.rx else { return };
        let result = match rx.try_recv() {
            Ok(v) => v,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err(anyhow::anyhow!(
                "{}",
                pick("Операция прервана", "Operation interrupted")
            )),
        };
        self.rx = None;
        match result {
            Ok(Done::List(v)) => self.rows = Some(v),
            Ok(Done::Edit(t, s)) => {
                self.draft = Some(t);
                self.replace = Some(s);
            }
            Ok(Done::Saved(p)) => {
                self.msg = format!("{} {}", pick("Сохранено", "Saved"), p.display())
            }
            Err(e) => self.msg = format!("{e:#}"),
        }
    }
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        path: &Path,
        linked: Option<&Track>,
        cursor: f64,
    ) -> Option<Arc<Track>> {
        self.poll();
        let mut apply = None;
        ui.heading(pick("Встроенные субтитры", "Embedded subtitles"));
        if self.rows.is_none() && self.rx.is_none() && self.msg.is_empty() {
            let p = path.to_owned();
            self.start(move || Ok(Done::List(probe(&p)?)));
        }
        if self.rx.is_some() {
            ui.spinner();
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
        ui.add_enabled_ui(self.rx.is_none(),|ui|{
            if self.rows.as_ref().is_some_and(Vec::is_empty){ui.weak(pick("Встроенных дорожек нет","No embedded tracks"));}
            ui.weak(pick("Вырезанные дорожки не попадут в экспорт. Исходник останется без изменений.","Cut tracks are excluded from export. The source stays unchanged."));
            if self.draft.is_none(){
                for row in self.rows.clone().unwrap_or_default(){
                    let cut=self.excluded.contains(&row.index);
                    let mut frame=egui::Frame::group(ui.style());
                    if cut {frame=frame.fill(egui::Color32::from_black_alpha(115));}
                    frame.show(ui,|ui|{
                        ui.add_enabled(!cut,egui::Label::new(egui::RichText::new(row.label()).strong()));
                        ui.horizontal_wrapped(|ui|{
                            if ui.add_enabled(!cut,egui::Button::new(format!("{} {}",pick("Извлечь","Extract"),row.ext().to_uppercase()))).clicked()
                                && let Some(to)=target(path,row.ext(),&format!("sub-{}",row.index)){
                                let p=path.to_owned();let s=row.clone();
                                let cache=self.cache.clone();
                                let rows=self.rows.clone().unwrap_or_default();
                                self.start(move||{
                                    let mut guard=cache.lock().map_err(|_|anyhow::anyhow!("Subtitle cache"))?;
                                    let file=guard.get(&p,&s,&rows)?;
                                    save(&to, |tmp| { std::fs::copy(&file,tmp)?; Ok(()) })?;
                                    Ok(Done::Saved(to))
                                });
                            }
                            if ui.add_enabled(!cut && row.ext()!="mks",egui::Button::new(pick("Изменить","Edit"))).clicked(){
                                let p=path.to_owned();let s=row.clone();
                                let cache=self.cache.clone();
                                let rows=self.rows.clone().unwrap_or_default();
                                self.start(move||{
                                    let mut guard=cache.lock().map_err(|_|anyhow::anyhow!("Subtitle cache"))?;
                                    let file=guard.get(&p,&s,&rows)?;
                                    Ok(Done::Edit(read_track(&file,&s)?,s))
                                });
                            }
                            if cut {
                                if ui.button(pick("Вернуть","Restore")).clicked(){
                                    self.excluded.retain(|&id|id!=row.index);
                                }
                            } else if ui.button(pick("Вырезать","Cut")).clicked(){
                                self.excluded.push(row.index);
                            }
                        });
                        if row.ext()=="mks"{ui.weak(pick("Этот формат не поддерживается при экспорте в MP4.","This format cannot be exported to MP4."));}
                    });
                }
                ui.horizontal_wrapped(|ui|{
                    if ui.button(pick("Создать SRT","Create SRT")).clicked(){
                        self.draft=Some(Track{name:"New.srt".into(),text:String::new(),count:0,ass:false});self.replace=None;self.msg.clear();
                    }
                    if let Some(t)=linked && ui.button(pick("Править подключённые","Edit linked")).clicked(){
                        self.draft=Some(t.clone());self.replace=None;self.msg.clear();
                    }
                    if ui.button(pick("Обновить","Refresh")).clicked(){self.rows=None;self.msg.clear();}
                });
            }
            if let Some(t)=&mut self.draft{
                ui.separator();ui.strong(&t.name);
                if !t.ass && ui.button(pick("Добавить реплику у курсора (+3 с)","Insert cue at playhead (+3 s)")).clicked(){
                    let ms=(cursor*1000.).round() as u64;
                    let num=t.text.matches("-->").count()+1;
                    t.text=format!("{}\n\n{num}\n{} --> {}\n{}",t.text.trim_end(),timestamp(ms,false),timestamp(ms+3000,false),pick("Текст","Text")).trim_start().to_owned();
                }
                ui.weak(pick("Измените текст и время. «Применить» подключит дорожку к предпросмотру и конвертации.","Edit text and timing. Apply links the track to preview and conversion."));
                ui.push_id(path,|ui|{
                    egui::ScrollArea::vertical().id_salt("draft").max_height(240.).show(ui,|ui|{
                        ui.add(egui::TextEdit::multiline(&mut t.text).desired_rows(7).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace));
                    });
                });
                let mut action=0;
                ui.horizontal_wrapped(|ui|{
                    if ui.button(pick("Применить","Apply")).clicked(){action=1;}
                    if ui.button(if t.ass{"ASS…"}else{pick("Экспорт SRT","Export SRT")}).clicked(){action=2;}
                    if self.replace.is_some() {
                        let (caption,hint)=
                        (pick("Заменить в копии MP4","Replace in MP4 copy"),
                         pick("Заменит выбранные субтитры отредактированными в новом MP4. Остальные дорожки сохранятся. Видео и звук копируются без перекодирования. Исходный файл останется без изменений.",
                              "Replace the selected subtitles in a new MP4. Other tracks are kept. Video and audio are copied without re-encoding. The original stays unchanged."))
                        ;
                        if ui.button(caption).on_hover_text(hint).clicked(){action=3;}
                    }
                    if ui.button(pick("Закрыть редактор","Close editor")).on_hover_text(pick("Несохранённые изменения будут потеряны","Discard unsaved edits")).clicked(){action=4;}
                });
                if action==4{self.draft=None;self.replace=None;self.msg.clear();}
                else if action==1 {
                    match validate(t) {
                        Err(e)=>self.msg=format!("{e:#}"),
                        Ok(track)=>{apply=Some(Arc::new(track));self.msg=pick("Применено","Applied").into();}
                    }
                } else if action==2 || action==3 {
                    let ext=if action==3{"mp4"}else if t.ass{"ass"}else{"srt"};
                    if let Some(to)=target(path,ext,"edited"){
                        let p=path.to_owned();
                        let old=self.replace.clone();
                        let draft=t.clone();
                        self.start(move||{
                            let track=validate(&draft)?;
                            save(&to,|tmp| if action==3 {
                                remux(&p,old.as_ref(),Some(&track),tmp)
                            } else {
                                Ok(std::fs::write(tmp,track.text.as_bytes())?)
                            })?;
                            Ok(Done::Saved(to))
                        });
                    }
                }
            }
        });
        if !self.msg.is_empty() {
            ui.label(&self.msg);
        }
        ui.separator();
        apply
    }
}
fn validate(t: &Track) -> Result<Track> {
    let mut copy = t.clone();
    copy.text = copy.text.replace("\r\n", "\n").replace('\r', "\n");
    let (body, count) = copy.clipped(u64::MAX)?;
    let expected = if t.ass {
        copy.text
            .lines()
            .filter(|l| l.trim_start().to_ascii_lowercase().starts_with("dialogue:"))
            .count()
    } else {
        copy.text.matches("-->").count()
    };
    ensure!(
        count > 0 && count == expected,
        "{}",
        pick(
            "Проверьте текст и время начала и конца реплик",
            "Check cue text and start/end times"
        )
    );
    copy.count = count;
    copy.text = body;
    Ok(copy)
}

#[test]
fn validate_cues() {
    let mut t = Track {
        name: "a.srt".into(),
        ass: false,
        count: 0,
        text: "1\n00:00:00,100 --> 00:00:01,000\nПривет".into(),
    };
    assert_eq!(validate(&t).unwrap().count, 1);
    t.text
        .push_str("\n\n2\n00:00:02,000 --> 00:00:01,000\nInvalid");
    assert!(validate(&t).is_err());
}
#[test]
#[ignore]
fn embedded_roundtrip() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let p = |s: &str| dir.path().join(s);
    let src = p("Клип с титрами.mp4");
    let file = p("first.srt");
    std::fs::write(&file, "1\n00:00:00,100 --> 00:00:00,900\nПривет\n")?;
    run(ff()?
        .args([
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=128x72:duration=1",
            "-f",
            "lavfi",
            "-i",
            "sine=duration=1",
            "-i",
        ])
        .arg(&file)
        .args([
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-map",
            "2:s",
            "-map",
            "2:s",
            "-metadata:s:s:0",
            "language=rus",
            "-c:v",
            "mpeg4",
            "-c:a",
            "aac",
            "-c:s",
            "mov_text",
        ])
        .arg(&src))?;
    let original = std::fs::read(&src)?;
    let rows = probe(&src)?;
    assert_eq!(rows.len(), 2);
    let exe=media::find_ffmpeg().unwrap();
    let probe_exe=media::find_ffprobe(Some(&exe)).unwrap();
    for (name,copy,excluded,count) in [
        ("one.mp4",true,vec![rows[1].index],1),
        ("none.mp4",true,vec![rows[1].index,rows[0].index],0),
        ("restored.mp4",true,vec![],2),
        ("encoded.mp4",false,vec![rows[1].index],1),
    ] {
        if !copy && media::encoder_available(&exe,"libx264").is_err(){continue;}
        let preset=crate::models::Preset{copy_video:copy,codec:"libx264".into(),excluded_subs:excluded,..Default::default()};
        media::run_encode(&exe,&probe_exe,&src,&preset,&p(name),&std::sync::atomic::AtomicBool::new(false),||{},|_,_|{})?;
        let kept=probe(&p(name))?;
        assert_eq!(kept.len(),count);
        if count==1 {assert_eq!(kept[0].lang,"rus");}
    }
    let mut cache = Cache::default();
    let first = cache.get(&src, &rows[0], &rows)?;
    let second = first.with_file_name(format!("{}.srt", rows[1].index));
    assert!(second.is_file());
    assert_eq!(cache.get(&src, &rows[1], &rows)?, second);
    let mut t = read_track(&first, &rows[0])?;
    assert!(t.text.contains("Привет"));
    t.text = t.text.replace("Привет", "Исправлено");
    let dst = p("copy.mp4");
    save(&dst, |tmp| {
        remux(&src, Some(&rows[0]), Some(&validate(&t)?), tmp)
    })?;
    let after = probe(&dst)?;
    assert_eq!(after.len(), 2);
    assert_eq!(after[1].lang, "rus");
    assert!(load(&dst, &after[1])?.text.contains("Исправлено"));
    assert!(load(&dst, &after[0])?.text.contains("Привет"));
    let clean = p("removed.mp4");
    remux(&dst, Some(&after[1]), None, &clean)?;
    assert_eq!(probe(&clean)?.len(), 1);
    let bare = p("bare.mp4");
    remux(&clean, Some(&probe(&clean)?[0]), None, &bare)?;
    assert!(probe(&bare)?.is_empty());
    let added = p("added.mp4");
    remux(&bare, None, Some(&t), &added)?;
    assert_eq!(probe(&added)?.len(), 1);
    let ass = p("styled.ass");
    run(ff()?.arg("-i").arg(&file).args(["-c:s", "ass"]).arg(&ass))?;
    let styled = p("styled.mp4");
    remux(
        &bare,
        None,
        Some(&Track::load(&ass)?.as_ref().clone()),
        &styled,
    )?;
    let ass_track = load(&styled, &probe(&styled)?[0])?;
    assert!(!ass_track.ass && ass_track.text.contains("Привет"));
    assert!(save(&src, |_| Ok(())).is_err());
    assert_eq!(std::fs::read(&src)?, original);
    Ok(())
}
