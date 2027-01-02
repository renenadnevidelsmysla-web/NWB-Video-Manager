use crate::{
    hardware, media,
    models::Preset,
    player::{Player, Reference},
};
use eframe::egui;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};
struct Sample {
    path: PathBuf,
    cq: u8,
    reference: Reference,
    bytes: u64,
    saving: f64,
}
struct Batch {
    _dir: tempfile::TempDir,
    duration: f64,
    codec: String,
    items: Vec<Sample>,
}
type Outcome = anyhow::Result<Batch>;
#[derive(Default)]
pub struct Compare {
    pub quick_requested:bool,
    pub fullscreen: bool,
    start: f64,
    field: String,
    duration: f64,
    next: Option<Batch>,
    pending: bool,
    refresh: Option<std::time::Instant>,
    key: String,
    advancing: bool,
    active: bool,
    job: Option<std::thread::JoinHandle<()>>,
    len: u8,
    spread: u8,
    player: Player,
    batch: Option<Batch>,
    selected: usize,
    rx: Option<mpsc::Receiver<Outcome>>,
    stop: Arc<AtomicBool>,
    message: String,
    source: Option<PathBuf>,
}
impl Drop for Compare {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.player.pause();
        if let Some(job) = self.job.take() {
            let _ = job.join();
        }
    }
}
impl Compare {
    pub fn busy(&self) -> bool {
        self.rx.is_some()
    }
    pub fn suspend(&mut self){
        let t=self.start+self.player.cursor().0;
        self.pause();
        if t<self.duration{self.set_start(t);}
    }
    pub fn pause(&mut self) {
        if self.active {
            self.active = false;
            self.invalidate();
            self.refresh = None;
            self.key.clear();
        }
    }
    pub fn enter(&mut self, (t, d): (f64, f64)) {
        self.duration = d;
        self.set_start(if t >= d { 0. } else { t });
    }
    fn set_start(&mut self, t: f64) {
        self.start = t;
        self.field = stamp(t);
    }
    fn invalidate(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.player = Player::default();
        self.batch = None;
        self.next = None;
        self.advancing = false;
        self.message.clear();
        self.refresh = Some(std::time::Instant::now());
    }
    pub fn poll(&mut self, src: Option<&PathBuf>) {
        if self.source.as_ref() != src {
            self.stop.store(true, Ordering::Relaxed);
            self.player = Player::default();
            self.batch = None;
            self.source = src.cloned();
            self.duration = 0.;
            self.set_start(0.);
            self.key.clear();
            self.invalidate();
            self.message.clear();
        }
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(result) => {
                    self.rx = None;
                    if !self.stop.load(Ordering::Relaxed) {
                        match result {
                            Ok(batch) => {
                                self.duration = batch.duration;
                                if self.pending {
                                    self.next = Some(batch);
                                    return;
                                }
                                self.batch = Some(batch);
                                self.selected = 0;
                            }
                            Err(e) => self.message = format!("{e:#}"),
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.rx = None;
                    self.message = crate::settings::text("Проба прервана").into()
                }
                _ => {}
            }
        }
    }
    fn advance_if_ready(&mut self) {
        let end = self.start + self.len as f64;
        if self.advancing
            && let Some(next) = self.next.take()
        {
            self.player.advance_window();
            self.batch = Some(next);
            self.set_start(end);
            self.advancing = false;
        }
    }
    fn run(&mut self, source: PathBuf, mut p: Preset, ahead: bool) {
        self.pending = ahead;
        self.refresh = None;
        self.message.clear();
        p.track = None; p.extra_tracks.clear();
        p.cuts.clear();
        p.watermarks.clear();
        p.intro_enabled = false;
        p.outro_enabled = false;
        p.preview_enabled = false;
        p.delete_source_after = false;
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.stop = Arc::default();
        let stop = self.stop.clone();
        let (start, len, step) = (
            if ahead {
                self.start + self.len as f64
            } else {
                self.start
            },
            self.len,
            self.spread,
        );
        self.job = Some(std::thread::spawn(move || {
            let outcome = (|| -> Outcome {
                let dir = tempfile::Builder::new().prefix("nwb-compare-").tempdir()?;
                let probe = media::find_ffprobe(media::find_ffmpeg().as_deref())
                    .ok_or_else(|| anyhow::anyhow!(crate::settings::text("Нет ffprobe")))?;
                let duration =
                    media::probe_media_interruptible(&source, &probe, Some(&stop))?.video_duration;
                let mut items = Vec::new();
                let values=crate::cq::variants(&p,step);
                for cq in values {
                    p.cq = cq;
                    let path = dir.path().join(format!("cq{cq}.{}",p.output_format.ext()));
                    let (reference, bytes, saving) =
                        media::compare_clip(&source, &p, start, len as f64, &path, &stop)?;
                    items.push(Sample {
                        path,
                        cq,
                        reference,
                        bytes,
                        saving,
                    });
                }
                Ok(Batch {
                    duration,
                    _dir: dir,
                    codec: p.codec,
                    items,
                })
            })();
            let _ = tx.send(outcome);
        }));
    }
    pub fn show(&mut self, ui: &mut egui::Ui, p: &mut Preset, ready: bool) {
        let Some(source) = self.source.clone() else {
            ui.label(crate::settings::text("Добавьте видео во вкладке «Конвертация»"));
            return;
        };
        if self.fullscreen {
            if ui.button(crate::settings::text("Выйти из полноэкранного режима  (Esc)")).clicked()
            {
                self.fullscreen = false;
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                return;
            }
        } else {
            ui.heading(source.file_name().unwrap_or_default().to_string_lossy());
        }
        self.active = true;
        if self.len == 0 {
            self.len = 10;
        }
        if self.field.is_empty() {
            self.field = stamp(self.start);
        }
        let mut target = None;
        let mut editing = false;
        let mut retry = false;
        if !self.fullscreen {
            ui.group(|ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(crate::settings::text("Начало"));
                    let r = ui.add(egui::TextEdit::singleline(&mut self.field).desired_width(128.));
                    editing = r.has_focus();
                    let go = ui.button(crate::settings::text("Перейти")).clicked();
                    if go || r.lost_focus() {
                        if let Some(v) = parse_time(&self.field)
                            .filter(|v| self.duration <= 0. || *v < self.duration)
                        {
                            if (v - self.start).abs() > 0.0005 {
                                target = Some(v);
                            }
                        } else {
                            self.field = stamp(self.start);
                            self.message =
                                crate::settings::text("Введите время внутри видео в секундах или ЧЧ:ММ:СС").into();
                        }
                    }
                    if ui.button(crate::settings::text("−10 с")).clicked() {
                        target = Some((self.start - 10.).max(0.));
                    }
                    if ui
                        .add_enabled(self.start + 10. < self.duration, egui::Button::new(crate::settings::text("+10 с")))
                        .clicked()
                    {
                        target = Some(self.start + 10.);
                    }
                    ui.label(crate::settings::text("Длина пробы"));
                    ui.add(
                        egui::DragValue::new(&mut self.len)
                            .range(5..=15)
                            .suffix(crate::settings::text(" с")),
                    );
                });
                if self.duration > 0. {
                    let mut t = self.start;
                    ui.label(crate::local_format!("Весь ролик   {}   •   Проба   {} — {}","{nwb_part0}   {}   {nwb_part2}   {} — {}",[nwb_part0="Full video",nwb_part2="•   Sample"],
                        stamp(self.duration),
                        stamp(t),
                        stamp((t + self.len as f64).min(self.duration))
                    ));
                    ui.spacing_mut().slider_width = ui.available_width();
                    let r = ui.add(
                        egui::Slider::new(&mut t, 0.0..=(self.duration - 0.01).max(0.))
                            .show_value(false)
                            .smart_aim(false),
                    );
                    editing |= r.dragged();
                    if r.changed() {
                        target = Some(t);
                    }
                }
            });
            ui.group(|ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(hardware::label(&p.codec));
                    ui.label(crate::settings::text("Сложность кодирования"));
                    let amd = p.codec.ends_with("_amf");
                    let label = |key: &str| {
                        if amd {
                            match key {
                                "p1" | "p2" => crate::settings::text("Скорость"),
                                "p6" | "p7" => crate::settings::text("Качество"),
                                _ => crate::settings::text("Баланс"),
                            }
                            .to_owned()
                        } else {
                            format!("{key} — {}", crate::app::nvenc_speed_label(key))
                        }
                    };
                    egui::ComboBox::from_id_salt("sample_speed")
                        .selected_text(label(&p.nvenc_preset))
                        .show_ui(ui, |ui| {
                            for n in 1..=7 {
                                if amd && !matches!(n, 1 | 4 | 7) {
                                    continue;
                                }
                                let k = format!("p{n}");
                                if ui
                                    .selectable_label(
                                        label(&k) == label(&p.nvenc_preset),
                                        label(&k),
                                    )
                                    .clicked()
                                {
                                    p.nvenc_preset = k;
                                }
                            }
                        });
                });
                crate::cq::label(ui,p);
                if crate::cq::control(ui,p,ready){self.quick_requested=true;}
                {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(crate::settings::text("Дополнительные варианты CQ  ±"));
                        ui.add(egui::Slider::new(&mut self.spread,0..=12));
                        let mut values=crate::cq::variants(p,self.spread);
                        values.sort_unstable_by(|a,b|b.cmp(a));
                        if values.len()==1{ui.weak(crate::settings::text("Одна проба"));}
                        else{ui.weak(format!("CQ {}",values.iter().map(u8::to_string).collect::<Vec<_>>().join(" / ")));}
                    });
                }
            });
        }
        let key = format!(
            "{}-{}-{}",
            serde_json::to_string(p).unwrap_or_default(),
            self.len,
            self.spread
        );
        if key != self.key || target.is_some() {
            let pos = target.unwrap_or(self.start + self.player.cursor().0);
            self.set_start(if self.duration > 0. && pos >= self.duration {
                self.start
            } else {
                pos
            });
            self.key = key;
            self.invalidate();
        }
        if !editing {
            self.advance_if_ready();
        }
        ui.horizontal_wrapped(|ui| {
            if self.busy() {
                ui.spinner();
                ui.label(if self.stop.load(Ordering::Relaxed) {
                    crate::settings::text("Отмена…")
                } else if self.pending {
                    crate::settings::text("Подготовка следующего фрагмента…")
                } else {
                    crate::settings::text("Подготовка пробы…")
                });
                if ui.button(crate::settings::text("Отменить")).clicked() {
                    self.invalidate();
                    self.refresh = None;
                }
            } else if self.batch.is_none() && !ready {
                ui.label(crate::settings::text("Ожидание кодировщика и свободной очереди"));
            } else if self.refresh.is_none() && (self.batch.is_none() || !self.message.is_empty()) {
                retry = ui.button(crate::settings::text("Повторить")).clicked();
            }
            ui.weak(crate::settings::text("Автопроба без монтажа и наложений"));
        });
        if retry {
            self.invalidate();
        }
        if self.busy() || (self.advancing && self.message.is_empty()) || self.refresh.is_some() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(60));
        }
        if ready && !self.busy() && !editing && !ui.ctx().input(|i| i.pointer.primary_down()) {
            if self.refresh.is_some_and(|t| t.elapsed().as_millis() >= 350) {
                self.run(source.clone(), p.clone(), false);
            } else if self.batch.is_some()
                && self.next.is_none()
                && self.message.is_empty()
                && (self.player.running() || self.advancing)
                && self.start + self.len as f64 + 0.001 < self.duration
            {
                self.run(source, p.clone(), true);
            }
        }
        if !self.message.is_empty() {
            ui.label(&self.message);
        }
        let Some(batch) = &self.batch else { return };
        ui.horizontal_wrapped(|ui| {
            ui.label(crate::local_format!("{} • с {:.2} с","{} {nwb_part2} {:.2} s",[nwb_part2="• from"],
                hardware::label(&batch.codec),
                batch.items[0].reference.start
            ));
            for (i, item) in batch.items.iter().enumerate() {
                let chosen = self.selected == i;
                let label = crate::local_format!("CQ {}   ≈ {}   экономия {:.1}%","CQ {}   ≈ {}   {nwb_part4} {:.1}%",[nwb_part4="savings"],
                    crate::cq::value(&batch.codec,item.cq),
                    media::size_text(item.bytes),
                    item.saving
                );
                let mut button =
                    egui::Button::new(egui::RichText::new(label).color(crate::palette::ink()))
                        .selected(chosen);
                if !chosen {
                    button = button
                        .fill(egui::Color32::TRANSPARENT)
                        .stroke(egui::Stroke::new(1., crate::palette::ink()));
                }
                if ui
                    .add(button)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    self.selected = i;
                }
            }
            if ui
                .add_enabled(
                    !self.fullscreen && batch.codec == p.codec,
                    egui::Button::new(crate::settings::text("Применить CQ")),
                )
                .clicked()
            {
                p.cq = batch.items[self.selected].cq.max(p.min_cq());
            }
        });
        let item = &batch.items[self.selected];
        self.player.reference = Some(item.reference.clone());
        self.player.zoom = self.player.zoom.max(1.);
        ui.horizontal_wrapped(|ui| {
            if !self.fullscreen && ui.button(crate::settings::text("Во весь экран")).clicked() {
                self.fullscreen = true;
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
            }
            ui.label(crate::settings::text("Оригинал  |  Проба     Перетащите границу"));
            ui.label(crate::settings::text("Масштаб"));
            ui.add(egui::Slider::new(&mut self.player.zoom, 1.0..=4.0).suffix("×"));
            if self.player.zoom > 1. {
                for (i, label) in ["X", "Y"].iter().enumerate() {
                    ui.add(
                        egui::Slider::new(&mut self.player.pan[i], -1.0..=1.0)
                            .text(*label)
                            .show_value(false),
                    );
                }
            }
        });
        let running = self.player.running();
        if self.fullscreen {
            let width = ui
                .available_width()
                .min((ui.available_height() - 94.).max(60.) * 16. / 9.);
            ui.vertical_centered(|ui| self.player.show(ui, Some(&item.path), width));
        } else {
            self.player
                .show(ui, Some(&item.path), ui.available_width().min(1120.));
        }
        let (pos, dur) = self.player.cursor();
        if self.player.running() {
            self.advancing = false;
        }
        if running
            && !self.player.running()
            && dur > 0.
            && pos >= dur
            && self.start + self.len as f64 + 0.001 < self.duration
        {
            self.advancing = true;
            ui.ctx().request_repaint();
        }
    }
}

fn stamp(v: f64) -> String {
    let ms = (v * 1000.).round() as u64;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        ms / 3600000,
        ms / 60000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}
fn parse_time(input: &str) -> Option<f64> {
    let s = input.trim().replace(',', ".");
    let mut total = 0.;
    for (i, part) in s.split(':').enumerate() {
        let n = part.parse::<f64>().ok()?;
        if i > 2 || !n.is_finite() || n < 0. || (i > 0 && n >= 60.) {
            return None;
        }
        total = total * 60. + n;
    }
    (total < 1e8).then_some(total)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disk_windows() {
        let make = || Batch {
            _dir: tempfile::tempdir().unwrap(),
            duration: 45.,
            codec: String::new(),
            items: vec![],
        };
        let mut c = Compare::default();
        c.active = true;
        c.enter((12.25, 45.));
        c.len = 10;
        let (first, second) = (make(), make());
        let a = first._dir.path().to_owned();
        let b = second._dir.path().to_owned();
        std::fs::write(a.join("test.mp4"), b"test").unwrap();
        c.batch = Some(first);
        c.next = Some(second);
        c.advance_if_ready();
        assert!(a.exists() && b.exists());
        c.advancing = true;
        c.advance_if_ready();
        assert_eq!(c.start, 22.25);
        assert!(c.player.running() && !a.exists() && b.exists());
        c.pause();
        assert!(!b.exists());
    }
    #[test]
    fn obsolete_job() {
        let mut c = Compare::default();
        let (tx, rx) = mpsc::channel();
        c.rx = Some(rx);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_owned();
        tx.send(Ok(Batch {
            _dir: dir,
            duration: 20.,
            codec: String::new(),
            items: vec![],
        }))
        .unwrap();
        c.invalidate();
        c.poll(None);
        assert!(c.batch.is_none() && !path.exists() && !c.busy());
    }
    #[test]
    fn times() {
        assert_eq!(parse_time("1:02,35"), Some(62.35));
        assert_eq!(parse_time("62.35"), Some(62.35));
        assert_eq!(parse_time(&stamp(3812.125)), Some(3812.125));
        for s in ["-3", "NaN", "00:60", "a", "1:2:3:4"] {
            assert_eq!(parse_time(s), None);
        }
    }
}
