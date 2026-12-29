use crate::settings::pick;
use eframe::egui::{self, Color32 as C, RichText, Ui, Vec2};

use crate::palette::current;
pub fn theme(style: &mut egui::Style) {
    style.animation_time = 0.16;
    let v = &mut style.visuals;
    v.panel_fill = current().panel;
    v.window_fill = current().card;
    v.window_stroke = egui::Stroke::new(1., current().border);
    v.window_corner_radius = egui::CornerRadius::same(12);
    v.faint_bg_color = current().card;
    v.extreme_bg_color = current().input;
    v.weak_text_color = Some(current().muted);
    v.selection.bg_fill = current().selected;
    v.selection.stroke = egui::Stroke::new(1.5, current().accent);
    v.hyperlink_color = current().accent;
    let w = &mut v.widgets;
    for (widget, fill) in [
        (&mut w.noninteractive, current().card),
        (&mut w.inactive, current().button),
        (&mut w.hovered, current().hover),
        (&mut w.active, current().selected),
        (&mut w.open, current().selected),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.fg_stroke.color = current().ink;
        widget.corner_radius = egui::CornerRadius::same(7);
        widget.expansion = 0.;
    }
    w.noninteractive.bg_stroke = egui::Stroke::new(1., current().border);
    w.hovered.bg_stroke = egui::Stroke::new(1., current().accent);
    w.active.expansion = -1.5;
    w.active.bg_stroke = egui::Stroke::new(2., current().accent);
}

pub fn card(ui: &Ui) -> egui::Frame {
    egui::Frame::group(ui.style())
        .fill(current().card)
        .inner_margin(10)
        .corner_radius(10)
}

pub fn motion(ui: &Ui, id: egui::Id, target: f32, off: bool) -> f32 {
    if off {
        target
    } else {
        ui.ctx().animate_value_with_time(id, target, 0.18)
    }
}

pub fn tab(ui: &mut Ui, active: bool, title: &str, off: bool) -> bool {
    let response = ui.selectable_label(active, RichText::new(title).strong().color(current().ink));
    let amount = motion(
        ui,
        response.id.with("tab-accent"),
        if active {
            1.
        } else if response.hovered() {
            0.42
        } else {
            0.
        },
        off,
    );
    if amount > 0. {
        let r = response.rect;
        let size = Vec2::new((r.width() - 14.).max(0.) * amount, 2.5);
        let center = egui::pos2(r.center().x, r.bottom() - 1.5);
        ui.painter().rect_filled(
            egui::Rect::from_center_size(center, size),
            2.,
            current().accent,
        );
    }
    response.clicked()
}

pub fn import_area(ui: &mut Ui, off: bool) -> bool {
    let (r, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 80.), egui::Sense::click());
    let over = response.hovered() || ui.input(|i| !i.raw.hovered_files.is_empty());
    let t = motion(
        ui,
        response.id.with("import"),
        if over { 1. } else { 0. },
        off,
    );
    let p = ui.painter_at(r);
    p.rect_filled(r, 9., current().button);
    p.rect_filled(r, 9., current().accent.gamma_multiply(0.14 * t));
    let center = r.left_center() + Vec2::new(37., 0.);
    p.circle_filled(center, 21. + 2. * t, current().selected);
    for d in [Vec2::new(9., 0.), Vec2::new(0., 9.)] {
        p.line_segment(
            [center - d, center + d],
            egui::Stroke::new(2.4, current().accent),
        );
    }
    let origin = r.left_center() + Vec2::new(76., 0.);
    p.text(
        origin - Vec2::new(0., 12.),
        egui::Align2::LEFT_CENTER,
        pick(
            "Перетащите видео или папку сюда",
            "Drop videos or a folder here",
        ),
        egui::FontId::proportional(18.),
        current().ink,
    );
    p.text(
        origin + Vec2::new(0., 13.),
        egui::Align2::LEFT_CENTER,
        pick(
            "Или нажмите для выбора файлов. Затем настройте видео и нажмите «Начать обработку».",
            "Or click to choose files. Adjust the settings, then click Start processing.",
        ),
        egui::FontId::proportional(14.),
        current().ink,
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_contrast_and_motion() {
        let mut style = egui::Style::default();
        theme(&mut style);
        let v = &style.visuals;
        assert_eq!(v.widgets.noninteractive.fg_stroke.color, C::WHITE);
        assert_eq!(v.widgets.inactive.fg_stroke.color, C::WHITE);
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let id = egui::Id::unique("motion-test");
            assert_eq!(motion(ui, id, 0., true), 0.);
            assert_eq!(motion(ui, id, 1., true), 1.);
        });
        out.textures_delta.clear();
    }
}

pub fn navigate(ui:&mut Ui, enabled:bool, forward:bool)->egui::Response {
    let response=ui.add_enabled(enabled,egui::Button::new("").min_size(Vec2::splat(27.)));
    let center=response.rect.center();
    let dx=if forward {3.} else {-3.};
    let stroke=egui::Stroke::new(2.,if enabled {current().ink}else{current().muted});
    for y in [-5.,5.]{
        ui.painter().line_segment([center+egui::vec2(-dx,y),center+egui::vec2(dx,0.)],stroke);
    }
    response
}

pub fn remove_icon(ui:&Ui,rect:egui::Rect,id:egui::Id,enabled:bool)->bool{
    let response=ui.interact(rect,id,if enabled{egui::Sense::click()}else{egui::Sense::hover()});
    let hot=enabled && response.hovered();
    if hot{ui.painter().rect_filled(rect,5.,current().hover);}
    let d=if response.is_pointer_button_down_on(){3.5}else{5.};
    for x in [-d,d]{
        let v=egui::vec2(x,d);
        ui.painter().line_segment([rect.center()-v,rect.center()+v],egui::Stroke::new(1.9,if hot{crate::palette::warning()}else if enabled{current().ink}else{current().muted}));
    }
    response.on_hover_text(if enabled{pick("Убрать из списка. Файл останется на диске.","Remove from list. Keep the file on disk.")}else{pick("Дождитесь остановки обработки","Wait until processing stops")}).clicked() && enabled
}
