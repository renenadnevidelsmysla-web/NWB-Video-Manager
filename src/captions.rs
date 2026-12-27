use crate::subtitles::Style;
use anyhow::{Context, Result, ensure};
use eframe::egui;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use unicode_segmentation::UnicodeSegmentation;

// Return the visible width and keep markup intact. Prefer spaces when splitting.
fn line(src: &str, ass: bool, max: usize) -> String {
    let sep = if ass { r"\N" } else { "\n" };
    let mut rest = src;
    let mut text = String::new();
    let mut points = Vec::new();
    while !rest.is_empty() {
        let end = if ass && rest.starts_with('{') {
            rest.find('}')
        } else if !ass && rest.starts_with('<') {
            rest.find('>')
        } else {
            None
        };
        if let Some(i) = end {
            text.push_str(&rest[..=i]);
            rest = &rest[i + 1..];
            continue;
        }
        let g = if ass && rest.starts_with(r"\h") {
            &rest[..2]
        } else {
            rest.graphemes(true).next().unwrap()
        };
        rest = &rest[g.len()..];
        points.push((text.len(), g.trim().is_empty(), g.len()));
        text.push_str(g);
    }
    let mut out = String::new();
    let (mut start, mut byte) = (0, 0);
    while points.len() - start > max {
        let cut = (start + 1..=start + max)
            .rev()
            .find(|&i| points[i].1)
            .unwrap_or(start + max);
        let (offset, space, len) = points[cut];
        out.push_str(&text[byte..offset]);
        out.push_str(sep);
        byte = offset + if space { len } else { 0 };
        start = cut + usize::from(space);
    }
    out.push_str(&text[byte..]);
    out
}

pub fn wrap(text: &str, ass: bool, max: usize) -> String {
    if max == 0 {
        return text.to_owned();
    }
    let mut result = String::new();
    let mut events = false;
    let mut fields = 10;
    let mut body = false;
    for raw in text.lines() {
        let mut current = raw.to_owned();
        if ass {
            if raw.trim().starts_with('[') {
                events = raw.trim().eq_ignore_ascii_case("[Events]");
            }
            if events && let Some((kind, content)) = raw.split_once(':') {
                if kind.trim().eq_ignore_ascii_case("Format") {
                    fields = content.split(',').count();
                }
                if kind.trim().eq_ignore_ascii_case("Dialogue")
                    && fields > 1
                    && let Some((i, _)) = content.match_indices(',').nth(fields - 2)
                {
                    let caption = &content[i + 1..];
                    // Do not insert line breaks into ASS vector paths.
                    if !caption.contains(r"\p1")
                        && !caption.contains(r"\p2")
                        && !caption.contains(r"\p3")
                        && !caption.contains(r"\p4")
                    {
                        current.truncate(raw.len() - caption.len());
                        let mut tail = caption;
                        let mut tag = false;
                        let mut previous = 0;
                        for (i, c) in tail.char_indices() {
                            match c {
                                '{' => tag = true,
                                '}' => tag = false,
                                '\\' if !tag
                                    && matches!(tail.as_bytes().get(i + 1), Some(b'N' | b'n')) =>
                                {
                                    current.push_str(&line(&tail[previous..i], true, max));
                                    current.push_str(&tail[i..i + 2]);
                                    previous = i + 2;
                                }
                                _ => {}
                            }
                        }
                        tail = &tail[previous..];
                        current.push_str(&line(tail, true, max));
                    }
                }
            }
        } else if raw.is_empty() {
            body = false
        } else if raw.contains("-->") {
            body = true
        } else if body {
            current = line(raw, false, max);
        }
        result.push_str(&current);
        result.push('\n');
    }
    result
}

fn font_info(path: &Path) -> Result<(String, bool, bool)> {
    let data = fs::read(path)?;
    let face = ttf_parser::Face::parse(&data, 0).context(crate::settings::text("Неверный файл шрифта"))?;
    let name = face
        .names()
        .into_iter()
        .filter(|n| n.name_id == ttf_parser::name_id::FAMILY)
        .filter_map(|n| n.to_string())
        .find(|s| !s.trim().is_empty())
        .context(crate::settings::text("Не найдено семейство шрифта"))?;
    ensure!(
        name.chars()
            .all(|c| c.is_alphanumeric() || " ._-".contains(c)),
        crate::settings::text("Недопустимые символы в названии шрифта")
    );
    Ok((name, face.is_bold(), face.is_italic()))
}

pub fn anchor(ui: &mut egui::Ui, selected: &mut u8, n: u8) {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(36., 27.), egui::Sense::click());
    if r.clicked() {
        *selected = n;
    }
    let active = *selected == n;
    let fill = if active {
        crate::palette::current().selected
    } else if r.hovered() {
        ui.visuals().widgets.hovered.weak_bg_fill
    } else {
        ui.visuals().widgets.inactive.weak_bg_fill
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 4., fill);
    let center = rect.center();
    let stroke = egui::Stroke::new(1.7, crate::palette::ink());
    if n == 5 {
        painter.circle_filled(center, 3.8, stroke.color);
    } else {
        let dir = egui::vec2(((n - 1) % 3) as f32 - 1., 1. - ((n - 1) / 3) as f32).normalized();
        painter.arrow(center - dir * 7., dir * 14., stroke);
    }
    r.on_hover_text(
        [
            "",
            crate::settings::text("Снизу слева"),
            crate::settings::text("Снизу по центру"),
            crate::settings::text("Снизу справа"),
            crate::settings::text("По центру слева"),
            crate::settings::text("По центру"),
            crate::settings::text("По центру справа"),
            crate::settings::text("Сверху слева"),
            crate::settings::text("Сверху по центру"),
            crate::settings::text("Сверху справа"),
        ][n as usize],
    );
}

#[derive(Default)]
pub struct Library {
    entries: BTreeMap<String, Style>,
    name: String,
    message: String,
    file: PathBuf,
    error: bool,
    scanned: bool,
    fonts: Vec<String>,
    scan: Option<std::sync::mpsc::Receiver<Vec<String>>>,
    search: String,
}
impl Library {
    pub fn load(dir: &Path) -> Self {
        let file = dir.join("subtitle-presets.json");
        let mut db = Self {
            file,
            ..Default::default()
        };
        if db.file.exists() {
            match fs::read(&db.file)
                .context(crate::settings::text("Чтение"))
                .and_then(|b| Ok(serde_json::from_slice(&b)?))
            {
                Ok(v) => db.entries = v,
                Err(e) => {
                    db.error = true;
                    db.message = crate::local_format!("Ошибка чтения пресетов. {e}","{nwb_part0} {e}",[nwb_part0="Could not read presets."]);
                }
            }
        }
        db
    }
    fn save(&mut self, style: Option<Style>) -> Result<()> {
        let key = self.name.trim();
        ensure!(!self.error && !key.is_empty(), crate::settings::text("Введите имя"));
        let mut copy = self.entries.clone();
        if let Some(s) = style {
            copy.insert(key.to_owned(), s);
        } else {
            copy.remove(key);
        }
        let mut tmp = tempfile::NamedTempFile::new_in(self.file.parent().unwrap())?;
        serde_json::to_writer_pretty(tmp.as_file_mut(), &copy)?;
        tmp.persist(&self.file)?;
        self.entries = copy;
        Ok(())
    }
    pub fn presets(&mut self, ui: &mut egui::Ui, s: &mut Style) {
        ui.horizontal(|ui| {
            ui.label(crate::settings::text("Пресет субтитров"));
            egui::ComboBox::from_id_salt("sub_presets")
                .width(192.)
                .selected_text(crate::settings::text("Применить…"))
                .show_ui(ui, |ui| {
                    for (title, size, bold, outline) in [
                        (crate::settings::text("Классический"), 18, false, 1.2),
                        (crate::settings::text("Крупный"), 24, true, 1.8),
                        (crate::settings::text("Компактный"), 14, false, 0.8),
                    ] {
                        if ui.button(title).clicked() {
                            *s = Style {
                                size,
                                bold,
                                outline,
                                override_ass: true,
                                ..Default::default()
                            };
                            self.name.clear();
                            ui.close();
                        }
                    }
                    ui.separator();
                    for (key, value) in &self.entries {
                        if ui.button(key).clicked() {
                            *s = value.clone();
                            self.name = key.clone();
                            ui.close();
                        }
                    }
                });
        });
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.name)
                    .hint_text(crate::settings::text("Название"))
                    .desired_width(145.),
            );
            let exists = self.entries.contains_key(self.name.trim());
            if ui
                .add_enabled(
                    !self.error && !self.name.trim().is_empty(),
                    egui::Button::new(if exists {
                        crate::settings::text("Обновить")
                    } else {
                        crate::settings::text("Сохранить")
                    }),
                )
                .clicked()
            {
                self.message = match self.save(Some(s.clone())) {
                    Ok(()) => crate::settings::text("Пресет сохранён").into(),
                    Err(e) => e.to_string(),
                };
            }
            if ui
                .add_enabled(exists, egui::Button::new(crate::settings::text("Удалить")))
                .clicked()
            {
                self.message = match self.save(None) {
                    Ok(()) => {
                        self.name.clear();
                        crate::settings::text("Пресет удалён").into()
                    }
                    Err(e) => e.to_string(),
                };
            }
        });
        if !self.message.is_empty() {
            ui.weak(&self.message);
        }
    }
    pub fn font(&mut self, ui: &mut egui::Ui, s: &mut Style) {
        if let Some(rx) = &self.scan {
            if let Ok(fonts) = rx.try_recv() {
                self.scanned = true;
                self.fonts = fonts;
                self.scan = None;
            } else {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button(crate::settings::text("Файл TTF / OTF…")).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter(crate::settings::text("Шрифты"), &["ttf", "otf"])
                    .pick_file()
            {
                match font_info(&path) {
                    Ok((name, bold, italic)) => {
                        s.font = name;
                        s.bold = bold;
                        s.italic = italic;
                        s.file = Some(path);
                        self.message.clear();
                    }
                    Err(e) => self.message = e.to_string(),
                }
            }
            if s.file.is_some() && ui.button(crate::settings::text("Отвязать файл")).clicked() {
                s.file = None;
            }
            egui::ComboBox::from_id_salt("installed_fonts")
                .width(145.)
                .selected_text(crate::settings::text("Установленные"))
                .show_ui(ui, |ui| {
                    if !self.scanned && self.scan.is_none() {
                        let (tx, rx) = std::sync::mpsc::channel();
                        self.scan = Some(rx);
                        std::thread::spawn(move || {
                            let mut dirs = Vec::new();
                            if let Some(root) = std::env::var_os("WINDIR") {
                                dirs.push(PathBuf::from(root).join("Fonts"))
                            }
                            if let Some(root) = std::env::var_os("LOCALAPPDATA") {
                                dirs.push(PathBuf::from(root).join("Microsoft/Windows/Fonts"))
                            }
                            let mut names = Vec::new();
                            #[cfg(target_os="linux")]
                            if let Ok(o)=std::process::Command::new("fc-list").args(["-f","%{family[0]}\n"]).output(){
                                names.extend(String::from_utf8_lossy(&o.stdout).lines().filter(|s|!s.is_empty()).map(String::from));
                            }
                            for dir in dirs {
                                for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                                    if entry.path().extension().is_some_and(|ext| {
                                        matches!(
                                            ext.to_string_lossy().to_lowercase().as_str(),
                                            "ttf" | "otf" | "ttc"
                                        )
                                    }) && let Ok((name, _, _)) = font_info(&entry.path())
                                    {
                                        names.push(name);
                                    }
                                }
                            }
                            names.sort();
                            names.dedup();
                            let _ = tx.send(names);
                        });
                    }
                    ui.add(egui::TextEdit::singleline(&mut self.search).hint_text(crate::settings::text("Поиск")));
                    if self.scan.is_some() {
                        ui.spinner();
                    }
                    let needle = self.search.to_lowercase();
                    for name in &self.fonts {
                        if name.to_lowercase().contains(&needle)
                            && ui.selectable_label(s.font == *name, name).clicked()
                        {
                            s.font = name.clone();
                            s.file = None;
                        }
                    }
                });
        });
        if let Some(p) = &s.file {
            if p.exists() {
                ui.weak(p.file_name().unwrap_or_default().to_string_lossy())
                    .on_hover_text(p.display().to_string());
            } else {
                ui.colored_label(
                    crate::palette::warning(),
                    crate::settings::text("Файл шрифта не найден. Выберите его заново."),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wrap_visible_text() {
        assert_eq!(line("Привет мир", false, 6), "Привет\nмир");
        assert_eq!(line("😀😀😀", false, 2), "😀😀\n😀");
        assert_eq!(line("123456789", false, 4), "1234\n5678\n9");
        assert_eq!(line("<i>hello world</i>", false, 5), "<i>hello\nworld</i>");
        let ass = "[Events]\nDialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\pos(10,20)}hello world\\Nok\n";
        assert_eq!(wrap(ass, true, 0), ass);
        assert_eq!(
            wrap(ass, true, 5),
            ass.replace("hello world", "hello\\Nworld")
        );
        let srt = "1\n00:00:01,000 --> 00:00:03,000\nhello world\n\n";
        assert_eq!(
            wrap(srt, false, 5),
            srt.replace("hello world", "hello\nworld")
        );
    }
    #[test]
    fn subtitle_preset_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Library::load(dir.path());
        db.name = "Тест".into();
        let mut s = Style {
            subtitle_opacity: 63,
            limit: 32,
            alignment: 6,
            ..Default::default()
        };
        db.save(Some(s.clone())).unwrap();
        s.limit = 20;
        assert_eq!(Library::load(dir.path()).entries["Тест"].limit, 32);
        assert_eq!(Library::load(dir.path()).entries["Тест"].subtitle_opacity,63);
        db.save(Some(s)).unwrap();
        assert_eq!(Library::load(dir.path()).entries["Тест"].limit, 20);
        db.save(None).unwrap();
        assert!(Library::load(dir.path()).entries.is_empty());
    }
    #[test]
    #[ignore = "requires a test font and FFmpeg"]
    fn external_font_and_wrap() -> Result<()> {
        let font = PathBuf::from(std::env::var("NWB_TEST_FONT")?);
        let (family, bold, italic) = font_info(&font)?;
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("test.srt");
        fs::write(
            &source,
            "1\n00:00:00,000 --> 00:00:02,000\nI am number one in everything I do, just as my family name implies.\n",
        )?;
        let track = crate::subtitles::Track::load(&source)?;
        let style = Style {
            file: Some(font),
            font: family,
            bold,
            italic,
            limit: 32,
            ..Default::default()
        };
        let filter = track.filter(dir.path(), &style, 2., 0.)?;
        let text = fs::read_to_string(dir.path().join("nwb_track.srt"))?;
        assert!(text.lines().skip(2).all(|l| l.chars().count() <= 32));
        assert!(text.lines().count() >= 5);
        let out = crate::media::hidden_command(crate::media::find_ffmpeg().unwrap())
            .args([
                "-v",
                "verbose",
                "-f",
                "lavfi",
                "-i",
                "color=black:s=960x540",
                "-vf",
                &filter,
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
        let log = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success() && log.contains("selected.ttf"),
            "{log}"
        );
        let mut rows = 0;
        let mut prev = false;
        for row in out.stdout.chunks_exact(960) {
            assert!(row[..6].iter().chain(&row[954..]).all(|&b| b < 80));
            let ink = row.iter().any(|&b| b > 150);
            if ink && !prev {
                rows += 1;
            }
            prev = ink;
        }
        assert!(rows >= 3);
        Ok(())
    }
}
