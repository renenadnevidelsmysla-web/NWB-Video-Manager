use super::*;
use crate::settings::pick;

impl NwbVideoApp {
    pub(super) fn activate(&mut self, index: usize) {
        self.active = index;
        let src = self.input_paths.get(index);
        self.preset.preview_frame_index =
            src.and_then(|p| self.frames.get(p)).copied().unwrap_or(0);
        self.audio_player = Default::default();
        self.compare.poll(src);
        self.source_query.clear();
        self.invalidate_estimate();
    }

    pub(super) fn source_bar(&mut self, ui: &mut egui::Ui) {
        let Some(path) = self.input_paths.get(self.active).cloned() else {
            return;
        };
        let count = self.input_paths.len();
        let mut next = self.active;
        let accent = crate::palette::current().accent;
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!(
                    "{}  {} / {}",
                    pick("Видео", "Video"),
                    self.active + 1,
                    count
                ))
                .color(accent)
                .strong(),
            );
            if crate::interface::navigate(ui,self.active>0,false)
                .on_hover_text(pick("Предыдущее видео", "Previous video"))
                .clicked()
            {
                next -= 1;
            }
            let width = (ui.available_width() * 0.55).clamp(165., 510.);
            egui::ComboBox::from_id_salt("active-source")
                .width(width)
                .truncate()
                .selected_text(path.file_name().unwrap_or_default().to_string_lossy())
                .show_ui(ui, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.source_query)
                            .desired_width(width - 20.)
                            .hint_text(pick(
                                "Поиск по имени или папке",
                                "Search by name or folder",
                            )),
                    );
                    let query = self.source_query.trim().to_lowercase();
                    let results: Vec<_> = self
                        .input_paths
                        .iter()
                        .enumerate()
                        .filter(|(_, p)| {
                            query.is_empty() || p.to_string_lossy().to_lowercase().contains(&query)
                        })
                        .collect();
                    if results.is_empty() {
                        ui.weak(pick("Совпадений нет", "No matches"));
                    }
                    let row_height = ui.spacing().interact_size.y.max(
                        ui.text_style_height(&egui::TextStyle::Button)
                            + 2. * ui.spacing().button_padding.y,
                    );
                    egui::ScrollArea::vertical()
                        .id_salt("sources")
                        .max_height(190.)
                        .show_rows(ui, row_height, results.len(), |ui, range| {
                            for &(i, p) in &results[range] {
                                let mark = if self.tracks.contains_key(p)
                                    || self.edits.get(p).is_some_and(|e| {
                                        !e.cuts.is_empty() || e.studio.fx != Default::default()
                                    }) {
                                    " •"
                                } else {
                                    ""
                                };
                                let title = format!(
                                    "{}   {}{mark}",
                                    i + 1,
                                    p.file_name().unwrap_or_default().to_string_lossy()
                                );
                                if ui
                                    .add(
                                        egui::Button::selectable(i == self.active, title)
                                            .truncate(),
                                    )
                                    .on_hover_text(p.display().to_string())
                                    .clicked()
                                {
                                    next = i;
                                    self.source_query.clear();
                                    ui.close();
                                }
                            }
                        });
                })
                .response
                .on_hover_text(path.display().to_string());
            if crate::interface::navigate(ui,self.active+1<count,true)
                .on_hover_text(pick("Следующее видео", "Next video"))
                .clicked()
            {
                next += 1;
            }
            let cuts = self.edits.get(&path).map_or(0, |e| e.cuts.len());
            if cuts > 0 {
                ui.strong(format!("{}  {cuts}", pick("Вырезы", "Cuts")));
            }
            if !self.preset.output_format.animation() && let Some(tracks) = self.tracks.get(&path) {
                ui.strong(format!(
                    "{}  {}",
                    pick("Субтитры", "Subtitles"),
                    tracks.len()
                ));
            }
            if let Some(frame) = self.frames.get(&path) {
                ui.weak(format!("{}  #{}", pick("Превью", "Cover"), frame + 1));
            }
            if count > 1
                && self.worker.is_none()
                && self.preview_picker.is_none()
                && ui
                    .small_button(pick("В очередь только это видео", "Queue this video only"))
                    .clicked()
            {
                if self.conflicts(true) {
                    return;
                }
                let source = path.clone();
                self.enqueue(source, self.preset.clone());
                self.status = pick(
                    "Выбранное видео добавлено в очередь",
                    "Selected video added to the queue",
                )
                .into();
            }
        });
        if next != self.active {
            self.activate(next);
        }
    }
}

impl NwbVideoApp {
    pub(super) fn output_plan(&mut self, ui: &mut egui::Ui) {
        let Some(source) = self.input_paths.get(self.active) else {
            return;
        };
        let mut preset = self.preset.clone();
        crate::batch::apply_tree(&mut preset, source, self.roots.get(source));
        let (dir, name) = media::output_plan(source, &preset);
        let cuts = self.edits.get(source).is_some_and(|e| !e.cuts.is_empty());
        let mode = if preset.output_format==OutputFormat::Gif {
            "GIF89a · CPU".into()
        } else if !preset.copy_video {
            format!(
                "{}   ·   CQ {}",
                crate::hardware::label(&preset.codec),
                preset.cq
            )
        } else if cuts && preset.smart {
            "Smart Rendering".into()
        } else if cuts {
            pick("Монтаж по ключевым кадрам", "Keyframe cuts").to_owned()
        } else {
            pick("Копирование", "Stream copy").to_owned()
        };
        let theme = crate::palette::current();
        egui::Frame::new()
            .fill(theme.input)
            .corner_radius(8)
            .inner_margin(9)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(preset.output_format.label()).color(theme.accent).strong());
                    ui.strong(mode);
                    if self.worker.is_none() && ui.small_button(pick("Папка…", "Folder…")).clicked()
                    {
                        if let Some(folder) = FileDialog::new().pick_folder() {
                            self.preset.output_dir = folder.to_string_lossy().into_owned();
                            self.preset.save_to_source_folder = false;
                        }
                    }
                });
                ui.add(egui::Label::new(format!("{name}.{}",preset.output_format.ext())).truncate())
                    .on_hover_text(pick(
                        "Если имя занято, программа добавит номер.",
                        "If this name is taken, a number will be added.",
                    ));
                ui.add(
                    egui::Label::new(RichText::new(dir.display().to_string()).weak()).truncate(),
                )
                .on_hover_text(dir.display().to_string());
            });
    }
}
