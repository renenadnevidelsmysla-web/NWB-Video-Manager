use super::*;
use crate::{audio, edit, settings::pick, studio, subtitles};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

const LIMIT: u64 = 128 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Clip {
    source: PathBuf,
    root: Option<PathBuf>,
    frame: Option<usize>,
    cuts: Vec<edit::Span>,
    marks: Vec<f64>,
    fx: studio::Fx,
    subtitles: Vec<subtitles::Track>,
    audio: Option<(bool, Vec<audio::Track>)>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Project {
    nwb_project: u32,
    preset: Preset,
    active: usize,
    clips: Vec<Clip>,
}

pub(super) struct Pending {
    data: Project,
    missing: Vec<usize>,
    issue: String,
}

impl Project {
    fn capture(app: &NwbVideoApp) -> Self {
        let mut preset = app.preset.clone();
        preset.delete_source_after = false;
        let clips = app
            .input_paths
            .iter()
            .map(|source| {
                let e = app.edits.get(source);
                Clip {
                    source: source.clone(),
                    root: app.roots.get(source).cloned(),
                    frame: app.frames.get(source).copied(),
                    cuts: e.map(|e| e.cuts.clone()).unwrap_or_default(),
                    marks: e.map(|e| e.studio.marks.clone()).unwrap_or_default(),
                    fx: e.map(|e| e.studio.fx.clone()).unwrap_or_default(),
                    subtitles: app
                        .tracks
                        .get(source)
                        .into_iter()
                        .flatten()
                        .map(|s| (**s).clone())
                        .collect(),
                    audio: app
                        .audio
                        .get(source)
                        .filter(|a| a.changed || a.mix)
                        .map(|a| (a.mix, a.rows.clone())),
                }
            })
            .collect();
        Self {
            nwb_project: 1,
            preset,
            active: app.active,
            clips,
        }
    }

    fn save(&self, path: &Path) -> Result<()> {
        ensure!(
            path.extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("nwb")),
            "{}",
            pick("Выберите расширение .nwb", "Choose a .nwb file")
        );
        let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
        {
            use std::io::Write;
            let mut out = std::io::BufWriter::new(&mut file);
            serde_json::to_writer(&mut out, self)?;
            out.flush()?;
        }
        ensure!(
            file.as_file().metadata()?.len() <= LIMIT,
            "{}",
            pick("Проект превышает 128 МБ", "Project exceeds 128 MB")
        );
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    }

    fn read(path: &Path) -> Result<Pending> {
        let file = fs::File::open(path)?;
        let invalid = pick(
            "Не удалось прочитать этот формат проекта",
            "Unsupported or invalid project file",
        );
        let meta = file.metadata()?;
        ensure!(meta.is_file() && meta.len() <= LIMIT, "{invalid}");
        let mut data: Project = serde_json::from_reader(std::io::BufReader::new(file))?;
        ensure!(
            data.nwb_project == 1 && data.active < data.clips.len(),
            "{invalid}"
        );
        let p = &mut data.preset;
        p.normalize();
        p.delete_source_after = false;
        p.extra_tracks.clear();
        ensure!(
            !p.prefix.contains(['/', '\\']) && !p.suffix.contains(['/', '\\']),
            "{invalid}"
        );
        let mut missing = Vec::new();
        let mut paths = HashSet::new();
        for (i, c) in data.clips.iter_mut().enumerate() {
            ensure!(
                paths.insert(c.source.clone()) && c.source.is_absolute(),
                "{invalid}"
            );
            ensure!(
                c.frame.is_none_or(|f| f < 30) && c.fx.rot < 4 && (0.5..=2.).contains(&c.fx.speed),
                "{invalid}"
            );
            ensure!(
                c.cuts.iter().all(|&(a, b)| a >= 0. && b > a) && c.marks.iter().all(|&m| m > 0.),
                "{invalid}"
            );
            c.cuts = edit::merged(std::mem::take(&mut c.cuts));
            c.marks.sort_by(f64::total_cmp);
            c.marks.dedup();
            if !c.source.is_file() {
                missing.push(i);
            }
        }
        Ok(Pending {
            data,
            missing,
            issue: String::new(),
        })
    }

    fn apply(self, app: &mut NwbVideoApp) {
        app.stop_estimate_and_wait();
        app.player = Default::default();
        app.compare = Default::default();
        app.sidecars = Default::default();
        app.input_paths.clear();
        app.input_selected.clear();
        app.roots.clear();
        app.audio.clear();
        app.edits.clear();
        app.frames.clear();
        app.tracks.clear();
        app.softsubs.clear();
        app.estimate_cache.clear();
        app.selected_watermark = None;
        app.auto.close();app.auto.matched.clear();
        app.before_animation = None;
        app.preset = self.preset;
        // Project settings are a draft. Saving one must never overwrite a local preset.
        app.current_preset = app.presets.len();
        for c in self.clips {
            let path = c.source;
            if let Some(root) = c.root {
                app.roots.insert(path.clone(), root);
            }
            if let Some(frame) = c.frame {
                app.frames.insert(path.clone(), frame);
            }
            if let Some((mix, rows)) = c.audio {
                app.audio
                    .insert(path.clone(), audio::Panel::restore(rows, mix));
            }
            if !c.subtitles.is_empty() {
                app.tracks.insert(
                    path.clone(),
                    c.subtitles.into_iter().map(Arc::new).collect(),
                );
            }
            if !c.cuts.is_empty() || !c.marks.is_empty() || c.fx != Default::default() {
                let e = app.edits.entry(path.clone()).or_default();
                e.cuts = c.cuts;
                e.studio.fx = c.fx;
                e.studio.marks = c.marks;
            }
            app.input_paths.push(path);
        }
        app.depth_refresh = true;
        app.activate(self.active);
        app.tab = MainTab::Convert;
        app.status = pick(
            "Проект открыт. Очередь сохранена без изменений.",
            "Project opened. Your queue is unchanged.",
        )
        .into();
    }
}

impl NwbVideoApp {
    pub(super) fn project_menu(&mut self, ui: &mut egui::Ui) {
        let enabled = self.worker.is_none()
            && self.scans.is_empty()
            && !self.auto.busy()
            && !self.compare.busy()
            && self.preview_picker.is_none()
            && self.watermark_editor.is_none()
            && self.new_preset_dialog.is_none()
            && !self.delete_preset_confirmation;
        let keys = enabled && crate::player::shortcuts(ui);
        let mut save = keys
            && !self.input_paths.is_empty()
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S));
        let mut open =
            keys && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::O));
        ui.add_enabled_ui(enabled, |ui| {
            ui.menu_button(
                RichText::new(pick("Проект", "Project")).strong(),
                |ui| {
                    if ui
                        .button(pick("Открыть проект…   Ctrl+O", "Open project…   Ctrl+O"))
                        .clicked()
                    {
                        open = true;
                        ui.close();
                    }
                    if ui
                        .add_enabled(
                            !self.input_paths.is_empty(),
                            egui::Button::new(pick(
                                "Сохранить проект…   Ctrl+S",
                                "Save project…   Ctrl+S",
                            )),
                        )
                        .clicked()
                    {
                        save = true;
                        ui.close();
                    }
                },
            );
        });
        let dialog = || FileDialog::new().add_filter("NWB Video Manager", &["nwb"]);
        if save && let Some(mut file) = dialog().set_file_name("Project.nwb").save_file() {
            if file.extension().is_none() {
                file.set_extension("nwb");
            }
            self.status = match Project::capture(self).save(&file) {
                Ok(()) => format!(
                    "{}  {}",
                    pick("Проект сохранён", "Project saved"),
                    file.display()
                ),
                Err(e) => format!(
                    "{}  {e}",
                    pick("Ошибка сохранения", "Could not save project")
                ),
            };
        } else if open && let Some(file) = dialog().pick_file() {
            match Project::read(&file) {
                Ok(data) => self.pending_project = Some(data),
                Err(e) => {
                    self.status =
                        format!("{}  {e}", pick("Ошибка открытия", "Could not open project"))
                }
            }
        }
    }

    pub(super) fn review_project(&mut self, ctx: &egui::Context) {
        let Some(mut pending) = self.pending_project.take() else {
            return;
        };
        let mut load = false;
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("project-open")).show(ctx,|ui|{
            ui.set_max_width(505.);
            ui.heading(pick("Открыть проект?","Open project?"));
            ui.label(format!("{}  {}  ·  {}",pick("Видео","Videos"),pending.data.clips.len(),pending.data.preset.name));
            ui.label(pick("Заменятся текущий список и несохранённые правки. Очередь не изменится. Открывайте только доверенные проекты.","This replaces imported videos and unsaved edits. Your queue stays unchanged. Only open projects you trust."));
            if !pending.missing.is_empty(){
                ui.colored_label(crate::palette::warning(),pick("Укажите новое расположение исходников","Locate missing originals"));
                let mut located=None;
                egui::ScrollArea::vertical().max_height(190.).show(ui,|ui|{
                    for &index in &pending.missing {
                        ui.horizontal(|ui|{
                            let src=&pending.data.clips[index].source;
                            if ui.button(pick("Найти…","Locate…")).clicked()
                                && let Some(p)=FileDialog::new().add_filter("Video",VIDEO_EXTENSIONS).pick_file(){
                                if pending.data.clips.iter().any(|c|c.source==p){
                                    pending.issue=pick("Файл уже есть в списке","File already listed").into();
                                }else if p.is_file(){located=Some((index,p));}
                            }
                            ui.add(egui::Label::new(src.display().to_string()).truncate()).on_hover_text(src.display().to_string());
                        });
                    }
                });
                if let Some((i,p))=located{
                    pending.data.clips[i].source=p;pending.data.clips[i].root=None;
                    pending.missing.retain(|n|*n!=i);pending.issue.clear();
                }
                if !pending.issue.is_empty(){ui.label(&pending.issue);}
            }
            ui.horizontal(|ui|{
                load=ui.add_enabled(pending.missing.is_empty(),egui::Button::new(pick("Открыть","Open"))).clicked();
                cancel=ui.button(crate::settings::text("Отмена")).clicked()||ui.input(|i|i.key_pressed(egui::Key::Escape));
            });
        });
        if load {
            pending.data.apply(self);
        } else if !cancel {
            self.pending_project = Some(pending);
        }
    }
}

#[test]
fn roundtrip_and_missing_media() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = NwbVideoApp::new(&eframe::CreationContext::_new_kittest(
        egui::Context::default(),
    ));
    app.config_dir = dir.path().to_owned();
    let a = dir.path().join("a.mp4");
    let b = dir.path().join("б.mp4");
    for p in [&a, &b] {
        fs::write(p, b"fake").unwrap();
    }
    app.import(vec![(a.clone(), None), (b.clone(), None)]);
    assert_eq!(app.active, 1);
    app.preset.delete_source_after = true;
    app.frames.insert(b.clone(), 14);
    app.frames.insert(a.clone(), 5);
    app.edits.entry(a.clone()).or_default().cuts.push((1., 2.));
    app.edits
        .entry(b.clone())
        .or_default()
        .studio
        .marks
        .push(4.);
    app.audio.insert(
        b.clone(),
        audio::Panel::restore(
            vec![audio::Track {
                alias: "Mic".into(),
                enabled: false,
                ..Default::default()
            }],
            true,
        ),
    );
    app.tracks.insert(
        b.clone(),
        vec![Arc::new(subtitles::Track {
            name: "line".into(),
            text: "example".into(),
            ass: false,
            count: 1,
        })],
    );
    app.fill_empty_queue();
    let f = dir.path().join("test.nwb");
    Project::capture(&app).save(&f).unwrap();
    app.activate(0);
    assert_eq!(app.preset.preview_frame_index, 5);
    let data = Project::read(&f).unwrap();
    assert!(data.missing.is_empty());
    data.data.apply(&mut app);
    assert_eq!(app.active, 1);
    assert_eq!(app.preset.preview_frame_index, 14);
    assert_eq!(app.edits[&a].cuts, [(1., 2.)]);
    assert_eq!(app.edits[&b].studio.marks, [4.]);
    assert_eq!(app.tracks[&b][0].text, "example");
    assert_eq!(app.audio[&b].rows[0].alias, "Mic");
    assert!(app.audio[&b].mix && !app.audio[&b].rows[0].enabled);
    assert!(!app.preset.delete_source_after);
    assert_eq!(app.queue.len(), 2);
    fs::remove_file(&b).unwrap();
    assert_eq!(Project::read(&f).unwrap().missing, [1]);
    app.input_selected.insert(b);
    app.remove_selected_inputs();
    assert_eq!(app.preset.preview_frame_index, 5);
    assert!(app.tracks.is_empty());
    assert!(app.audio.is_empty());
}
