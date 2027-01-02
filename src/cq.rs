use crate::{models::Preset, settings::pick};
use eframe::egui::{self, Color32};

pub const COLORS: [Color32; 5] = [
    Color32::from_rgb(248, 156, 170),
    Color32::from_rgb(250, 193, 154),
    Color32::from_rgb(249, 231, 161),
    Color32::from_rgb(153, 226, 196),
    Color32::from_rgb(152, 206, 251),
];
pub fn read<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u8, D::Error> {
    use serde::Deserialize;
    Ok(u8::deserialize(d)?.clamp(1, 51))
}
pub fn value(_: &str, q: u8) -> String {
    q.clamp(1, 51).to_string()
}
pub(crate) fn limits(p: &Preset) -> [u8; 4] {
    if p.codec.starts_with("av1_") {
        [44, 40, 36, 30]
    } else {
        [36, 32, 28, 24]
    }
}
fn caption(p: &Preset) -> (&'static str, Color32) {
    let level = limits(p).iter().filter(|&&q| p.cq <= q).count();
    let (ru, en) = [
        ("ОЧЕНЬ НИЗКОЕ КАЧЕСТВО", "VERY LOW QUALITY"),
        ("НИЗКОЕ КАЧЕСТВО", "LOW QUALITY"),
        ("СРЕДНЕЕ КАЧЕСТВО", "MEDIUM QUALITY"),
        ("ВЫСОКОЕ КАЧЕСТВО", "HIGH QUALITY"),
        ("ОЧЕНЬ ВЫСОКОЕ КАЧЕСТВО", "VERY HIGH QUALITY"),
    ][level];
    (pick(ru, en), COLORS[level])
}
const SIZE: f32 = 19.;
pub fn label_width(ui: &egui::Ui, p: &Preset) -> f32 {
    let (text, color) = caption(p);
    let color=if ui.visuals().dark_mode {color} else {Color32::from_rgb(color.r()/2,color.g()/2,color.b()/2)};
    ui.painter()
        .layout_no_wrap(text.to_owned(), egui::FontId::proportional(SIZE), color)
        .size()
        .x
}
pub fn label(ui: &mut egui::Ui, p: &Preset) {
    let (text, color) = caption(p);
    let color=if ui.visuals().dark_mode {color} else {Color32::from_rgb(color.r()/2,color.g()/2,color.b()/2)};
    ui.add(egui::Label::new(egui::RichText::new(text).strong().size(SIZE).color(color)).wrap())
        .on_hover_text(pick(
            "Оценка по кодеку и CQ. Результат зависит от исходника.",
            "Estimated from codec and CQ. Results depend on the source.",
        ));
}

pub fn variants(p: &Preset, step: u8) -> Vec<u8> {
    let min = p.min_cq();
    let q = p.cq.clamp(min, 51);
    let mut list = vec![q];
    for other in [
        q.saturating_sub(step).max(min),
        q.saturating_add(step).min(51),
    ] {
        if other != q {
            list.push(other)
        }
    }
    list
}

pub fn hint() -> &'static str {
    pick(
        "Чем меньше CQ, тем выше качество и обычно больше файл.",
        "Lower CQ means higher quality and usually a larger file.",
    )
}

pub fn control(ui: &mut egui::Ui, p: &mut Preset, ready: bool) -> bool {
    let min = p.min_cq();
    p.cq = p.cq.clamp(min, 51);
    let mut quick = false;
    let width = ui.available_width().min(680.);
    ui.scope(|ui| {
        ui.set_width(width);
        ui.horizontal_wrapped(|ui| {
            ui.strong("CQ");
            ui.add(egui::DragValue::new(&mut p.cq).range(min..=51));
            quick = ready && ui
                .add_enabled(ready, egui::Button::new(pick("Авто", "Auto")))
                .on_hover_text(pick("Оптимальный · Только CQ", "Optimal · CQ only"))
                .clicked();
        });
        let manual = p.cq;
        let max = 51 - min;
        // Only the visual direction changes. Jobs and presets store the native CQ.
        let mut position = 51 - manual;
        ui.scope(|ui| {
            ui.spacing_mut().slider_width = width;
            ui.spacing_mut().item_spacing.y = 2.;
            let response = ui.add(
                egui::Slider::new(&mut position, 0..=max)
                    .smart_aim(false)
                    .handle_shape(egui::style::HandleShape::Circle)
                    .show_value(false),
            );
            if response.changed() {
                p.cq = 51 - position;
            }
            let track = response.rect;
            let range = track.x_range().shrink(track.height() / 2.5);
            let (strip, _) =
                ui.allocate_exact_size(egui::vec2(track.width(), 5.), egui::Sense::hover());
            let [a, b, c, d] = limits(p);
            let mut mesh = egui::Mesh::default();
            for (i, q) in [51, (a + b) / 2, (b + c) / 2, (c + d) / 2, 1]
                .into_iter()
                .enumerate()
            {
                let x = egui::lerp(range, (51 - q.max(min)) as f32 / max as f32);
                for y in [strip.top(), strip.bottom()] {
                    mesh.colored_vertex(egui::pos2(x, y), COLORS[i]);
                }
                let n = 2 * i as u32;
                if n > 0 {
                    mesh.add_triangle(n - 2, n - 1, n);
                    mesh.add_triangle(n, n - 1, n + 1);
                }
            }
            ui.painter().add(egui::Shape::mesh(mesh));
        });
        ui.columns(2, |cols| {
            cols[0].colored_label(
                crate::palette::ink(),
                pick("51 · Ниже качество", "51 · Lower quality"),
            );
            cols[1].with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                ui.colored_label(
                    crate::palette::ink(),
                    format!("{} · {min}", pick("Выше качество", "Higher quality")),
                );
            });
        });
        ui.label(hint());
    });
    quick
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, RawInput, Shape};
    #[test]
    fn zero_mode_and_comparison_limits() {
        for codec in crate::hardware::CODECS {
            let mut p = Preset {
                codec: codec.into(),
                cq: 0,
                ..Default::default()
            };
            assert_eq!(variants(&p, 6), vec![1, 7]);
            assert_eq!(
                serde_json::from_str::<Preset>(&serde_json::to_string(&p).unwrap())
                    .unwrap()
                    .cq,
                1
            );
            p.cq = 3;
            assert_eq!(variants(&p, 6), vec![3, 1, 9]);
            p.cq = 51;
            assert_eq!(variants(&p, 6), vec![51, 45]);
        }
    }
    #[test]
    fn manual_slider_improves_quality_to_the_right() {
        for codec in crate::hardware::CODECS {
            let mut preset = Preset {
                codec: codec.into(),
                cq: 27,
                ..Default::default()
            };
            let ctx = egui::Context::default();
            let draw = |p: &mut Preset, events| {
                let mut out = ctx.run_ui(
                    RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(600., 280.),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        control(ui, p, true);
                    },
                );
                out.textures_delta.clear();
                out.shapes
            };
            for _ in 0..3 {
                draw(&mut preset, vec![]);
            }
            assert_eq!(preset.cq, 27);
            let shapes = draw(&mut preset, vec![]);
            let rail = shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Rect(r) if r.rect.width() > 500. && r.rect.height() < 25. => {
                        Some(r.rect)
                    }
                    _ => None,
                })
                .unwrap();
            let click = |p: &mut Preset, pos: egui::Pos2| {
                for pressed in [true, false] {
                    draw(
                        p,
                        vec![
                            Event::PointerMoved(pos),
                            Event::PointerButton {
                                pos,
                                button: PointerButton::Primary,
                                pressed,
                                modifiers: Modifiers::default(),
                            },
                        ],
                    );
                }
            };
            click(&mut preset, rail.left_center());
            assert_eq!(preset.cq, 51);
            click(&mut preset, rail.right_center());
            assert_eq!(preset.cq, 1);
        }
    }
}
