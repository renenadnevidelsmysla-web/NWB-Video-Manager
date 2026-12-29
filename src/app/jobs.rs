use super::*;
use crate::settings::pick;

#[derive(Default)]
pub(super) struct View {
    filter: usize,
    query: String,
    pub review: usize,
}

pub(super) fn pending(t: &QueueTask) -> bool {
    matches!(t.status.as_str(), "В очереди" | "Ожидает")
}
pub(super) fn failed(t: &QueueTask) -> bool {
    matches!(t.status.as_str(), "Ошибка" | "Остановлено")
}
pub(super) fn retry(t: &mut QueueTask) {
    if failed(t) {
        *t = QueueTask::new(t.source.clone(), t.preset.clone());
    }
}

fn group(t: &QueueTask) -> usize {
    if pending(t) {
        1
    } else if failed(t) {
        4
    } else if t.status == "Обработка" {
        2
    } else {
        3
    }
}

impl View {
    pub fn reset_search(&mut self) {
        self.filter = 0;
        self.query.clear();
    }
    pub fn matches(&self, queue: &[QueueTask]) -> Vec<usize> {
        let q = self.query.trim().to_lowercase();
        queue
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                (self.filter == 0 || self.filter == group(t))
                    && (q.is_empty()
                        || t.source.to_string_lossy().to_lowercase().contains(&q)
                        || t.preset.name.to_lowercase().contains(&q)
                        || t.result.to_lowercase().contains(&q))
            })
            .map(|(i, _)| i)
            .collect()
    }
}

impl NwbVideoApp {
    pub(super) fn review_deletion(&mut self, ctx: &egui::Context) {
        if self.jobs.review == 0 {
            return;
        }
        egui::Modal::new(egui::Id::unique("confirm-source-removal")).show(ctx,|ui|{
            ui.set_max_width(465.);
            ui.heading(pick("Удалять исходники после обработки?","Delete originals after processing?"));
            ui.colored_label(crate::palette::warning(),format!("{}  {}",pick("Заданий с удалением","Jobs with deletion enabled"),self.jobs.review));
            ui.label(pick("После успешной обработки программа удалит оригиналы без корзины. Файлы, которые используются повторно в этом запуске, останутся на диске.","Successful jobs permanently delete their originals. Inputs used more than once in this run are kept."));
            if ui.button(pick("Начать и сохранить оригиналы","Start and keep originals")).clicked(){
                self.jobs.review=0; self.try_start(Some(false));
            }
            if ui.button(pick("Начать с удалением","Start with deletion")).clicked(){
                self.jobs.review=0;self.try_start(Some(true));
            }
            if ui.button(crate::settings::text("Отмена")).clicked() || ui.input(|i|i.key_pressed(egui::Key::Escape)){self.jobs.review=0;}
        });
    }

    pub(super) fn update_job(&mut self, index: usize, first: bool) {
        if self.worker.is_some() {
            return;
        }
        if first {
            if let Some(pos) = self.queue.iter().position(pending)
                && pos < index
                && pending(&self.queue[index])
            {
                self.queue[pos..=index].rotate_right(1);
            }
        } else {
            self.queue_selected.remove(&self.queue[index].id);
            retry(&mut self.queue[index]);
        }
        self.dirty = true;
        self.jobs.reset_search();
    }

    pub(super) fn queue_dashboard(&mut self, ui: &mut egui::Ui) {
        let mut counts = [self.queue.len(), 0, 0, 0, 0];
        for t in &self.queue {
            counts[group(t)] += 1;
        }
        let labels = [
            pick("Все", "All"),
            pick("Ожидают", "Waiting"),
            pick("В работе", "Running"),
            pick("Готово и пропуски", "Done / skipped"),
            pick("Требуют внимания", "Needs attention"),
        ];
        crate::interface::card(ui).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (i, label) in labels.iter().enumerate() {
                    let mut text = RichText::new(format!("{label}  {}", counts[i])).strong();
                    if i == 4 && counts[i] > 0 {
                        text = text.color(crate::palette::warning());
                    }
                    ui.selectable_value(&mut self.jobs.filter, i, text);
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.jobs.query)
                        .desired_width(220.)
                        .hint_text(pick("Файл, пресет или ошибка", "File, preset or error")),
                );
                if (self.jobs.filter != 0 || !self.jobs.query.is_empty())
                    && ui.small_button(pick("Сбросить", "Reset")).clicked()
                {
                    self.jobs.reset_search();
                }
                if counts[1] + counts[2] == 0
                    && counts[0] > 0
                    && self.worker.is_none()
                    && !self.input_paths.is_empty()
                    && ui
                        .button(pick(
                            "Добавить текущий список заново",
                            "Queue imported files again",
                        ))
                        .clicked()
                {
                    self.begin_queue_batch();
                    self.jobs.reset_search();
                }
            });
        });
    }
}

#[test]
fn filters_keep_real_indices_and_retry_is_local() {
    let mut tasks: Vec<_> = ["first", "ВТОРОЙ", "third"]
        .into_iter()
        .map(|s| QueueTask::new(s.into(), Default::default()))
        .collect();
    tasks[0].status = "Готово".into();
    tasks[1].status = "Ошибка".into();
    tasks[1].result = "Unsupported stream".into();
    let mut v = View {
        filter: 4,
        query: "вто".into(),
        ..Default::default()
    };
    assert_eq!(v.matches(&tasks), [1]);
    v.query = "STREAM".into();
    assert_eq!(v.matches(&tasks), [1]);
    let old_id = tasks[1].id.clone();
    retry(&mut tasks[1]);
    assert_ne!(old_id, tasks[1].id);
    assert!(pending(&tasks[1]) && tasks[1].result.is_empty() && v.matches(&tasks).is_empty());
    assert_eq!(tasks[0].status, "Готово");
}

#[test]
fn large_queue_renders_visible_rows_and_reorders() {
    let ctx = egui::Context::default();
    let mut app = NwbVideoApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
    let dir = tempfile::tempdir().unwrap();
    app.config_dir = dir.path().to_owned();
    app.queue = (0..10000)
        .map(|i| QueueTask::new(format!("movie-{i}.mp4").into(), Preset::default()))
        .collect();
    app.update_job(9999, true);
    assert_eq!(app.queue[0].source, PathBuf::from("movie-9999.mp4"));
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            Vec2::new(1360., 900.),
        )),
        ..Default::default()
    };
    let mut out = ctx.run_ui(input.clone(), |ui| app.draw_queue_tab(ui));
    out.textures_delta.clear();
    let titles = out
        .shapes
        .iter()
        .filter(
            |s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text().starts_with("movie-")),
        )
        .count();
    assert!((1..30).contains(&titles));
    app.jobs.query = "movie-9998.mp4".into();
    let mut out = ctx.run_ui(input, |ui| app.draw_queue_tab(ui));
    out.textures_delta.clear();
    assert!(
        out.shapes
            .iter()
            .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="movie-9998.mp4"))
    );
}

#[test]
fn rejected_automatic_start_does_not_freeze_a_preset() {
    let ctx = egui::Context::default();
    let mut app = NwbVideoApp::new(&eframe::CreationContext::_new_kittest(ctx));
    let dir = tempfile::tempdir().unwrap();
    app.config_dir = dir.path().to_owned();
    app.queue.clear();
    app.input_paths.push("input.mp4".into());
    app.preset.prefix = "..//".into();
    app.start_queue();
    assert!(app.queue.is_empty() && app.worker.is_none());
    app.preset.prefix = "new-".into();
    app.fill_empty_queue();
    assert_eq!(app.queue[0].preset.prefix, "new-");
}

pub(super) fn savings(input:u64,output:u64)->String{
    if input==0 || output==0 {return "—".into();}
    let delta=input.abs_diff(output);
    let pct=100.*delta as f64/input as f64;
    let label=if output>input {pick("Рост","Larger")}else{pick("Экономия","Saved")};
    format!("{label}  {} ({pct:.1}%)",media::size_text(delta))
}

#[test]
fn accurate_savings(){
    assert!(savings(4096,1024).contains("75.0%"));
    assert!(savings(4096,5120).contains("25.0%"));
    assert_eq!(savings(0,0),"—");
}
