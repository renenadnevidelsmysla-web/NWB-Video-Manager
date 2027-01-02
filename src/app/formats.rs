use super::*;
use crate::settings::pick;

impl NwbVideoApp {
    pub(super) fn select_output(&mut self, next: OutputFormat) {
        let old = self.preset.output_format;
        if old == next {
            return;
        }
        self.auto.close();
        self.compare.suspend();
        self.invalidate_estimate();
        let p = &mut self.preset;
        if next.animation() && !old.animation() {
            self.before_animation = Some(Box::new(p.clone()));
        } else if !next.animation()
            && let Some(saved) = self.before_animation.take()
        {
            p.codec = saved.codec;
            p.cq = saved.cq;
            p.auto_cq = saved.auto_cq;
            p.quality_mode = saved.quality_mode;
            p.resolution_mode = saved.resolution_mode;
            p.width = saved.width;
            p.height = saved.height;
            p.fps_mode = saved.fps_mode;
            p.fps = saved.fps;
            p.copy_video = saved.copy_video;
            p.smart = saved.smart;
            p.mass_compression = saved.mass_compression;
            p.copy_source_params = saved.copy_source_params;
        }
        p.output_format = next;
        if next.animation() {
            if !p.allows_codec(&p.codec) || !self.depth.allows(&self.hardware, &p.codec) {
                let vendor = p.codec.rsplit('_').next().unwrap_or("");
                p.codec = crate::hardware::CODECS
                    .into_iter()
                    .filter(|c| p.allows_codec(c) && self.depth.allows(&self.hardware, c))
                    .max_by_key(|c| c.ends_with(vendor))
                    .unwrap_or("hevc_nvenc")
                    .into();
            }
            p.constrain_animation();
            if matches!(
                self.tab,
                MainTab::Audio | MainTab::Subtitles | MainTab::Compare
            ) {
                self.tab = MainTab::Convert;
            }
            self.audio_player.pause();
        }
    }

    pub(super) fn format_picker(&mut self, ui: &mut egui::Ui) {
        let mut next = self.preset.output_format;
        ui.horizontal_wrapped(|ui| {
            ui.label(pick("Формат", "Format"));
            for (target, label) in [
                (OutputFormat::Mp4, "MP4"),
                (OutputFormat::GifVideo, "GIF"),
                (OutputFormat::Mkv, "MKV"),
            ] {
                let selected = if target.animation() {
                    next.animation()
                } else {
                    next == target
                };
                if ui
                    .add_sized([76., 28.], egui::Button::new(label).selected(selected))
                    .clicked()
                    && !selected
                {
                    next = target;
                }
            }
        });
        if next.animation() {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(
                    &mut next,
                    OutputFormat::GifVideo,
                    pick("Компактный · H.265 (.mp4)", "Compact · H.265 (.mp4)"),
                );
                ui.selectable_value(
                    &mut next,
                    OutputFormat::Gif,
                    pick("Обычный GIF (.gif)", "Animated GIF (.gif)"),
                );
            });
            if next == OutputFormat::GifVideo {
                ui.weak(pick(
                    "Видео без звука и субтитров. Повтор зависит от площадки.",
                    "Silent video without subtitles. Looping depends on the platform.",
                ));
            } else {
                ui.weak(pick(
                    "Зацикленный GIF без звука и субтитров. До 50 FPS. Размер может быть большим.",
                    "Looping GIF without audio or subtitles. Up to 50 FPS. Files can be large.",
                ));
            }
        }
        self.select_output(next);
        if next == OutputFormat::GifVideo
            && !self.hardware.busy()
            && !self.depth.busy()
            && !self.depth.allows(&self.hardware, &self.preset.codec)
        {
            ui.colored_label(
                crate::palette::warning(),
                pick(
                    "H.265 недоступен. Выберите обычный GIF или другой кодировщик H.265.",
                    "H.265 unavailable. Choose animated GIF or another H.265 encoder.",
                ),
            );
        }
    }

    pub(super) fn folder_controls(&mut self, ui: &mut egui::Ui) {
        ui.vertical(|ui| {
            ui.checkbox(
                &mut self.preset.save_to_source_folder,
                crate::settings::text("Сохранять в исходную папку"),
            );
            if !self.preset.save_to_source_folder {
                ui.horizontal(|ui| {
                    let width = (ui.available_width() - 105.).clamp(100., 420.);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.preset.output_dir)
                            .desired_width(width)
                            .hint_text("NWB VIDEO"),
                    );
                    if ui.button(crate::settings::text("Обзор…")).clicked() {
                        self.choose_output_dir();
                    }
                });
            }
        });
    }
}

#[test]
fn switching_format_keeps_the_video_settings_and_tracks() {
    let ctx = egui::Context::default();
    let mut app = NwbVideoApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
    let dir = tempfile::tempdir().unwrap();
    app.config_dir = dir.path().to_path_buf();
    app.preset = Preset {
        codec: "av1_nvenc".into(),
        cq: 13,
        auto_cq: true,
        quality_mode: 0,
        resolution_mode: "1080p".into(),
        fps_mode: "60".into(),
        fps: 60.,
        ..Default::default()
    };
    let source = dir.path().join("clip.mp4");
    let sub = dir.path().join("test.srt");
    std::fs::write(&sub, "1\n00:00:00,000 --> 00:00:01,000\nHello\n").unwrap();
    app.tracks.insert(
        source.clone(),
        vec![crate::subtitles::Track::load(&sub).unwrap()],
    );
    app.tab = MainTab::Audio;
    app.select_output(OutputFormat::GifVideo);
    assert!(app.tab == MainTab::Convert);
    assert!(app.preset.codec.starts_with("hevc_"));
    assert_eq!((app.preset.cq, app.preset.quality_mode), (28, 1));
    assert_eq!(app.preset.resolution_mode, "source");
    app.enqueue(source.clone(), app.preset.clone());
    assert!(app.queue[0].preset.track.is_none());
    app.select_output(OutputFormat::Gif);
    assert_eq!(app.preset.fps_mode, "source");
    app.select_output(OutputFormat::Mkv);
    assert_eq!(app.preset.codec, "av1_nvenc");
    assert_eq!((app.preset.cq, app.preset.quality_mode), (13, 0));
    assert_eq!(app.preset.resolution_mode, "1080p");
    assert_eq!(app.preset.fps_mode, "60");
    app.enqueue(source, app.preset.clone());
    assert!(app.queue[1].preset.track.is_some());
}
