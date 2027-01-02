use super::*;
use crate::settings::pick;

#[derive(Default)]
pub(super) struct View {
    filter: usize,
    query: String,
    pub review: usize,
    pub clear_all: bool,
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

impl NwbVideoApp {
    fn clear_jobs(&mut self) {
        if self.worker.is_some() { return; }
        self.jobs = View::default();
        self.queue.clear();
        self.queue_selected.clear();
        self.monitor.shutdown = false;
        self.recovery = false;
        self.dirty = true;
        self.save_queue();
    }

    fn dismiss_recovery(&mut self) {
        self.recovery = false;
        for t in &mut self.queue { t.active_run = false; }
        self.dirty = true;
    }

    pub(super) fn render_dialogs(&mut self, ctx: &egui::Context) {
        if self.confirm_exit || self.stopping_for_exit {
            egui::Modal::new(egui::Id::unique("render-exit")).show(ctx, |ui| {
                ui.set_max_width(470.);
                if self.stopping_for_exit {
                    ui.spinner();
                    ui.label(pick("Останавливаем обработку и сохраняем очередь…","Stopping processing and saving the queue…"));
                    return;
                }
                ui.heading(pick("Идёт обработка видео", "Video processing in progress"));
                ui.label(pick(
                    "Не закрывайте программу, чтобы не потерять прогресс текущего файла. При выходе очередь сохранится, но этот файл придётся обработать с начала.",
                    "Keep the app open to preserve progress on the current file. Exiting saves the queue, but the current file will have to restart."
                ));
                if ui.button(pick("Продолжить обработку", "Keep processing")).clicked()
                    || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    self.confirm_exit = false;
                } else if ui.button(pick("Остановить и выйти", "Stop and exit")).clicked() {
                    self.monitor.shutdown = false;
                    self.confirm_exit = false;
                    self.stopping_for_exit = true;
                    self.stop_queue();
                }
            });
        } else if self.jobs.clear_all {
            egui::Modal::new(egui::Id::unique("clear-queue")).show(ctx, |ui| {
                ui.set_max_width(420.);
                ui.heading(pick("Очистить всю очередь?", "Clear the entire queue?"));
                ui.label(pick("Будут убраны все задания, включая скрытые фильтром. Файлы и история сохранятся.",
                    "All jobs will be removed, including filtered jobs. Files and history will be kept."));
                if ui.button(crate::settings::text("Отмена")).clicked()
                    || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    self.jobs.clear_all = false;
                } else if ui.button(pick("Очистить всё", "Clear all")).clicked() {
                    self.clear_jobs();
                }
            });
        } else if self.recovery {
            let count = self.queue.iter().filter(|t| pending(t)).count();
            egui::Modal::new(egui::Id::unique("recover-queue")).show(ctx, |ui| {
                ui.set_max_width(470.);
                ui.heading(pick("Обработка прервалась", "Processing was interrupted"));
                ui.strong(format!("{} {count}",pick("Осталось заданий", "Remaining jobs")));
                if let Some(t) = self.queue.iter().find(|t| pending(t)) {
                    ui.label(t.source.display().to_string());
                }
                ui.label(pick(
                    "Готовые задания пропускаются. Прерванный файл будет обработан с начала с сохранёнными настройками.",
                    "Completed jobs are skipped. The interrupted file will restart from the beginning with its saved settings."
                ));
                let waiting = self.hardware.busy() && self.queue.iter().filter(|t| pending(t))
                    .any(|t| t.preset.needs_encoder() && !self.hardware.ok(&t.preset.codec,false));
                if waiting { ui.spinner(); }
                if ui.add_enabled(!waiting && count>0, egui::Button::new(pick("Продолжить очередь","Resume queue"))).clicked() {
                    self.dismiss_recovery();
                    self.try_start(None);
                } else if ui.button(pick("Проверить очередь", "Review queue")).clicked()
                    || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    self.dismiss_recovery();
                }
            });
        }
    }
}

#[test]
fn interrupted_run_preserves_only_unfinished_work() {
    let dir = tempfile::tempdir().unwrap();
    let mut tasks: Vec<_> = (0..3).map(|i| QueueTask::new(format!("{i}.mp4").into(), Preset::default())).collect();
    tasks[0].active_run = true;
    tasks[1].active_run = true;
    crate::batch::save(dir.path(), &tasks).unwrap();
    let record = crate::batch::Record {id:tasks[0].id.clone(),status:"Готово".into(),..Default::default()};
    let restored = crate::batch::load(dir.path(), &[record]).unwrap();
    assert!(!restored[0].active_run && !pending(&restored[0]));
    assert!(restored[1].active_run && pending(&restored[1]));
    assert!(!restored[2].active_run);
}

#[test]
fn clear_queue_keeps_imports_history_and_files() {
    let ctx = egui::Context::default();
    let mut app = NwbVideoApp::new(&eframe::CreationContext::_new_kittest(ctx));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.mp4");
    std::fs::write(&path, "video").unwrap();
    app.input_paths.push(path.clone());
    app.queue.push(QueueTask::new(path.clone(), Preset::default()));
    app.queue_selected.insert(app.queue[0].id.clone());
    app.monitor.history.push(Default::default());
    app.jobs.query = "unmatched".into();
    app.clear_jobs();
    assert!(app.queue.is_empty() && app.queue_selected.is_empty() && app.jobs.query.is_empty());
    assert_eq!(app.monitor.history.len(), 1);
    assert_eq!(app.input_paths, [path.clone()]);
    assert_eq!(std::fs::read(path).unwrap(), b"video");
}

#[test]
fn closing_during_processing_requires_confirmation_and_preserves_pending_jobs() {
    use eframe::App;
    let ctx = egui::Context::default();
    let mut app = NwbVideoApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
    let mut frame = eframe::Frame::_new_kittest();
    let mut task = QueueTask::new("source.mp4".into(), Preset::default());
    let id = task.id.clone();
    task.status = "Обработка".into();
    app.queue.push(task);
    app.worker = Some(WorkerHandle { cancel: Arc::default(), finish_current:Arc::default(), join:None });
    let mut input = egui::RawInput::default();
    input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().events.push(egui::ViewportEvent::Close);
    let mut output = ctx.run_ui(input, |_| app.logic(&ctx, &mut frame));
    output.textures_delta.clear();
    assert!(app.confirm_exit);
    assert!(!app.worker.as_ref().unwrap().cancel.load(Ordering::Acquire));
    assert!(output.viewport_output[&egui::ViewportId::ROOT].commands.iter()
        .any(|c| matches!(c,egui::ViewportCommand::CancelClose)));
    app.clear_jobs();
    assert_eq!(app.queue.len(),1);
    app.stopping_for_exit = true;
    app.stop_queue();
    app.worker_tx.send(WorkerEvent::TaskFinished(crate::batch::Record{
        id, status:"Остановлено".into(), ..Default::default()
    })).unwrap();
    app.worker_tx.send(WorkerEvent::QueueFinished).unwrap();
    let mut output = ctx.run_ui(Default::default(), |_| app.logic(&ctx, &mut frame));
    output.textures_delta.clear();
    assert!(app.worker.is_none() && pending(&app.queue[0]) && app.queue[0].active_run);
    assert!(output.viewport_output[&egui::ViewportId::ROOT].commands.iter()
        .any(|c| matches!(c,egui::ViewportCommand::Close)));
}
