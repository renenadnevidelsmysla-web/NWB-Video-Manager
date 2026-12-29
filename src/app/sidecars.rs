use super::*;
use crate::{settings::pick, subtitles::Track};

struct Match {
    source: PathBuf,
    file: PathBuf,
    track: Arc<Track>,
    selected: bool,
}
#[derive(Default)]
struct Report {
    rows: Vec<Match>,
    errors: usize,
}
#[derive(Default)]
pub(super) struct Search {
    work: Option<Receiver<Report>>,
    found: Option<Report>,
}

fn search(paths: Vec<PathBuf>) -> Report {
    let mut result = Report::default();
    let mut folders: HashMap<PathBuf, HashMap<String, Option<PathBuf>>> = HashMap::new();
    for path in paths {
        let (Some(dir), Some(stem)) = (path.parent(), path.file_stem().and_then(|s| s.to_str()))
        else {
            continue;
        };
        folders
            .entry(dir.to_owned())
            .or_default()
            .entry(stem.to_lowercase())
            .and_modify(|p| *p = None)
            .or_insert(Some(path));
    }
    for (folder, videos) in folders {
        let Ok(entries) = fs::read_dir(folder) else {
            result.errors += 1;
            continue;
        };
        for entry in entries.flatten() {
            let file = entry.path();
            if !file
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("srt") || s.eq_ignore_ascii_case("ass"))
                || !entry.file_type().is_ok_and(|t| t.is_file())
            {
                continue;
            }
            let Some(name) = file.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let key = name.to_lowercase();
            let mut stem = key.as_str();
            while !videos.contains_key(stem) {
                let Some((base, suffix)) = stem.rsplit_once('.') else {
                    break;
                };
                if !matches!(suffix, "forced" | "sdh" | "cc" | "default")
                    && !((2..=3).contains(&suffix.len())
                        && suffix.bytes().all(|c| c.is_ascii_alphabetic()))
                {
                    break;
                }
                stem = base;
            }
            if let Some(Some(path)) = videos.get(stem) {
                match Track::load(&file) {
                    Ok(track) => result.rows.push(Match {
                        source: path.clone(),
                        file,
                        track,
                        selected: true,
                    }),
                    Err(_) => result.errors += 1,
                }
            }
        }
    }
    result
        .rows
        .sort_by(|a, b| (&a.source, &a.file).cmp(&(&b.source, &b.file)));
    result
}

impl NwbVideoApp {
    pub(super) fn find_sidecars(&mut self, ui: &mut egui::Ui) {
        if self.sidecars.work.is_some() {
            ui.spinner();
            return;
        }
        if ui
            .button(pick(
                "Найти субтитры для всех видео",
                "Find subtitles for all videos",
            ))
            .on_hover_text("clip.mp4  →  clip.srt, clip.ru.ass, clip.en.sdh.srt")
            .clicked()
        {
            let (tx, rx) = mpsc::channel();
            let paths = self.input_paths.clone();
            self.sidecars.work = Some(rx);
            thread::spawn(move || {
                let _ = tx.send(search(paths));
            });
        }
    }

    pub(super) fn review_sidecars(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.sidecars.work {
            match rx.try_recv() {
                Ok(mut report) => {
                    let current: HashSet<_> = self.input_paths.iter().collect();
                    report.rows.retain(|m| {
                        current.contains(&m.source)
                            && !self
                                .tracks
                                .get(&m.source)
                                .is_some_and(|r| r.contains(&m.track))
                    });
                    self.sidecars.found = Some(report);
                    self.sidecars.work = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.sidecars.work = None;
                    self.status = pick("Поиск прерван", "Search interrupted").into();
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let Some(mut found) = self.sidecars.found.take() else {
            return;
        };
        let mut accept = false;
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("subtitle-matches")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 60.).clamp(280., 640.));
            ui.heading(pick("Субтитры рядом с видео", "Subtitles next to videos"));
            if found.errors > 0 {
                ui.colored_label(
                    crate::palette::warning(),
                    format!(
                        "{}  {}",
                        pick("Не удалось прочитать", "Could not read"),
                        found.errors
                    ),
                );
            }
            if found.rows.is_empty() {
                ui.label(pick(
                    "Новых совпадений нет. Проверьте имена файлов и папки.",
                    "No new matches. Check filenames and folders.",
                ));
            } else {
                ui.horizontal(|ui| {
                    for (title, state) in [
                        (pick("Выбрать все", "Select all"), true),
                        (pick("Снять все", "Clear selection"), false),
                    ] {
                        if ui.button(title).clicked() {
                            for m in &mut found.rows {
                                m.selected = state;
                            }
                        }
                    }
                });
                let height = ui.spacing().interact_size.y.max(
                    ui.text_style_height(&egui::TextStyle::Button)
                        + 2. * ui.spacing().button_padding.y,
                );
                egui::ScrollArea::vertical()
                    .max_height(ctx.content_rect().height() * 0.48)
                    .show_rows(ui, height, found.rows.len(), |ui, range| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                        for m in &mut found.rows[range] {
                            let text = format!(
                                "{}   →   {}",
                                m.source.file_name().unwrap_or_default().to_string_lossy(),
                                m.track.name
                            );
                            ui.add(egui::Checkbox::new(&mut m.selected, text))
                                .on_hover_text(m.file.display().to_string());
                        }
                    });
            }
            ui.horizontal(|ui| {
                let count = found.rows.iter().filter(|r| r.selected).count();
                accept = ui
                    .add_enabled(
                        count > 0,
                        egui::Button::new(format!("{}  {count}", pick("Добавить", "Add"))),
                    )
                    .clicked();
                cancel = ui.button(crate::settings::text("Отмена")).clicked()
                    || ui.input(|i| i.key_pressed(egui::Key::Escape));
            });
        });
        if accept {
            for m in found.rows.into_iter().filter(|m| m.selected) {
                let tracks = self.tracks.entry(m.source).or_default();
                if !tracks.contains(&m.track) {
                    tracks.push(m.track);
                }
            }
            if self.preset.copy_video {
                self.preset.subtitles.soft = true;
            }
            self.invalidate_estimate();
        } else if !cancel {
            self.sidecars.found = Some(found);
        }
    }
}

#[test]
fn language_suffix_exact_match_and_ambiguity() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    for file in [
        "clip.srt",
        "clip.en.SRT",
        "clip.ru.sdh.srt",
        "clip.2.srt",
        "a.srt",
        "other.srt",
    ] {
        fs::write(p.join(file), "1\n00:00:00,000 --> 00:00:02,000\nTest\n").unwrap();
    }
    let report = search(
        ["clip.mp4", "clip.en.mkv", "a.mp4", "a.mkv"]
            .map(|v| p.join(v))
            .into(),
    );
    assert_eq!(report.rows.len(), 3);
    assert_eq!(
        report
            .rows
            .iter()
            .filter(|m| m.source == p.join("clip.mp4"))
            .count(),
        2
    );
    assert_eq!(
        report
            .rows
            .iter()
            .find(|m| m.file == p.join("clip.en.SRT"))
            .unwrap()
            .source,
        p.join("clip.en.mkv")
    );
}
