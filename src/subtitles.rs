use anyhow::{Context, Result, bail, ensure};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize,serde::Deserialize)]
pub struct Track {
    pub name: String,
    pub ass: bool,
    pub text: String,
    pub count: usize,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    pub soft: bool,
    pub override_ass: bool,
    pub font: String,
    pub file: Option<PathBuf>,
    pub limit: usize,
    pub wrap_original: bool,
    pub size: u32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub color: [u8; 3],
    pub stroke: [u8; 3],
    pub outline: f32,
    pub shadow: f32,
    pub subtitle_opacity: u8,
    pub opacity: u8,
    pub strike: bool,
    pub shade: [u8; 3],
    pub spacing: f32,
    pub alignment: u8,
    pub margin: u32,
    pub horizontal: u32,
    pub scale_x: u32,
    pub scale_y: u32,
    pub angle: f32,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            soft: false,
            override_ass: false,
            font: "Arial".into(),
            file: None,
            limit: 38,
            wrap_original: false,
            size: 18,
            bold: false,
            italic: false,
            underline: false,
            color: [255; 3],
            stroke: [0; 3],
            outline: 1.2,
            shadow: 1.,
            subtitle_opacity: 100,
            opacity: 100,
            strike: false,
            shade: [0; 3],
            spacing: 0.,
            alignment: 2,
            margin: 14,
            horizontal: 10,
            scale_x: 100,
            scale_y: 100,
            angle: 0.,
        }
    }
}
pub type Overlay = (Vec<Arc<Track>>, Style, String, u32);

fn millis(value: &str) -> Result<u64> {
    let parts: Vec<_> = value.trim().split([':', ',', '.']).collect();
    ensure!(
        parts.len() == 4 && (1..=3).contains(&parts[3].len()),
        "{}",crate::local_format!("Неверное время {value}","{nwb_part0} {value}",[nwb_part0="Invalid time"]
    ));
    let num = |n: usize| parts[n].parse::<u32>().map(u64::from);
    Ok(((num(0)? * 60 + num(1)?) * 60 + num(2)?) * 1000
        + num(3)? * 10u64.pow(3 - parts[3].len() as u32))
}
pub(crate) fn timestamp(ms: u64, ass: bool) -> String {
    let (h, m, s) = (ms / 3600000, ms / 60000 % 60, ms / 1000 % 60);
    if ass {
        format!("{h}:{m:02}:{s:02}.{:02}", ms / 10 % 100)
    } else {
        format!("{h:02}:{m:02}:{s:02},{:03}", ms % 1000)
    }
}
impl Track {
    pub fn load(path: &Path) -> Result<Arc<Self>> {
        let ext = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        ensure!(
            matches!(ext.as_str(), "ass" | "srt"),
            crate::settings::text("Нужен файл ASS или SRT")
        );
        let bytes = fs::read(path)?;
        let text = if bytes.starts_with(&[255, 254]) || bytes.starts_with(&[254, 255]) {
            ensure!(bytes.len() % 2 == 0, crate::settings::text("Неполный UTF-16"));
            String::from_utf16(
                &bytes[2..]
                    .chunks_exact(2)
                    .map(|p| {
                        if bytes[0] == 255 {
                            u16::from_le_bytes([p[0], p[1]])
                        } else {
                            u16::from_be_bytes([p[0], p[1]])
                        }
                    })
                    .collect::<Vec<_>>(),
            )?
        } else {
            String::from_utf8(bytes).context(crate::settings::text("Пересохраните субтитры в UTF-8"))?
        };
        let mut track = Self {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into(),
            ass: ext == "ass",
            text: text
                .trim_start_matches('\u{feff}')
                .replace("\r\n", "\n")
                .replace('\r', "\n"),
            count: 0,
        };
        let (_, count) = track.clipped(u64::MAX)?;
        ensure!(count > 0, crate::settings::text("Не найдено реплик"));
        track.count = count;
        Ok(Arc::new(track))
    }
    // Preserve ASS headers, style definitions, inline tags, layers, and event order.
    pub fn edited(&self, spans: &[crate::edit::Span]) -> Result<Self> {
        let (text, count) = self.retime(u64::MAX, spans,1.)?;
        Ok(Self {
            text,
            count,
            name: self.name.clone(),
            ass: self.ass,
        })
    }
    pub(crate) fn clipped(&self, limit: u64) -> Result<(String, usize)> {
        self.retime(limit, &[],1.)
    }
    pub fn tempo(&self, spans:&[crate::edit::Span], speed:f64)->Result<Self>{
        let (text,count)=self.retime(u64::MAX,spans,speed)?;
        Ok(Self{text,count,..self.clone()})
    }
    fn retime(&self, limit: u64, spans: &[crate::edit::Span],speed:f64) -> Result<(String, usize)> {
        let map = |ms: u64| {
            if spans.is_empty() {
                return ms;
            }
            let t = ms as f64 / 1000.;
            let duration: f64 = spans.iter().map(|&(a, b)| (t.min(b) - a).max(0.)).sum();
            (duration * 1000./speed).round() as u64
        };
        let mut out = String::new();
        let mut count = 0;
        if self.ass {
            let mut events = false;
            let mut start = 1;
            let mut end = 2;
            for line in self.text.lines() {
                let trimmed = line.trim();
                if trimmed.starts_with('[') {
                    events = trimmed.eq_ignore_ascii_case("[Events]");
                }
                if events && let Some((kind, body)) = line.split_once(':') {
                    if kind.trim().eq_ignore_ascii_case("Format") {
                        let cols: Vec<_> = body.split(',').map(str::trim).collect();
                        start = cols
                            .iter()
                            .position(|v| v.eq_ignore_ascii_case("Start"))
                            .context(crate::settings::text("Нет Start"))?;
                        end = cols
                            .iter()
                            .position(|v| v.eq_ignore_ascii_case("End"))
                            .context(crate::settings::text("Нет End"))?;
                    }
                    if kind.trim().eq_ignore_ascii_case("Dialogue") {
                        let mut fields: Vec<_> = body.splitn(start.max(end) + 2, ',').collect();
                        ensure!(
                            fields.len() > start.max(end) + 1,
                            crate::settings::text("Неполная строка Dialogue")
                        );
                        let from = map(millis(fields[start])?) / 10 * 10;
                        let to = map(millis(fields[end])?) / 10 * 10;
                        let stop = limit / 10 * 10;
                        if from >= stop || to <= from {
                            continue;
                        }
                        count += 1;
                        if to > stop || !spans.is_empty() {
                            let first = timestamp(from, true);
                            fields[start] = &first;
                            let stamp = timestamp(to.min(stop), true);
                            fields[end] = &stamp;
                            out.push_str(&format!("{kind}:{}\n", fields.join(",")));
                            continue;
                        }
                    }
                }
                out.push_str(line);
                out.push('\n');
            }
        } else {
            for block in self
                .text
                .split("\n\n")
                .map(str::trim)
                .filter(|b| !b.is_empty())
            {
                let mut lines = block.lines();
                let first = lines.next().unwrap();
                let timing = if first.contains("-->") {
                    first
                } else {
                    lines.next().context(crate::settings::text("Нет времени SRT"))?
                };
                let (left, right) = timing
                    .split_once("-->")
                    .context(crate::settings::text("Неверная строка времени SRT"))?;
                let from = map(millis(left)?);
                let to = map(millis(
                    right.split_whitespace().next().context(crate::settings::text("Нет конца SRT"))?,
                )?)
                .min(limit);
                let body = lines.collect::<Vec<_>>().join("\n");
                ensure!(
                    !body.contains("-->"),
                    crate::settings::text("Проверьте пустые строки между репликами SRT")
                );
                if from >= to || body.is_empty() {
                    continue;
                }
                count += 1;
                out.push_str(&format!(
                    "{count}\n{} --> {}\n{body}\n\n",
                    timestamp(from, false),
                    timestamp(to, false)
                ));
            }
        }
        Ok((out, count))
    }
    pub fn write(&self, dir: &Path, duration: f64, style: &Style) -> Result<PathBuf> {
        let (text, n) = self.clipped((duration * 1000.).round() as u64)?;
        ensure!(n > 0, crate::settings::text("Нет реплик в пределах основного видео"));
        let file = dir.join(if self.ass {
            "nwb_track.ass"
        } else {
            "nwb_track.srt"
        });
        fs::write(
            &file,
            crate::captions::wrap(&text, self.ass, style.line_limit(self.ass)),
        )?;
        Ok(file)
    }
    pub fn filter(&self, dir: &Path, style: &Style, duration: f64, start: f64) -> Result<String> {
        // On a hard burn the clip itself ends at the cut. Do not shorten
        // ASS events here, as that would change timed transforms and fades.
        let path = if self.ass && !style.soft {
            let path = dir.join("nwb_track.ass");
            ensure!(
                self.clipped((duration * 1000.).round() as u64)?.1 > 0,
                crate::settings::text("Нет реплик в пределах видео")
            );
            fs::write(
                &path,
                crate::captions::wrap(&self.text, true, style.line_limit(true)),
            )?;
            path
        } else {
            self.write(dir, duration, style)?
        };
        let path = path
            .to_string_lossy()
            .replace('\\', "/")
            .replace(':', "\\:")
            .replace('\'', "\\\\\\'");
        let native = self.ass && (style.soft || !style.override_ass);
        let mut f = if native {
            format!("ass=filename='{path}'")
        } else {
            format!("subtitles=filename='{path}'")
        };
        if !style.soft && (!self.ass || style.override_ass) {
            if let Some(file) = &style.file {
                let folder = dir.join("sub_fonts");
                fs::create_dir_all(&folder)?;
                let dest = folder.join("selected.ttf");
                if !dest.exists() {
                    fs::copy(file, &dest)
                        .with_context(|| crate::local_format!("Не удалось открыть шрифт {}","{nwb_part0} {}",[nwb_part0="Cannot open font"], file.display()))?;
                }
                let parent = path.rsplit_once('/').context(crate::settings::text("Нет каталога шрифта"))?.0;
                f.push_str(&format!(":fontsdir='{parent}/sub_fonts'"));
            }
            let font = style.font.trim();
            if font.is_empty()
                || font
                    .chars()
                    .any(|c| !(c.is_alphanumeric() || " ._-".contains(c)))
            {
                bail!(crate::settings::text("Проверьте название шрифта"))
            }
            // ASS stores transparency, with 00 opaque and FF invisible.
            let opacity = u32::from(style.subtitle_opacity.min(100));
            let transparency = 255 - (opacity * 255 + 50) / 100;
            let color = |[r, g, b]: [u8; 3]| format!("&H{transparency:02X}{b:02X}{g:02X}{r:02X}");
            // libass style overrides use SSA alignment and scale factors.
            let align = match style.alignment {
                4..=6 => style.alignment + 5,
                7..=9 => style.alignment - 2,
                1..=3 => style.alignment,
                _ => 2,
            };
            let [r, g, b] = style.shade;
            let alpha = 255 - (opacity * u32::from(style.opacity.min(100)) * 255 + 5000) / 10000;
            let shadow = format!("&H{alpha:02X}{b:02X}{g:02X}{r:02X}");
            f.push_str(&format!(":force_style='FontName={font},FontSize={},Bold={},Italic={},Underline={},StrikeOut={},PrimaryColour={},OutlineColour={},BackColour={},BorderStyle=1,Outline={},Shadow={},Spacing={},Alignment={},MarginV={},MarginL={},MarginR={},ScaleX={},ScaleY={},Angle={}'",style.size,-(style.bold as i32),-(style.italic as i32),-(style.underline as i32),-(style.strike as i32),color(style.color),color(style.stroke),shadow,style.outline,style.shadow,style.spacing,align,style.margin,style.horizontal,style.horizontal,style.scale_x as f32/100.,style.scale_y as f32/100.,style.angle));
        }
        Ok(format!(
            "setpts=PTS-STARTPTS+{start:.9}/TB,{f},setpts=PTS-STARTPTS"
        ))
    }
}
impl Style {
    fn line_limit(&self, ass: bool) -> usize {
        if (self.soft || (ass && !self.override_ass)) && !self.wrap_original {
            0
        } else {
            self.limit
        }
    }
    pub fn ui(&mut self, ui: &mut egui::Ui, ass: bool, library: &mut crate::captions::Library, copy_video:bool, warning:&mut bool) {
        ui.horizontal(|ui| {
            if copy_video {
                if ui.selectable_label(!self.soft,crate::settings::text("Хардсабы · MP4")).clicked(){*warning=true;}
            } else {
                ui.selectable_value(&mut self.soft, false, crate::settings::text("Хардсабы · MP4"));
            }
            ui.selectable_value(&mut self.soft, true, crate::settings::pick("Софтсабы · MP4","Soft subtitles · MP4"));
        });
        if ass && !self.soft {
            ui.checkbox(&mut self.override_ass, crate::settings::text("Заменить базовые стили ASS"));
        }
        let original = self.soft || (ass && !self.override_ass);
        if original {
            ui.checkbox(&mut self.wrap_original, crate::settings::text("Переносить текст исходной дорожки"));
        }
        ui.add_enabled_ui(!original || self.wrap_original, |ui| {
            ui.horizontal(|ui| {
                ui.label(crate::settings::text("Символов в строке"));
                ui.add(egui::Slider::new(&mut self.limit, 0..=120));
            });
            ui.weak(crate::settings::text("0 — без ограничения. Перенос по словам."));
        });
        if self.soft {
            ui.weak(crate::settings::text("Отдельная отключаемая дорожка. Оформление SRT зависит от плеера."));
            return;
        }
        if ass {
            if !self.override_ass {
                ui.weak(crate::settings::text("Используются стили, расположение и эффекты из ASS."));
                return;
            }
            ui.weak(crate::settings::text("Встроенные теги реплик могут перекрывать базовый стиль."));
        }
        ui.separator();
        library.font(ui, self);
        let old_font = self.font.clone();
        egui::Grid::new("subtitle_style")
            .spacing([14., 8.])
            .show(ui, |ui| {
                ui.label(crate::settings::text("Шрифт"));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.font).desired_width(140.));
                    egui::ComboBox::from_id_salt("family")
                        .width(34.)
                        .selected_text("Aa")
                        .show_ui(ui, |ui| {
                            for name in [
                                "Arial",
                                "Calibri",
                                "Cambria",
                                "Consolas",
                                "Georgia",
                                "Impact",
                                "Segoe UI",
                                "Tahoma",
                                "Times New Roman",
                                "Verdana",
                            ] {
                                ui.selectable_value(&mut self.font, name.to_owned(), name);
                            }
                        });
                });
                ui.end_row();
                ui.label(crate::settings::text("Начертание"));
                ui.horizontal(|ui| {
                    ui.toggle_value(&mut self.bold, crate::settings::text("Жирный"));
                    ui.toggle_value(&mut self.italic, crate::settings::text("Курсив"));
                    ui.toggle_value(&mut self.underline, crate::settings::text("Подч."));
                });
                ui.end_row();
                ui.label(crate::settings::text("Зачёркивание"));
                ui.checkbox(&mut self.strike, "");
                ui.end_row();
                ui.label(crate::settings::text("Цвет текста"));
                ui.color_edit_button_srgb(&mut self.color);
                ui.end_row();
                macro_rules! slider {
                    ($name:expr,$field:ident,$range:expr) => {
                        ui.label($name);
                        ui.add(egui::Slider::new(&mut self.$field, $range));
                        ui.end_row();
                    };
                }
                slider!(crate::settings::text("Непрозрачность субтитров, %"), subtitle_opacity, 0..=100);
                slider!(crate::settings::text("Размер"), size, 1..=120);
                slider!(crate::settings::text("Межбуквенный интервал"), spacing, -5.0..=20.);
                ui.label(crate::settings::text("Привязка"));
                ui.vertical(|ui| {
                    for row in [[7, 8, 9], [4, 5, 6], [1, 2, 3]] {
                        ui.horizontal(|ui| {
                            for n in row {
                                crate::captions::anchor(ui, &mut self.alignment, n);
                            }
                        });
                    }
                });
                ui.end_row();
                slider!(crate::settings::text("Отступ по вертикали"), margin, 0..=300);
                slider!(crate::settings::text("Отступ по бокам"), horizontal, 0..=300);
                slider!(crate::settings::text("Ширина, %"), scale_x, 20..=250);
                slider!(crate::settings::text("Высота, %"), scale_y, 20..=250);
                slider!(crate::settings::text("Поворот, °"), angle, -180.0..=180.);
                ui.label(crate::settings::text("Цвет обводки"));
                ui.color_edit_button_srgb(&mut self.stroke);
                ui.end_row();
                slider!(crate::settings::text("Обводка"), outline, 0.0..=10.);
                ui.label(crate::settings::text("Цвет тени"));
                ui.color_edit_button_srgb(&mut self.shade);
                ui.end_row();
                slider!(crate::settings::text("Тень"), shadow, 0.0..=12.);
                slider!(crate::settings::text("Непрозрачность тени, %"), opacity, 0..=100);
            });
        if self.font != old_font {
            self.file = None;
        }
        if ui.button(crate::settings::text("Сбросить оформление")).clicked() {
            *self = Default::default();
        }
    }
}

#[test]
fn ass_tags_and_timing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("track.ass");
    let body = "[Events]\nDialogue: 2,0:00:00.15,0:00:04.20,Special,,0,0,0,,{\\move(1,2,3,4)\\k15}Привет, мир!\nDialogue: 0,0:00:06.00,0:00:08.00,Default,,0,0,0,,Out\n";
    fs::write(&path, body).unwrap();
    let t = Track::load(&path).unwrap();
    let (text, n) = t.clipped(3799).unwrap();
    assert_eq!(n, 1);
    assert!(text.contains("0:00:03.79,Special"));
    assert!(text.contains(r"{\move(1,2,3,4)\k15}Привет, мир!"));
    let f = t
        .filter(dir.path(), &Style::default(), 3.799, 1.25)
        .unwrap();
    assert!(f.contains("ass=filename") && !f.contains("force_style"));
    assert_eq!(
        fs::read_to_string(dir.path().join("nwb_track.ass")).unwrap(),
        body
    );
}

#[test]
#[ignore = "requires FFmpeg with libass"]
fn subtitle_opacity_frames() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("opacity.srt");
    fs::write(&source, "1\n00:00:00,000 --> 00:00:02,000\nTEST\n")?;
    let track = Track::load(&source)?;
    let legacy: Style = serde_json::from_str(r#"{"opacity":35}"#)?;
    assert_eq!((legacy.subtitle_opacity, legacy.opacity), (100, 35));
    for level in [0, 50, 100] {
        let style = Style {
            subtitle_opacity: level,
            size: 38,
            outline: 0.,
            shadow: 0.,
            ..Default::default()
        };
        let filter = track.filter(dir.path(), &style, 1.0, 0.)?;
        for seek in [0., 0.4] {
            let graph = if seek == 0. {
                filter.clone()
            } else {
                track.filter(dir.path(), &style, 1., seek)?
            };
            let out = crate::media::hidden_command(crate::media::find_ffmpeg().unwrap())
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "color=black:s=640x360",
                    "-vf",
                    &graph,
                    "-frames:v",
                    "1",
                    "-pix_fmt",
                    "gray",
                    "-threads:v",
                    "1",
                    "-f",
                    "rawvideo",
                    "pipe:1",
                ])
                .output()?;
            assert!(out.status.success());
            let peak = *out.stdout.iter().max().unwrap();
            assert!(
                (peak as i32 - level as i32 * 255 / 100).abs() < 5,
                "{level}: {peak}"
            );
        }
    }
    Ok(())
}
