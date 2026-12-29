use crate::player::Player;
use eframe::egui::{self, Color32};
use std::path::PathBuf;
pub type Span = (f64, f64);

pub fn merged(mut spans: Vec<Span>) -> Vec<Span> {
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut result: Vec<Span> = vec![];
    for (a, b) in spans {
        if let Some(last) = result.last_mut()
            && a <= last.1
        {
            last.1 = last.1.max(b);
        } else {
            result.push((a, b));
        }
    }
    result
}

// Half-open source intervals. Snap to complete output frames once for A/V and subtitles.
pub fn retained(cuts: &[Span], duration: f64, fps: f64) -> Vec<Span> {
    let mut from = 0.;
    let mut result = vec![];
    let snap = |v: f64| (v.clamp(0., duration) * fps).round() / fps;
    for &(a, b) in cuts {
        let end = snap(a);
        if end > from {
            result.push((from, end));
        }
        from = snap(b);
    }
    if snap(duration) > from {
        result.push((from, snap(duration)));
    }
    result
}
pub fn window(parts: &[Span], start: f64, length: f64) -> Vec<Span> {
    let mut pos = 0.;
    let mut result = vec![];
    for &(a, b) in parts {
        let left = start.max(pos);
        let right = (start + length).min(pos + b - a);
        if right - left > 1e-6 {
            result.push((a + left - pos, a + right - pos));
        }
        pos += b - a;
    }
    result
}
pub fn stamp(t: f64) -> String {
    let ms = (t * 1000.).round() as u64;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        ms / 3600000,
        ms / 60000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}
#[derive(Clone,PartialEq)]
struct Snapshot {
    cuts:Vec<Span>,
    marks:Vec<f64>,
    fx:crate::studio::Fx,
    selection:(Option<f64>,Option<f64>),
}

pub struct Editor {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    dragging:bool,
    pub studio:crate::studio::Studio,
    pub cuts: Vec<Span>,
    start: Option<f64>,
    end: Option<f64>,
    skip: bool,
    warning: String,
}
impl Default for Editor {
    fn default() -> Self {
        Self {
            studio:Default::default(),cuts: vec![],undo:vec![],redo:vec![],dragging:false,
            start: None,
            end: None,
            skip: true,
            warning: String::new(),
        }
    }
}
impl Editor {
    fn snapshot(&self)->Snapshot{
        Snapshot{cuts:self.cuts.clone(),marks:self.studio.marks.clone(),fx:self.studio.fx.clone(),selection:(self.start,self.end)}
    }
    fn record(&mut self, before:Snapshot,dragging:bool){
        if before.selection!=(self.start,self.end)||before.cuts!=self.cuts||before.marks!=self.studio.marks||before.fx!=self.studio.fx{
            if !self.dragging{
                if self.undo.len()>=64 {self.undo.remove(0);}
                self.undo.push(before);
            }
            self.redo.clear();
            self.dragging=dragging;
        }
        if !dragging {self.dragging=false;}
    }
    fn restore(&mut self,redo:bool){
        let now=self.snapshot();
        if let Some(state)=if redo{self.redo.pop()}else{self.undo.pop()}{
            if redo{self.undo.push(now);}else{self.redo.push(now);}
            self.cuts=state.cuts;
            self.studio.marks=state.marks;
            self.studio.fx=state.fx;
            (self.start,self.end)=state.selection;
            self.warning.clear();
            self.dragging=false;
        }
    }
    fn keep_only(&mut self,duration:f64,fps:f64)->Option<f64>{
        let (a,b)=(self.start?,self.end?);
        let mut next=self.cuts.clone();
        if a>0.{next.push((0.,a));}
        if b<duration{next.push((b,duration));}
        let next=merged(next);
        let kept=retained(&next,duration,fps.max(1.));
        if b<=a || kept.is_empty(){
            self.warning=crate::settings::pick("Выберите фрагмент, где остались кадры.","Select a range containing at least one remaining frame.").into();
            return None;
        }
        self.cuts=next;
        self.warning.clear();
        self.start=None;self.end=None;
        Some(kept[0].0)
    }

    fn cut(&mut self, duration: f64) -> Option<f64> {
        let (a, b) = (self.start?, self.end?);
        if b <= a {
            self.warning = crate::settings::text("Конец должен быть позже начала.").into();
            return None;
        }
        let mut next = self.cuts.clone();
        next.push((a, b));
        next = merged(next);
        if next == [(0., duration)] {
            self.warning = crate::settings::text("Оставьте хотя бы один фрагмент видео.").into();
            return None;
        }
        self.cuts = next;
        self.start = None;
        self.end = None;
        self.warning.clear();
        Some(b)
    }
    pub fn ui(&mut self, ui: &mut egui::Ui, player: &mut Player, path: &PathBuf) {
        let height = ui.available_height().min(ui.clip_rect().height());
        use crate::settings::pick;
        let keys=crate::player::shortcuts(ui);
        ui.horizontal_wrapped(|ui|{
            if ui.add_enabled(!self.undo.is_empty(),egui::Button::new(pick("Отменить","Undo"))).on_hover_text("Ctrl+Z").clicked()
                || keys && ui.input_mut(|i|i.consume_key(egui::Modifiers::COMMAND,egui::Key::Z)){self.restore(false);}
            if ui.add_enabled(!self.redo.is_empty(),egui::Button::new(pick("Повторить","Redo"))).on_hover_text("Ctrl+Y").clicked()
                || keys && ui.input_mut(|i|i.consume_key(egui::Modifiers::COMMAND,egui::Key::Y)){self.restore(true);}
            ui.separator();
            ui.checkbox(&mut self.skip, crate::settings::text("Пропускать вырезанное"));
        });
        let before=self.snapshot();
        let width = (ui.available_width() - 355.)
            .min(((height - 190.) * 16. / 9.).max(400.))
            .max(340.);
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(width);
                player.set_skips(if self.skip { &self.cuts } else { &[] });
                if !ui.ctx().input(|i|i.pointer.primary_down()){player.effects(self.studio.fx.clone());}
                player.show(ui, Some(path), width);
                let (pos, dur) = player.cursor();
                if dur <= 0. {
                    return;
                }
                let (r, response) =
                    ui.allocate_exact_size(egui::vec2(width, 17.), egui::Sense::click());
                let x = |t: f64| r.left() + r.width() * (t / dur) as f32;
                ui.painter()
                    .rect_filled(r, 3., Color32::from_rgb(39, 94, 115));
                let shade = |a: f64, b: f64, c: Color32| {
                    ui.painter().rect_filled(
                        egui::Rect::from_x_y_ranges(x(a)..=x(b), r.y_range()),
                        1.,
                        c,
                    );
                };
                for &(a, b) in &self.cuts {
                    shade(a, b, Color32::from_rgb(160, 54, 67));
                }
                if let (Some(a), Some(b)) = (self.start, self.end)
                    && b > a
                {
                    shade(a, b, Color32::from_rgb(173, 125, 35));
                }
                for t in [self.start, self.end].into_iter().flatten() {
                    ui.painter().vline(x(t), r.y_range(), (2., Color32::GOLD));
                }
                ui.painter()
                    .vline(x(pos), r.y_range(), (2., Color32::WHITE));
                if response.clicked()
                    && let Some(p) = response.interact_pointer_pos()
                {
                    player.jump(((p.x - r.left()) / r.width()) as f64 * dur);
                }
                ui.horizontal_wrapped(|ui| {
                    ui.monospace(stamp(pos));
                    ui.weak(crate::settings::text("Исходная шкала · красным отмечены вырезы"));
                });
                if self.skip
                    && let Some(&(_, b)) = self.cuts.iter().find(|&&(a, b)| a <= pos && pos < b)
                {
                    player.skip_to(b);
                }
            });
            ui.vertical(|ui| {
                ui.set_width(325.);
                let (pos, dur) = player.cursor();
                ui.heading(crate::settings::text("Фрагмент"));
                ui.add_enabled_ui(dur > 0., |ui| {
                    for (title, mark, key) in [
                        (crate::settings::text("Задать начало"), &mut self.start,egui::Key::I),
                        (crate::settings::text("Задать конец"), &mut self.end,egui::Key::O),
                    ] {
                        ui.horizontal(|ui| {
                            if ui
                                .add_sized([145., 34.], egui::Button::new(title))
                                .on_hover_text(key.name())
                                .clicked() || dur>0. && keys && ui.input_mut(|i|i.consume_key(egui::Modifiers::NONE,key))
                            {
                                *mark = Some(pos);
                                self.warning.clear();
                            }
                            if let Some(v) = mark {
                                ui.add(
                                    egui::DragValue::new(v)
                                        .speed(0.04)
                                        .range(0.0..=dur)
                                        .fixed_decimals(3)
                                        .suffix(crate::settings::text(" с")),
                                );
                            } else {
                                ui.weak("—");
                            }
                        });
                    }
                    if let (Some(a), Some(b)) = (self.start, self.end) {
                        ui.monospace(format!("{} — {}", stamp(a), stamp(b)));
                    }
                    if ui
                        .add_enabled(
                            self.start.is_some() && self.end.is_some(),
                            egui::Button::new(egui::RichText::new(crate::settings::text("Вырезать")).color(Color32::WHITE))
                                .fill(Color32::from_rgb(146, 46, 63))
                                .min_size(egui::vec2(145., 35.)),
                        )
                        .clicked()
                        && let Some(b) = self.cut(dur)
                    {
                        player.jump(b);
                    }
                    if ui.add_enabled(self.start.is_some() && self.end.is_some(),
                        egui::Button::new(pick("Оставить только выделенное","Keep only selection"))).clicked()
                        && let Some(t)=self.keep_only(dur,player.source_fps) {player.jump(t);}
                });
                if !self.warning.is_empty() {
                    ui.colored_label(crate::palette::warning(), &self.warning);
                }
                ui.separator();
                let removed: f64 = self.cuts.iter().map(|(a, b)| b - a).sum();
                ui.label(crate::local_format!("Останется  {}","{nwb_part0}  {}",[nwb_part0="Remaining"], stamp(dur - removed)));
                ui.weak(crate::settings::text("Вырезы применятся к новым заданиям очереди. Исходный файл сохраняется."));
                let mut remove = None;
                egui::ScrollArea::vertical()
                    .id_salt("cut_list")
                    .max_height((height - 350.).clamp(70., 420.))
                    .show(ui, |ui| {
                        for (i, &(a, b)) in self.cuts.iter().enumerate() {
                            ui.horizontal(|ui| {
                                if ui.link(format!("{} — {}", stamp(a), stamp(b))).clicked() {
                                    player.pause();
                                    player.jump(a);
                                }
                                if ui.button(crate::settings::text("Вернуть")).clicked() {
                                    remove = Some(i);
                                }
                            });
                        }
                    });
                if let Some(i) = remove {
                    self.cuts.remove(i);
                }
                if !self.cuts.is_empty() && ui.button(crate::settings::text("Вернуть все фрагменты")).clicked()
                {
                    self.cuts.clear();
                }
            });
        });
        self.studio.ui(ui,path,player);
        self.record(before,ui.input(|i|i.pointer.primary_down()));
    }
}

#[test]
fn edit_intervals() {
    let mut e = Editor::default();
    for (a, b) in [(3., 5.), (2., 4.), (7., 8.)] {
        e.start = Some(a);
        e.end = Some(b);
        e.cut(10.).unwrap();
    }
    assert_eq!(e.cuts, [(2., 5.), (7., 8.)]);
    let kept = retained(&e.cuts, 10., 25.);
    assert_eq!(kept, [(0., 2.), (5., 7.), (8., 10.)]);
    assert_eq!(window(&kept, 1., 4.), [(1., 2.), (5., 7.), (8., 9.)]);
    e.start = Some(0.);
    e.end = Some(10.);
    assert_eq!(e.cut(10.), None);
    e.start = Some(6.);
    e.end = Some(5.);
    assert_eq!(e.cut(10.), None);
    assert_eq!(e.cuts.len(), 2);
}

#[test]
fn preview_avoids_cuts(){
    let info=crate::media::MediaInfo{video_duration:10.,duration:10.,fps:25.,..Default::default()};
    let cuts=[(0.,2.),(4.,6.),(8.,10.)];
    for t in crate::media::preview_timestamps(&info,&cuts){
        assert!((2.0..4.).contains(&t)||(6.0..8.).contains(&t));
    }
}

#[test]
fn editor_layout_and_marks(){
    let ctx=egui::Context::default();
    let mut p=Player::default();
    let mut editor=Editor::default();
    let path=PathBuf::from("editor-fixture.mp4");
    for width in [1000.,1260.,1800.] {
        let input=egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(width,700.))),..Default::default()};
        let mut out=ctx.run_ui(input,|ui|{
            egui::ScrollArea::vertical().show(ui,|ui|editor.ui(ui,&mut p,&path));
        });
        out.textures_delta.clear();
        for name in [crate::settings::text("Задать начало"),crate::settings::text("Задать конец"),crate::settings::text("Вырезать"),crate::settings::text("Громкость")] {
            assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==name && t.pos.x+t.galley.size().x<width)), "{name} {width}");
        }
    }
}

#[test]
fn keep_selection_undo_redo_and_branch(){
    let mut e=Editor::default();
    e.cuts.push((3.,4.));
    e.start=Some(2.);e.end=Some(6.);
    let before=e.snapshot();
    assert_eq!(e.keep_only(9.,30.),Some(2.));
    e.record(before,false);
    assert_eq!(retained(&e.cuts,9.,30.),[(2.,3.),(4.,6.)]);
    e.restore(false);
    assert_eq!(e.cuts,[(3.,4.)]);
    assert_eq!(e.start,Some(2.));
    e.restore(true);e.restore(false);
    for i in 1..=12{
        let before=e.snapshot();e.studio.fx.crop[0]=i*2;e.record(before,i!=12);
    }
    assert!(e.redo.is_empty());
    assert_eq!(e.undo.len(),1);
    e.restore(false);
    assert_eq!(e.studio.fx.crop[0],0);
    e.start=Some(3.);e.end=Some(3.5);
    assert!(e.keep_only(9.,30.).is_none());
    assert_eq!(e.cuts,[(3.,4.)]);
}
