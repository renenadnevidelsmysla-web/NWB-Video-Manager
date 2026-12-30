use crate::{batch::Record, media::size_text, models::QueueTask};
use eframe::egui;
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};
#[derive(Default)]
pub struct Monitor {
    pub history: Vec<Record>,
    pub error: String,
    pub shutdown: bool,
    pub countdown: Option<Instant>,
    pub failed: bool,
    start: Option<Instant>,
    total: usize,
    finished: usize,
    progress: u8,
    samples: std::collections::VecDeque<f32>,
    last_sample: Option<Instant>,
    gpu: String,
    rx: Option<mpsc::Receiver<String>>,
    last: Option<Instant>,
}
pub(crate) fn smi() -> std::path::PathBuf {
    #[cfg(not(windows))]
    let exe="nvidia-smi";
    #[cfg(windows)]
    let exe = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into())
        .join("System32/nvidia-smi.exe");
    exe.into()
}
fn gpu_info() -> String {
    if let Ok(o)=crate::media::hidden_command(smi()).args(["--query-gpu=name,utilization.gpu,utilization.encoder,utilization.decoder,temperature.gpu,memory.used,memory.total","--format=csv,noheader,nounits"]).output() && o.status.success(){
 let text=String::from_utf8_lossy(&o.stdout).lines().filter_map(|line|{
 let v:Vec<_>=line.split(',').map(str::trim).collect();
 (v.len()==7).then(||crate::local_format!("{}   ·   GPU {}%   ·   NVENC {}%   ·   NVDEC {}%   ·   {} °C   ·   Видеопамять {} / {} МиБ","{}   {nwb_part2} {}{nwb_part4} {}{nwb_part6} {}%   ·   {} {nwb_part10} {} / {} {nwb_part14}",[nwb_part2="·   GPU",nwb_part4="%   ·   NVENC",nwb_part6="%   ·   NVDEC",nwb_part10="°C   ·   VRAM",nwb_part14="MiB"],v[0],v[1],v[2],v[3],v[4],v[5],v[6]))
 }).collect::<Vec<_>>().join("\n");
 if !text.is_empty(){return text}
 }
    crate::settings::text("Данные NVIDIA недоступны").into()
}
impl Monitor {
    pub fn begin(&mut self, count: usize) {
        self.start = Some(Instant::now());
        self.total = count;
        self.finished = 0;
        self.progress = 0;
        self.failed = false;
        self.countdown = None;
        self.samples.clear();
        self.last_sample = None;
    }
    pub fn sample(&mut self, fps: f64, pct: u8) {
        self.progress = pct;
        if fps.is_finite()
            && self
                .last_sample
                .is_none_or(|t| t.elapsed().as_millis() >= 500)
        {
            self.last_sample = Some(Instant::now());
            if self.samples.len() >= 240 {
                self.samples.pop_front();
            }
            self.samples.push_back(fps.max(0.) as f32);
        }
    }
    pub fn record(&mut self, r: Record) {
        self.failed |= matches!(r.status.as_str(), "Ошибка" | "Остановлено");
        self.finished += 1;
        self.progress = 0;
        self.history.push(r);
    }
    pub fn end(&mut self, stopped: bool) {
        self.start = None;
        if self.shutdown
            && !self.failed
            && !stopped
            && self.finished == self.total
            && self.error.is_empty()
        {
            self.countdown = Some(Instant::now() + Duration::from_secs(60));
        }
        self.shutdown = false;
    }
    pub fn timer(&mut self, ctx: &egui::Context) {
        if let Some(deadline) = self.countdown {
            let left = deadline.saturating_duration_since(Instant::now());
            egui::Window::new(crate::settings::text("Очередь завершена"))
                .collapsible(false)
                .resizable(true).vscroll(true).default_size([330.,95.])
                .show(ctx, |ui| {
                    ui.label(crate::local_format!("Выключение компьютера через {} с","{nwb_part0} {} s",[nwb_part0="Shutting down in"],
                        left.as_secs() + 1
                    ));
                    if ui.button(crate::settings::text("Отменить выключение")).clicked() {
                        self.countdown = None
                    }
                });
            if self.countdown.is_some() && left.is_zero() {
                self.countdown = None;
                #[cfg(target_os="linux")]
                if !crate::media::hidden_command("systemctl").arg("poweroff").status().is_ok_and(|s|s.success()){
                    self.error=crate::settings::text("Не удалось выключить компьютер").into()
                }
                #[cfg(windows)]
                if !crate::media::hidden_command("shutdown.exe")
                    .args(["/s", "/t", "0"])
                    .status()
                    .is_ok_and(|s| s.success())
                {
                    self.error = crate::settings::text("Не удалось выключить компьютер").into()
                }
            }
        }
    }
    pub fn eta(&self) -> String {
        let Some(start) = self.start else {
            return crate::settings::text("Очередь остановлена").into();
        };
        let done = self.finished as f64 + self.progress as f64 / 100.;
        if done <= 0. {
            return crate::settings::text("Расчёт времени…").into();
        }
        let secs =
            (start.elapsed().as_secs_f64() * (self.total as f64 - done) / done).round() as u64;
        crate::local_format!("Осталось примерно {:02}:{:02}:{:02}","{nwb_part0} {:02}:{:02}:{:02} {nwb_part6}",[nwb_part0="About",nwb_part6="remaining"],
            secs / 3600,
            secs / 60 % 60,
            secs % 60
        )
    }
    pub fn ui(&mut self, ui: &mut egui::Ui, queue: &[QueueTask]) {
        if let Some(rx) = &self.rx
            && let Ok(v) = rx.try_recv()
        {
            self.gpu = v;
            self.rx = None
        }
        if self.rx.is_none() && self.last.is_none_or(|t| t.elapsed().as_secs() >= 2) {
            let (tx, rx) = mpsc::channel();
            self.rx = Some(rx);
            self.last = Some(Instant::now());
            std::thread::spawn(move || {
                let _ = tx.send(gpu_info());
            });
        }
        ui.visuals_mut().override_text_color = Some(crate::palette::ink());
        ui.heading(crate::settings::text("Оборудование"));
        ui.label(if self.gpu.is_empty() {
            crate::settings::text("Получение данных…")
        } else {
            &self.gpu
        });
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.heading(crate::settings::text("Кодирование"));
            ui.label(self.eta());
            ui.label(crate::local_format!("Заданий в очереди: {}","{nwb_part0} {}",[nwb_part0="Jobs in queue:"], queue.len()));
            if let Some(v) = self.samples.back() {
                ui.label(crate::local_format!("{v:.1} кадр/с","{v:.1} fps"));
            }
        });
        let (r, _) = ui.allocate_exact_size(
            egui::vec2(
                ui.available_width(),
                (ui.available_height() * 0.26).clamp(60., 180.),
            ),
            egui::Sense::hover(),
        );
        let p = ui.painter();
        p.rect_filled(r, 6., crate::palette::current().input);
        let max = self.samples.iter().copied().fold(1., f32::max);
        let points: Vec<_> = self
            .samples
            .iter()
            .enumerate()
            .map(|(i, v)| {
                egui::pos2(
                    r.left() + i as f32 * r.width() / (self.samples.len().max(2) - 1) as f32,
                    r.bottom() - v / max * (r.height() - 8.),
                )
            })
            .collect();
        if points.len() > 1 {
            p.add(egui::Shape::line(
                points,
                egui::Stroke::new(2., crate::palette::current().accent),
            ));
        } else {
            p.text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                crate::settings::text("Скорость кодирования, кадр/с"),
                egui::FontId::proportional(14.*crate::settings::font_scale(ui)),
                crate::palette::ink(),
            );
        }
        let (n, a, b) = self
            .history
            .iter()
            .filter(|r| r.status == "Готово")
            .fold((0usize, 0u64, 0u64), |(n, a, b), r| {
                (n + 1, a + r.input, b + r.bytes)
            });
        ui.heading(crate::settings::text("За всё время"));
        ui.horizontal_wrapped(|ui| {
            ui.label(crate::local_format!("Готово: {n}   ·   Исходники: {}   ·   Результаты: {}","{nwb_part0} {n}   {nwb_part2} {}   {nwb_part4} {}",[nwb_part0="Completed:",nwb_part2="·   Sources:",nwb_part4="·   Outputs:"],
                size_text(a),
                size_text(b)
            ));
            ui.strong(format!(
                "{}: {}",
                if a >= b {
                    crate::settings::text("Сэкономлено")
                } else {
                    crate::settings::text("Увеличение")
                },
                size_text(a.abs_diff(b))
            ));
        });
        ui.heading(crate::settings::text("История обработки и ошибок"));
        if self.history.is_empty() {
            ui.label(crate::settings::text("Нет завершённых заданий"));
        }
        egui::ScrollArea::vertical().show_rows(ui, ui.text_style_height(&egui::TextStyle::Body).max(24.), self.history.len(), |ui, range| {
            for i in range {
                let r = &self.history[self.history.len() - 1 - i];
                ui.add(
                    egui::Label::new(format!(
                        "{}   ·   {}   ·   {}",
                        crate::settings::text(&r.status),
                        r.source.display(),
                        crate::settings::text(r.message.lines().next().unwrap_or(""))
                    ))
                    .truncate(),
                )
                .on_hover_text(format!(
                    "{}\n{}\n{}",
                    r.source.display(),
                    r.message,
                    r.output
                        .as_deref()
                        .unwrap_or(std::path::Path::new(""))
                        .display()
                ));
            }
        });
    }
}
#[test]
fn shutdown_is_single_use_and_cancel_safe() {
    for (armed, stopped, failed, expected) in [
        (true, false, false, true),
        (true, true, false, false),
        (true, false, true, false),
        (false, false, false, false),
    ] {
        let mut m = Monitor::default();
        m.shutdown = armed;
        m.begin(1);
        m.record(Record {
            status: if failed {
                "Ошибка"
            } else {
                "Готово"
            }
            .into(),
            ..Default::default()
        });
        m.end(stopped);
        assert_eq!(m.countdown.is_some(), expected);
        assert!(!m.shutdown);
    }
}
