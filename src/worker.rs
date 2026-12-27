use crate::media::{
    build_output_path, copy_file_dates, encoder_available, estimate_output_size, find_ffmpeg,
    find_ffprobe, run_encode, size_text,
};
use crate::{batch::Record, models::QueueTask};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};

#[derive(Debug)]
pub enum WorkerEvent {
    TaskStarted { id: String, preset_name: String },
    TaskPhase { id: String, message: String },
    Progress { id: String, percent: u8, fps: f64 },
    TaskFinished(Record),
    LogError(String),
    QueueFinished,
}

pub struct WorkerHandle {
    pub cancel: Arc<AtomicBool>,
    pub join: Option<JoinHandle<()>>,
}

impl WorkerHandle {
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub fn start_worker(
    tasks: Vec<QueueTask>,
    sender: mpsc::Sender<WorkerEvent>,
    dir: PathBuf,
) -> WorkerHandle {
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_thread = Arc::clone(&cancel);
    let join = thread::spawn(move || {
        let ffmpeg = find_ffmpeg();
        let ffprobe = find_ffprobe(ffmpeg.as_deref());
        let mut completed: std::collections::HashMap<_, _> = Record::read(&dir)
            .into_iter()
            .filter(|r| r.output.is_some())
            .map(|r| (r.key, r))
            .collect();
        for mut task in tasks {
            task.preset.prepare_copy();
            if cancel_thread.load(Ordering::Relaxed) {
                break;
            }
            let _ = sender.send(WorkerEvent::TaskStarted {
                id: task.id.clone(),
                preset_name: task.preset.name.clone(),
            });
            let key = crate::batch::key(&task);
            let input = std::iter::once(&task.source).chain(task.preset.fx.join.iter()).filter_map(|p|p.metadata().ok()).map(|m|m.len()).sum();
            let mut skipped = None;
            let outcome = (|| -> anyhow::Result<(PathBuf, String)> {
                let ffmpeg = ffmpeg
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!(crate::settings::text("FFmpeg не найден")))?;
                let ffprobe = ffprobe
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!(crate::settings::text("FFprobe не найден")))?;
                let rules = &task.preset.batch;
                if rules.done && completed.get(&key).is_some_and(|r| r.reusable(&task, key)) {
                    skipped = Some(crate::settings::text("Уже обработано").to_string());
                } else if rules.kbps > 0 || !rules.codecs.trim().is_empty() {
                    let info = crate::media::probe_media_interruptible(
                        &task.source,
                        ffprobe,
                        Some(&cancel_thread),
                    )?;
                    skipped = rules.reason(&info.video_codec, info.video_bps);
                }
                if skipped.is_some() {
                    anyhow::bail!("Пропущено")
                }
                if task.preset.hard_conflict() { anyhow::bail!("{}", crate::models::Preset::copy_error()); }
                if !task.preset.copy_video { encoder_available(&ffmpeg, &task.preset.codec)?; }
                let original_meta = std::fs::metadata(&task.source)?;
                let original_bytes = original_meta.len();
                let original_modified = original_meta.modified()?;
                if task.preset.mass_compression {
                    let _ = sender.send(WorkerEvent::TaskPhase {
                        id: task.id.clone(),
                        message: crate::settings::text("Пробное кодирование: оценка размера…").into(),
                    });
                    let estimate = estimate_output_size(
                        &ffmpeg,
                        &ffprobe,
                        &task.source,
                        &task.preset,
                        &cancel_thread,
                    )?;
                    if estimate.original_bytes != original_bytes
                        || std::fs::metadata(&task.source)?.modified()? != original_modified
                    {
                        anyhow::bail!(crate::settings::text("Исходник изменился во время оценки; обработка отменена."));
                    }
                    require_smaller(original_bytes, estimate.bytes, true)?;
                }
                if cancel_thread.load(Ordering::Relaxed) {
                    anyhow::bail!(crate::settings::text("Обработка остановлена пользователем"));
                }
                let output = build_output_path(&task.source, &task.preset)?;
                // Stage in the target directory (same filesystem); no partial
                // result at the final name and no overwrite of an existing file.
                let staging = tempfile::Builder::new()
                    .prefix(".nwb-result-")
                    .suffix(
                        if task.preset.copy_video || task.preset.track.is_some() && task.preset.subtitles.soft {
                            ".mkv"
                        } else {
                            ".mp4"
                        },
                    )
                    .tempfile_in(output.parent().unwrap_or_else(|| std::path::Path::new(".")))?
                    .into_temp_path();
                let _ = sender.send(WorkerEvent::TaskPhase {
                    id: task.id.clone(),
                    message: if task.preset.copy_video {crate::settings::pick("Копирование видео…","Copying video…").into()} else {crate::settings::text("Кодирование…").into()},
                });
                run_encode(
                    &ffmpeg,
                    &ffprobe,
                    &task.source,
                    &task.preset,
                    &staging,
                    &cancel_thread,
                    {
                        let tx = sender.clone();
                        let id = task.id.clone();
                        move |percent, fps| {
                            let _ = tx.send(WorkerEvent::Progress {
                                id: id.clone(),
                                percent,
                                fps,
                            });
                        }
                    },
                )?;
                let output_bytes = std::fs::metadata(&*staging)?.len();
                if cancel_thread.load(Ordering::Relaxed) {
                    anyhow::bail!(crate::settings::text("Обработка остановлена пользователем"));
                }
                let current = std::fs::metadata(&task.source)?;
                if current.len() != original_bytes || current.modified()? != original_modified {
                    anyhow::bail!(crate::settings::text("Исходник изменился во время обработки; результат не сохранён."));
                }
                if task.preset.mass_compression {
                    require_smaller(original_bytes, output_bytes, false)?;
                }
                // Refuse to publish (and especially to delete the original)
                // if the produced container cannot be read as a real video.
                if task.preset.copy_video || task.preset.mass_compression || task.preset.delete_source_after {
                    crate::media::probe_media(&staging, &ffprobe)?;
                }
                if cancel_thread.load(Ordering::Relaxed) {
                    anyhow::bail!(crate::settings::text("Обработка остановлена пользователем"));
                }
                // TempPath persist_noclobber is atomic/no-overwrite where supported;
                // on rejection/drop, only the temporary result is removed.
                staging.persist_noclobber(&output).map_err(|error| {
                    anyhow::anyhow!("{}",crate::local_format!("Не удалось сохранить результат без перезаписи: {error}","{nwb_part0} {error}",[nwb_part0="Cannot save without overwriting:"]))
                })?;
                let mut status = if task.preset.mass_compression {
                    crate::local_format!("Готово: {} → {}","{nwb_part0} {} → {}",[nwb_part0="Done:"],
                        size_text(original_bytes),
                        size_text(output_bytes)
                    )
                } else {
                    crate::settings::text("Готово").to_string()
                };
                if task.preset.save_file_dates {
                    if let Err(error) = copy_file_dates(&task.source, &output) {
                        status = crate::local_format!("Готово, но не удалось перенести даты файла: {error}","{nwb_part0} {error}",[nwb_part0="Done, but could not copy timestamps:"]);
                    }
                }
                if task.preset.delete_source_after && !cancel_thread.load(Ordering::Relaxed) {
                    let source_canonical = task
                        .source
                        .canonicalize()
                        .unwrap_or_else(|_| task.source.clone());
                    let output_canonical = output.canonicalize().unwrap_or_else(|_| output.clone());
                    let unchanged = std::fs::metadata(&task.source).ok().is_some_and(|meta| {
                        meta.len() == original_bytes
                            && meta.modified().ok() == Some(original_modified)
                    });
                    if source_canonical != output_canonical && unchanged {
                        match std::fs::remove_file(&task.source) {
                            Ok(()) => status.push_str(crate::settings::text(" (исходник удалён)")),
                            Err(error) => {
                                status = crate::local_format!("Готово, но не удалось удалить исходник: {error}","{nwb_part0} {error}",[nwb_part0="Done, but could not delete source:"])
                            }
                        }
                    } else {
                        status
                            .push_str(crate::settings::text(" (исходник сохранён: изменён или совпадает с результатом)"));
                    }
                }
                Ok((output, status))
            })();
            let mut r = Record {
                id: task.id,
                source: task.source,
                key,
                input,
                time: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs(),
                ..Default::default()
            };
            match outcome {
                Ok((output, message)) => {
                    r.status = "Готово".into();
                    r.message = message;
                    r.bytes = output.metadata().map(|m| m.len()).unwrap_or_default();
                    r.output = Some(output);
                    completed.insert(key, r.clone());
                }
                Err(error) => {
                    if let Some(reason) = skipped {
                        r.status = "Пропущено".into();
                        r.message = reason
                    } else {
                        r.status = if cancel_thread.load(Ordering::Relaxed) {
                            "Остановлено"
                        } else {
                            "Ошибка"
                        }
                        .into();
                        r.message = format!("{error:#}");
                    }
                }
            }
            if let Err(e) = r.append(&dir) {
                let _ = sender.send(WorkerEvent::LogError(e.to_string()));
            }
            let _ = sender.send(WorkerEvent::TaskFinished(r));
        }
        let _ = sender.send(WorkerEvent::QueueFinished);
    });
    WorkerHandle {
        cancel,
        join: Some(join),
    }
}

fn require_smaller(original: u64, candidate: u64, estimated: bool) -> anyhow::Result<()> {
    if candidate == 0 || candidate >= original {
        let detail = if estimated {
            crate::settings::text("по прогнозу экономии нет, кодирование пропущено")
        } else {
            crate::settings::text("итоговый файл не меньше исходника, результат отклонён")
        };
        anyhow::bail!(
            "{}",crate::local_format!("Сжатие выполнено неудачно: {detail} ({} → {}).","{nwb_part0} {detail} ({} → {}).",[nwb_part0="Compression failed:"],
            size_text(original),
            size_text(candidate)
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejected_temp_and_existing_destination_are_safe() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("original.mp4");
        let destination = dir.path().join("existing.mp4");
        std::fs::write(&source, [1u8; 100]).unwrap();
        std::fs::write(&destination, [2u8; 20]).unwrap();
        let tmp = tempfile::Builder::new()
            .suffix(".mp4")
            .tempfile_in(dir.path())
            .unwrap()
            .into_temp_path();
        std::fs::write(&*tmp, [3u8; 110]).unwrap();
        let path = tmp.to_path_buf();
        assert!(require_smaller(100, 110, false).is_err());
        drop(tmp);
        assert!(!path.exists());
        assert_eq!(std::fs::read(&source).unwrap(), vec![1u8; 100]);
        let tmp = tempfile::Builder::new()
            .suffix(".mp4")
            .tempfile_in(dir.path())
            .unwrap()
            .into_temp_path();
        std::fs::write(&*tmp, [3u8; 10]).unwrap();
        assert!(tmp.persist_noclobber(&destination).is_err());
        assert_eq!(std::fs::read(&destination).unwrap(), vec![2u8; 20]);
        assert_eq!(std::fs::read(&source).unwrap(), vec![1u8; 100]);
    }

    #[test]
    fn mass_rejects_equal_larger_and_zero() {
        for estimate in [true, false] {
            assert!(require_smaller(100, 99, estimate).is_ok());
            assert!(require_smaller(100, 100, estimate).is_err());
            assert!(require_smaller(100, 101, estimate).is_err());
            assert!(require_smaller(100, 0, estimate).is_err());
        }
    }
}
