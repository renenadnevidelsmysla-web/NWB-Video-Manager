use crate::settings::pick;
use eframe::egui::{self, Color32 as C};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    Blue,
    Purple,
    Green,
    Pastel,
    Russian,
    Ukrainian,
}

#[derive(Clone, Copy)]
pub struct Colors {
    pub panel: C,
    pub card: C,
    pub button: C,
    pub hover: C,
    pub selected: C,
    pub accent: C,
    pub primary: C,
    pub ink: C,
    pub muted: C,
    pub border: C,
    pub input: C,
    pub sample: [C; 3],
}
fn rgb(h: u32) -> C {
    C::from_rgb((h >> 16) as u8, (h >> 8) as u8, h as u8)
}
impl Theme {
    const ALL: [Self; 6] = [
        Self::Blue,
        Self::Purple,
        Self::Green,
        Self::Pastel,
        Self::Russian,
        Self::Ukrainian,
    ];
    fn name(self) -> &'static str {
        match self {
            Self::Blue => pick("Синяя", "Blue"),
            Self::Purple => pick("Фиолетовая", "Purple"),
            Self::Green => pick("Зелёная", "Green"),
            Self::Pastel => pick("Светлая пастель", "Light pastel"),
            Self::Russian => pick("Русская", "Russian"),
            Self::Ukrainian => pick("Украинская", "Ukrainian"),
        }
    }
    fn colors(self) -> Colors {
        let (values, sample) = match self {
            Self::Blue => (
                [
                    0x0d182a, 0x16263e, 0x263e60, 0x345580, 0x1e4f8e, 0x82caff, 0x215db6,
                ],
                [0x244674, 0x3784ea, 0x98d6ff],
            ),
            Self::Purple => (
                [
                    0x191426, 0x261e39, 0x403359, 0x59467a, 0x59368e, 0xdbb6ff, 0x7441b8,
                ],
                [0x523378, 0x9357da, 0xe3c4ff],
            ),
            Self::Green => (
                [
                    0x0f1621, 0x1a2331, 0x2b394c, 0x394e64, 0x185862, 0x63e5cf, 0x086c66,
                ],
                [0x175759, 0x2bac98, 0x63e5cf],
            ),
            Self::Pastel => (
                [
                    0xf2effa, 0xfffcff, 0xe6eafa, 0xd4e7f2, 0xd5ccf7, 0x54408d, 0x6552a2,
                ],
                [0xf5cddc, 0xcac1f6, 0xb6e4dd],
            ),
            Self::Russian => (
                [
                    0x101a2d, 0x1c2a43, 0x304462, 0x365583, 0x174999, 0xffa4ac, 0xb02c43,
                ],
                [0xffffff, 0x1453b7, 0xe13c49],
            ),
            Self::Ukrainian => (
                [
                    0x071c37, 0x102e52, 0x184678, 0x205991, 0x105799, 0xffda49, 0x07599e,
                ],
                [0x1265bf, 0x1265bf, 0xffd735],
            ),
        };
        let [panel, card, button, hover, selected, accent, primary] = values.map(rgb);
        let light = self == Self::Pastel;
        Colors {
            panel,
            card,
            button,
            hover,
            selected,
            accent,
            primary,
            sample: sample.map(rgb),
            ink: if light { rgb(0x26243e) } else { C::WHITE },
            muted: if light { rgb(0x52566f) } else { rgb(0xbbcbde) },
            border: if light { rgb(0xbcb8d3) } else { hover },
            input: if light { C::WHITE } else { rgb(0x0c131d) },
        }
    }
    pub fn install(self, style: &mut egui::Style) {
        CURRENT.set(self.colors());
        style.visuals = if self == Self::Pastel {
            egui::Visuals::light()
        } else {
            egui::Visuals::dark()
        };
        crate::interface::theme(style);
    }
    pub fn chooser(&mut self, ui: &mut egui::Ui) {
        ui.strong(pick("Цветовая тема", "Color theme"));
        for pair in Self::ALL.chunks(2) {
            ui.columns(2, |cols| {
                for (&choice, col) in pair.iter().zip(cols) {
                    let selected = *self == choice;
                    let response = col.add_sized(
                        [col.available_width(), 29.],
                        egui::Button::new(choice.name()).selected(selected),
                    );
                    let rect = response.rect;
                    let colors = choice.colors().sample;
                    let n = if choice == Self::Ukrainian { 2 } else { 3 };
                    for i in 0..n {
                        let y = rect.center().y - 7. + 14. * i as f32 / n as f32;
                        let stripe = egui::Rect::from_min_size(
                            egui::pos2(rect.left() + 4., y),
                            egui::vec2(16., 14. / n as f32 + 0.2),
                        );
                        col.painter().rect_filled(
                            stripe,
                            0.,
                            colors[if n == 2 { i * 2 } else { i }],
                        );
                    }
                    if selected {
                        col.painter().circle_filled(
                            rect.right_center() - egui::vec2(9., 0.),
                            3.,
                            current().accent,
                        );
                    }
                    if response.clicked() {
                        *self = choice;
                    }
                }
            });
        }
    }
}
// Painting happens on the UI thread. Worker and media colors are independent.
thread_local! {static CURRENT:std::cell::Cell<Colors>=std::cell::Cell::new(Theme::Blue.colors());}
pub fn current() -> Colors {
    CURRENT.get()
}
pub fn ink() -> C {
    current().ink
}
pub fn warning() -> C {
    if ink() == C::WHITE {
        C::LIGHT_RED
    } else {
        rgb(0x98263e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn luminance(c: C) -> f64 {
        let linear = |v: u8| {
            let x = f64::from(v) / 255.;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        };
        linear(c.r()) * 0.2126 + linear(c.g()) * 0.7152 + linear(c.b()) * 0.0722
    }
    #[test]
    fn text_contrast() {
        for theme in Theme::ALL {
            let p = theme.colors();
            let check = |a, b| {
                let (x, y) = (luminance(a), luminance(b));
                let contrast = (x.max(y) + 0.05) / (x.min(y) + 0.05);
                assert!(contrast >= 4.5, "{theme:?} {a:?} {b:?} {contrast}");
            };
            for bg in [p.card, p.input, p.panel, p.button, p.hover, p.selected] {
                check(p.ink, bg);
            }
            for bg in [p.panel, p.card] {
                check(p.muted, bg);
                check(p.accent, bg);
            }
            check(C::WHITE, p.primary);
        }
    }
    #[test]
    fn chooser_clicks() {
        use egui::{Event, Modifiers, PointerButton, RawInput, Shape};
        let ctx = egui::Context::default();
        let mut theme = Theme::Blue;
        for t in Theme::ALL {
            let mut draw = |events: Vec<Event>| {
                let mut out = ctx.run_ui(
                    RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(345., 300.),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| theme.chooser(ui),
                );
                out.textures_delta.clear();
                out.shapes
            };
            draw(vec![]);
            let pos = draw(vec![])
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Text(txt) if txt.galley.text() == t.name() => {
                        Some(txt.pos + txt.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap();
            for pressed in [true, false] {
                draw(vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::default(),
                    },
                ]);
            }
            assert_eq!(theme, t);
        }
    }
}
