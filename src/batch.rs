use crate::models::{Preset, QueueTask};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};
#[derive(Default, Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    pub tree: bool,
    pub done: bool,
    pub codecs: String,
    pub kbps: u32,
    pub above: bool,
}
impl Rules {
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        ui.collapsing(
            crate::settings::text("Массовая обработка папок и фильтры"),
            |ui| {
                ui.checkbox(
                    &mut self.tree,
                    crate::settings::text("Сохранить структуру в выбранной папке вывода"),
                );
                ui.checkbox(
                    &mut self.done,
                    crate::settings::text("Пропускать уже обработанные файлы с теми же настройками"),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.label(crate::settings::text("Пропустить кодеки"));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.codecs)
                            .desired_width(185.)
                            .hint_text("hevc, av1, h264"),
                    );
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(crate::settings::text("Пропустить битрейт видео"));
                    ui.selectable_value(&mut self.above, false, crate::settings::text("до"));
                    ui.selectable_value(&mut self.above, true, crate::settings::text("от"));
                    ui.add(
                        egui::DragValue::new(&mut self.kbps)
                            .range(0..=10000000)
                            .suffix(crate::settings::text(" кбит/с")),
                    );
                    ui.label(crate::settings::text("0 — выкл."));
                });
            },
        );
    }
    pub fn reason(&self, codec: &str, bps: u64) -> Option<String> {
        let matches = self.codecs.split([',', ' ', ';']).any(|s| {
            !s.is_empty()
                && match s.to_ascii_lowercase().as_str() {
                    "h265" | "h.265" => codec == "hevc",
                    "h.264" | "avc" => codec == "h264",
                    v => v == codec,
                }
        });
        if matches {
            return Some(crate::local_format!("Кодек {codec}","{nwb_part0} {codec}",[nwb_part0="Codec"]));
        }
        let limit = self.kbps as u64 * 1000;
        if bps > 0
            && limit > 0
            && if self.above {
                bps >= limit
            } else {
                bps <= limit
            }
        {
            return Some(crate::local_format!("{} кбит/с","{} kbps", bps / 1000));
        }
        None
    }
}
pub mod snapshot {
    use super::*;
    pub fn serialize<S: serde::Serializer>(p: &Preset, s: S) -> Result<S::Ok, S::Error> {
        (p, &p.cuts, &p.fx, &p.audio_plan, p.track.as_deref()).serialize(s)
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Preset, D::Error> {
        let (mut p, cuts, fx, audio, track): (
            Preset,
            Vec<crate::edit::Span>,
            crate::studio::Fx,
            Option<Vec<crate::audio::Track>>,
            Option<crate::subtitles::Track>,
        ) = Deserialize::deserialize(d)?;
        p.cuts = cuts;
        p.fx = fx;
        p.audio_plan = audio;
        p.track = track.map(std::sync::Arc::new);
        p.prepare_animation();
        Ok(p)
    }
}
pub type Imports = Vec<(PathBuf, Option<PathBuf>)>;
// DAT also names unrelated application data. Only auto-import MPEG packs or CDXA.
fn video_dat(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0; 12];
    fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok()
        && (head.starts_with(&[0,0,1,0xba]) ||
            (head.starts_with(b"RIFF") && &head[8..] == b"CDXA"))
}

pub fn scan(paths: Vec<PathBuf>, allowed: &[&str]) -> (Imports, usize) {
    let mut items = vec![];
    let mut failed = 0;
    let mut seen = HashSet::new();
    for root in paths {
        if !root.is_dir() {
            items.push((root, None));
            continue;
        }
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(key) = dir.canonicalize() else {
                failed += 1;
                continue;
            };
            if !seen.insert(key) {
                continue;
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                failed += 1;
                continue;
            };
            for entry in entries {
                let Ok(entry) = entry else {
                    failed += 1;
                    continue;
                };
                let Ok(kind) = entry.file_type() else {
                    failed += 1;
                    continue;
                };
                let path = entry.path();
                if kind.is_dir() {
                    stack.push(path);
                    continue;
                }
                if kind.is_file()
                    && !entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with(".nwb-result-")
                    && path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| allowed.iter().any(|a| e.eq_ignore_ascii_case(a))
                            && (!e.eq_ignore_ascii_case("dat") || video_dat(&path)))
                {
                    items.push((path, Some(root.clone())));
                }
            }
        }
    }
    items.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    (items, failed)
}
pub fn apply_tree(p: &mut Preset, source: &Path, root: Option<&PathBuf>) {
    if !p.batch.tree || p.save_to_source_folder || p.output_dir.trim().is_empty() {
        return;
    }
    if let Some(root) = root
        && let Some(parent) = source.parent()
        && let Ok(rel) = parent.strip_prefix(root)
    {
        let mut dest = PathBuf::from(p.output_dir.trim());
        if let Some(name) = root.file_name() {
            dest.push(name)
        }
        p.output_dir = dest.join(rel).to_string_lossy().into_owned();
    }
}
pub fn save(dir: &Path, queue: &[QueueTask]) -> anyhow::Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    {
        use std::io::Write;
        let mut writer = std::io::BufWriter::new(&mut tmp);
        serde_json::to_writer(&mut writer, queue)?;
        writer.flush()?;
    }
    tmp.as_file().sync_all()?;
    tmp.persist(dir.join("queue.json"))?;
    Ok(())
}
pub fn load(dir: &Path, history: &[Record]) -> anyhow::Result<Vec<QueueTask>> {
    let file = dir.join("queue.json");
    if !file.exists() {
        return Ok(vec![]);
    }
    let mut q: Vec<QueueTask> =
        serde_json::from_reader(std::io::BufReader::new(fs::File::open(file)?))?;
    let by_id: std::collections::HashMap<_, _> = history.iter().map(|r| (&r.id, r)).collect();
    for t in &mut q {
        if let Some(r)=by_id.get(&t.id) && r.output.is_some() && r.input>0 && r.bytes>0 {
            t.sizes=Some((r.input,r.bytes));
        }
        t.active_run |= t.status == "Обработка";
        if t.is_finished() {
            t.active_run = false;
            continue;
        }
        if let Some(r) = by_id.get(&t.id)
            && r.status != "Остановлено"
        {
            t.active_run = false;
            t.output = r.output.clone();
            t.status = r.status.clone();
            t.result = r.message.clone();
            if t.output.is_some() {
                t.progress = 100
            }
        } else {
            t.status = "Ожидает".into();
            t.progress = 0;
            t.fps = None;
            t.result.clear();
        }
    }
    Ok(q)
}
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Record {
    pub id: String,
    pub source: PathBuf,
    pub output: Option<PathBuf>,
    pub status: String,
    pub message: String,
    pub input: u64,
    pub bytes: u64,
    pub key: u64,
    pub time: u64,
}
pub fn key(t: &QueueTask) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let mut p = t.preset.clone();
    p.batch = Default::default();
    p.name.clear();
    "mp4-v1".hash(&mut h);
    serde_json::to_vec(&(&p, &p.cuts, &p.fx, &p.audio_plan, p.track.as_deref()))
        .unwrap_or_default()
        .hash(&mut h);
    let mut stamp = |path: &Path| {
        path.hash(&mut h);
        if let Ok(m) = path.metadata() {
            m.len().hash(&mut h);
            m.modified().ok().hash(&mut h)
        }
    };
    stamp(&t.source);
    for mark in &p.watermarks {
        if !mark.font_path.is_empty() {
            stamp(Path::new(&mark.font_path));
        }
    }
    for path in &p.fx.join {
        stamp(path)
    }
    for a in p.audio_plan.iter().flatten() {
        if let Some(file) = &a.file {
            stamp(file)
        }
    }
    if p.intro_enabled {
        stamp(Path::new(&p.intro_path))
    }
    if p.outro_enabled {
        stamp(Path::new(&p.outro_path))
    }
    if let Some(path) = &p.subtitles.file {
        stamp(path)
    }
    h.finish()
}
impl Record {
    pub fn read(dir: &Path) -> Vec<Self> {
        use std::io::BufRead;
        let Ok(file) = fs::File::open(dir.join("history.jsonl")) else {
            return vec![];
        };
        std::io::BufReader::new(file)
            .lines()
            .map_while(Result::ok)
            .filter_map(|line| serde_json::from_str(&line).ok())
            .collect()
    }
    pub fn append(&self, dir: &Path) -> anyhow::Result<()> {
        use std::io::Write;
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("history.jsonl"))?;
        let line = format!("\n{}\n", serde_json::to_string(self)?);
        f.write_all(line.as_bytes())?;
        f.sync_data()?;
        Ok(())
    }
    pub fn reusable(&self, t: &QueueTask, key: u64) -> bool {
        self.source == t.source
            && self.key == key
            && self.bytes > 0
            && self
                .output
                .as_ref()
                .and_then(|p| p.metadata().ok())
                .is_some_and(|m| m.is_file() && m.len() == self.bytes)
    }
}
#[cfg(any(windows, test))]
fn shell_name(units: impl Iterator<Item = u16>) -> Vec<u16> {
    units.map(|u| if u == b'/' as u16 { b'\x5c' as u16 } else { u })
        .chain([0]).collect()
}

#[test]
fn shell_paths_preserve_unicode_and_unc() {
    for (input, expected) in [
        (r"D:/DOWNLOADS\Ёлки_1.mp4", r"D:\DOWNLOADS\Ёлки_1.mp4"),
        (r"//server/share/My Videos/Ёлки, 2.mp4", r"\\server\share\My Videos\Ёлки, 2.mp4"),
    ] {
        assert_eq!(shell_name(input.encode_utf16()), expected.encode_utf16().chain([0]).collect::<Vec<_>>());
    }
}

#[cfg(windows)]
fn select_file(file: &[u16]) -> anyhow::Result<()> {
    use std::{ffi::c_void, ptr};
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> i32;
        fn CoUninitialize();
        fn CoTaskMemFree(p: *mut c_void);
    }
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHParseDisplayName(name: *const u16, ctx: *mut c_void, item: *mut *mut c_void,
                              attrs: u32, result: *mut u32) -> i32;
        fn SHOpenFolderAndSelectItems(item: *const c_void, count: u32,
                                      children: *const *const c_void, flags: u32) -> i32;
    }
    // With zero children the shell selects the item described by the absolute PIDL.
    // RPC_E_CHANGED_MODE means the UI thread already has another COM apartment.
    let hr = unsafe {
        let init = CoInitializeEx(ptr::null_mut(), 2);
        anyhow::ensure!(init >= 0 || init as u32 == 0x80010106, "COM: 0x{init:08X}");
        let mut item = ptr::null_mut();
        let mut hr = SHParseDisplayName(file.as_ptr(), ptr::null_mut(), &mut item, 0, ptr::null_mut());
        if hr >= 0 {
            hr = SHOpenFolderAndSelectItems(item, 0, ptr::null(), 0);
            CoTaskMemFree(item);
        }
        if init >= 0 { CoUninitialize(); }
        hr
    };
    anyhow::ensure!(hr >= 0, "{} (0x{hr:08X})", crate::settings::pick(
        "Не удалось выделить файл в Проводнике", "Could not select file in Explorer"));
    Ok(())
}

pub fn shell(path: &Path, play: bool) -> anyhow::Result<()> {
    anyhow::ensure!(path.is_file(), "{}",crate::local_format!("Файл недоступен: {}","{nwb_part0} {}",[nwb_part0="File unavailable:"], path.display()));
    anyhow::ensure!(
        !play
            || path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| crate::app::VIDEO_EXTENSIONS
                    .iter()
                    .any(|e| ext.eq_ignore_ascii_case(e))),
        crate::settings::text("Неподдерживаемый тип видео")
    );
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let absolute = std::path::absolute(path)?;
        let file = shell_name(absolute.as_os_str().encode_wide());
        if play {
            #[link(name = "shell32")]
            unsafe extern "system" {
                fn ShellExecuteW(
                    hwnd: usize,
                    op: *const u16,
                    file: *const u16,
                    args: *const u16,
                    dir: *const u16,
                    show: i32,
                ) -> isize;
            }

            let null = std::ptr::null();
            anyhow::ensure!(
                unsafe { ShellExecuteW(0, null, file.as_ptr(), null, null, 1) } > 32,
                crate::settings::text("Не удалось открыть видео")
            );
        } else {
            select_file(&file)?;
        }
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("xdg-open")
            .arg(if play {
                path
            } else {
                path.parent().unwrap_or(path)
            })
            .spawn()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dvd_and_legacy_scan() {
        let dir=tempfile::tempdir().unwrap();
        let sub=dir.path().join("VIDEO_TS");
        fs::create_dir(&sub).unwrap();
        for name in ["VTS_01_1.VOB","clip.VrO","test.3GPP","a.QT","a.DIF","settings.dat","VIDEO_TS.IFO"] {
            fs::write(sub.join(name),b"some other data").unwrap();
        }
        fs::write(sub.join("AVSEQ01.DAT"),b"RIFF1234CDXA").unwrap();
        let (files,n)=scan(vec![dir.path().to_owned()],crate::app::VIDEO_EXTENSIONS);
        assert_eq!((files.len(),n),(6,0));
        assert!(files.iter().all(|(p,_)| !p.ends_with("settings.dat")));
    }
    #[test]
    fn nested_inputs_and_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Архив");
        let sub = root.join("Сезон 1");
        fs::create_dir_all(&sub).unwrap();
        for name in ["film.MKV", "notes.txt", ".nwb-result-X.mp4"] {
            fs::write(sub.join(name), b"1").unwrap()
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&root, sub.join("loop")).unwrap();
        let (files, n) = scan(
            vec![root.clone(), root.clone()],
            crate::app::VIDEO_EXTENSIONS,
        );
        assert_eq!(n, 0);
        assert_eq!(files.len(), 1);
        let mut p = Preset::default();
        p.batch.tree = true;
        p.save_to_source_folder = false;
        p.output_dir = "out".into();
        apply_tree(&mut p, &files[0].0, files[0].1.as_ref());
        assert_eq!(Path::new(&p.output_dir), Path::new("out/Архив/Сезон 1"));
    }
    #[test]
    fn rates_and_aliases() {
        let mut r = Rules {
            codecs: "H.265, AV1".into(),
            kbps: 2500,
            ..Default::default()
        };
        assert!(r.reason("hevc", 0).is_some());
        assert!(r.reason("av1", 0).is_some());
        assert!(r.reason("h264", 0).is_none());
        assert!(r.reason("h264", 2500000).is_some());
        assert!(r.reason("h264", 2500001).is_none());
        r.above = true;
        assert!(r.reason("h264", 2500001).is_some());
    }
    #[test]
    fn queue_round_trip_and_crash() {
        let dir = tempfile::tempdir().unwrap();
        let mut t = QueueTask::new("видео.mp4".into(), Preset::default());
        t.status = "Обработка".into();
        t.progress = 60;
        t.preset.cuts = vec![(0.2, 0.3)];
        t.preset.fx.speed = 1.5;
        t.preset.audio_plan = Some(vec![crate::audio::Track {
            delay: -230,
            ..Default::default()
        }]);
        t.preset.track = Some(std::sync::Arc::new(crate::subtitles::Track {
            name: "a".into(),
            ass: false,
            text: "Тест".into(),
            count: 1,
        }));
        for _ in 0..2 {
            save(dir.path(), std::slice::from_ref(&t)).unwrap()
        }
        let q = load(dir.path(), &[]).unwrap();
        let u = &q[0];
        assert!(u.active_run);
        assert_eq!(u.progress, 0);
        assert_eq!(u.status, "Ожидает");
        assert_eq!(key(&t), key(u));
        assert_eq!(u.preset.audio_plan.as_ref().unwrap()[0].delay, -230);
        assert_eq!(u.preset.track.as_ref().unwrap().text, "Тест");
        let r = Record {
            id: t.id,
            status: "Готово".into(),
            output: Some("out.mp4".into()),
            ..Default::default()
        };
        r.append(dir.path()).unwrap();
        let q = load(dir.path(), &Record::read(dir.path())).unwrap();
        assert!(!q[0].active_run);
        assert_eq!(q[0].progress, 100);
        assert_eq!(q[0].output, r.output);
    }
    #[test]
    fn skip_only_matching_existing_result() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("in.mp4");
        let out = d.path().join("out.mp4");
        fs::write(&src, b"456").unwrap();
        fs::write(&out, b"22").unwrap();
        let mut t = QueueTask::new(src.clone(), Preset::default());
        let r = Record {
            source: src.clone(),
            key: key(&t),
            bytes: 2,
            output: Some(out.clone()),
            ..Default::default()
        };
        t.preset.batch.done = true;
        assert!(r.reusable(&t, key(&t)));
        t.preset.cq += 1;
        assert!(!r.reusable(&t, key(&t)));
        t.preset.cq -= 1;
        fs::remove_file(out).unwrap();
        assert!(!r.reusable(&t, key(&t)));
        fs::write(src, b"1").unwrap();
        assert_ne!(r.key, key(&t));
    }
}
