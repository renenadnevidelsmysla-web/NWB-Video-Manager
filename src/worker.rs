use crate::media::{
    build_output_path, copy_file_dates, encoder_available, estimate_output_size,
    find_ffprobe, run_encode, size_text,
};
use crate::{batch::Record, models::QueueTask};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};

#[derive(Debug)]
pub enum WorkerEvent {
    ChaptersOmitted(PathBuf),
    TaskStarted { id: String, preset_name: String },
    TaskPhase { id: String, message: String },
    Progress { id: String, percent: u8, fps: f64 },
    TaskFinished(Record),
    LogError(String),
    QueueFinished,
}

pub struct WorkerHandle {
    pub cancel: Arc<AtomicBool>,
    pub finish_current: Arc<AtomicBool>,
    pub join: Option<JoinHandle<()>>,
}

impl WorkerHandle {
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub fn start_worker(
    mut tasks: Vec<QueueTask>,
    sender: mpsc::Sender<WorkerEvent>,
    dir: PathBuf,
) -> WorkerHandle {
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_thread = Arc::clone(&cancel);
    let finish_current=Arc::new(AtomicBool::new(false));
    let drain=finish_current.clone();
    let join = thread::spawn(move || {
        let mut verified=std::collections::HashSet::new();
        let shared=protect_shared_inputs(&mut tasks);

        let mut completed: std::collections::HashMap<_, _> = Record::read(&dir)
            .into_iter()
            .filter(|r| r.output.is_some())
            .map(|r| (r.key, r))
            .collect();
        for (index,mut task) in tasks.into_iter().enumerate() {
            if index>0 && drain.load(Ordering::Acquire){break;}
            task.preset.prepare_copy();
            let ffmpeg=crate::media::engine(&task.preset);
            let ffprobe=find_ffprobe(ffmpeg.as_deref());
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
                for path in input_files(&task) {
                    if !path.is_file() {
                        anyhow::bail!("{} {}",crate::settings::pick("Файл недоступен","File unavailable"),path.display());
                    }
                }
                if !task.preset.copy_video {
                    let key=(ffmpeg.clone(),task.preset.codec.clone());
                    if !verified.contains(&key){
                        encoder_available(ffmpeg,&task.preset.codec)?;
                        verified.insert(key);
                    }
                }
                let original_meta = std::fs::metadata(&task.source)?;
                let original_bytes = original_meta.len();
                let original_modified = original_meta.modified()?;
                if task.preset.auto_cq && !task.preset.copy_video{
                    let _=sender.send(WorkerEvent::TaskPhase{id:task.id.clone(),message:crate::settings::pick("Автоподбор CQ","Auto CQ").into()});
                    task.preset.cq=crate::quality::optimal(&task.source,&task.preset,&cancel_thread)?;
                }
                let mut enhancement=None;
                let mut upscale=None;
                if !task.preset.copy_video && (task.preset.fps_mode!="source" || task.preset.resolution_mode!="source"){
                    let m=crate::media::probe_media_interruptible(&task.source,ffprobe,Some(&cancel_thread))?;
                    let plan=crate::enhance::plan(&task.preset,&m);
                    enhancement=crate::enhance::notice(plan);
                    if plan.0>1 { upscale=Some(m); }
                }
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
                if task.preset.delete_source_after {
                    let _=sender.send(WorkerEvent::TaskPhase{id:task.id.clone(),message:crate::settings::pick("Проверка исходника…","Verifying original…").into()});
                    verify_decode(ffmpeg,&task.source,&cancel_thread)?;
                }
                let output = build_output_path(&task.source, &task.preset)?;
                // Stage in the target directory (same filesystem); no partial
                // result at the final name and no overwrite of an existing file.
                let staging = tempfile::Builder::new()
                    .prefix(".nwb-result-")
                    .suffix(".mp4")
                    .tempfile_in(output.parent().unwrap_or_else(|| std::path::Path::new(".")))?
                    .into_temp_path();
                // Resolve per source, after any CQ tests. Keep the saved preset on Auto.
                if let Some(info)=&upscale {
                    task.preset.upscale_streams=crate::enhance::streams(&task.preset,info,&cancel_thread);
                }
                let mut retried=false;
                let mut description=String::new();
                let mut announced=false;
                loop {
                    if let Some(label)=enhancement {
                        description=format!("Video2X · {label}");
                        if upscale.is_some() {
                            let streams=if retried {"2 → 1"}else if task.preset.upscale_streams==2 {"2"}else{"1"};
                            description.push_str(&format!(" · {} {streams}",crate::enhance::streams_label()));
                        }
                    }
                    let _ = sender.send(WorkerEvent::TaskPhase {
                        id: task.id.clone(),
                        message: if enhancement.is_some() { description.clone() } else if task.preset.copy_video {crate::settings::pick("Копирование видео…","Copying video…").into()} else {crate::settings::text("Кодирование…").into()},
                    });
                    let start=std::time::Instant::now();
                    let mut progressed=false;
                    let result=run_encode(&ffmpeg,&ffprobe,&task.source,&task.preset,&staging,&cancel_thread,
                        || {
                            if !announced {
                                announced=true;
                                let _=sender.send(WorkerEvent::ChaptersOmitted(task.source.clone()));
                            }
                        },
                        |percent,fps| {
                            progressed|=percent>0 || fps>0.;
                            let _=sender.send(WorkerEvent::Progress{id:task.id.clone(),percent,fps});
                        });
                    // A driver can reject a second context. Retry only on startup,
                    // always against the unpublished temporary output.
                    if result.is_err() && upscale.is_some() && task.preset.upscale_streams==2
                        && !progressed && start.elapsed().as_secs()<120 && !cancel_thread.load(Ordering::Acquire) {
                        task.preset.upscale_streams=1;
                        retried=true;
                        continue;
                    }
                    result?;
                    break;
                }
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
                if task.preset.delete_source_after {
                    let _=sender.send(WorkerEvent::TaskPhase{id:task.id.clone(),message:crate::settings::pick("Проверка результата перед удалением исходника…","Verifying output before deleting original…").into()});
                    verify_decode(ffmpeg,&staging,&cancel_thread)?;
                    std::fs::OpenOptions::new().write(true).open(&*staging)?.sync_all()?;
                }
                if cancel_thread.load(Ordering::Acquire){anyhow::bail!(crate::settings::text("Обработка остановлена пользователем"));}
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
                    // Reopen by final name after publication. Any uncertainty keeps the input.
                    let source_canonical = task.source.canonicalize()?;
                    let output_canonical = output.canonicalize()?;
                    let file=std::fs::File::open(&output)?;
                    let published=file.metadata()?;
                    anyhow::ensure!(published.is_file() && output_bytes>0 && published.len()==output_bytes,"Output missing or changed");
                    crate::media::probe_media_interruptible(&output,ffprobe,Some(&cancel_thread))?;
                    let unchanged = std::fs::metadata(&task.source).ok().is_some_and(|meta| {
                        meta.len() == original_bytes
                            && meta.modified().ok() == Some(original_modified)
                    });
                    if source_canonical != output_canonical && unchanged && output.is_file()
                        && output.metadata()?.len()==output_bytes && !cancel_thread.load(Ordering::Acquire) {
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
                if shared.contains(&task.id) {
                    status.push_str(crate::settings::pick(" · исходник используется повторно и сохранён"," · shared source kept"));
                }
                if enhancement.is_some(){status=format!("{description} · {status}");}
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
        finish_current,
        join: Some(join),
    }
}

fn verify_decode(ffmpeg:&std::path::Path, path:&std::path::Path, stop:&AtomicBool)->anyhow::Result<()> {
    let check=crate::media::output_interruptible(crate::media::hidden_command(ffmpeg)
        .args(["-nostdin","-v","error","-xerror","-err_detect","explode","-i"]).arg(path)
        .args(["-map","0:V:0","-map","0:a?","-c:v","rawvideo","-threads:v","1","-c:a","pcm_s16le","-abort_on","empty_output_stream","-f","null","-"]),Some(stop))?;
    anyhow::ensure!(check.status.success() && check.stderr.is_empty(),"{} {}",
        crate::settings::pick("Проверка видео не пройдена. Исходник сохранён.","Video verification failed. Original kept."),
        String::from_utf8_lossy(&check.stderr));
    Ok(())
}

fn input_files(task:&QueueTask) -> Vec<&std::path::Path> {
    let p=&task.preset;
    let mut files=vec![task.source.as_path()];
    files.extend(p.fx.join.iter().map(|f| f.as_path()));
    if p.intro_enabled && !p.intro_path.trim().is_empty(){files.push(p.intro_path.as_ref());}
    // An outro with a duration threshold may be unused. Only protect it from deletion.
    if p.outro_enabled && !p.outro_min_duration_enabled && !p.outro_path.trim().is_empty(){files.push(p.outro_path.as_ref());}
    files.extend(p.audio_plan.iter().flatten().filter(|t|t.enabled).filter_map(|t|t.file.as_deref()));
    files
}

fn protect_shared_inputs(tasks:&mut [QueueTask])->std::collections::HashSet<String>{
    let mut protected=std::collections::HashSet::new();
    if !tasks.iter().any(|t| t.preset.delete_source_after){return protected;}
    let identity=|p:&std::path::Path| p.canonicalize().unwrap_or_else(|_|p.to_owned());
    let mut seen=std::collections::HashSet::new();
    let mut shared=std::collections::HashSet::new();
    for task in tasks.iter(){
        let mut paths=input_files(task);
        let p=&task.preset;
        if p.outro_enabled && p.outro_min_duration_enabled && !p.outro_path.is_empty(){paths.push(p.outro_path.as_ref());}
        for path in paths{
            let key=identity(path);
            if !seen.insert(key.clone()){ shared.insert(key); }
        }
    }
    for task in tasks{
        if task.preset.delete_source_after && shared.contains(&identity(&task.source)){
            task.preset.delete_source_after=false;
            protected.insert(task.id.clone());
        }
    }
    protected
}

#[test]
fn shared_sources_are_kept_even_for_join_and_conditional_outro(){
    let mut tasks:Vec<_>=["a","a","b","c","d","e"].into_iter().map(|p|{
        let mut t=QueueTask::new(p.into(),Default::default());
        t.preset.delete_source_after=true;t
    }).collect();
    tasks[5].preset.fx.join.push("b".into());
    tasks[5].preset.outro_enabled=true;
    tasks[5].preset.outro_min_duration_enabled=true;
    tasks[5].preset.outro_path="c".into();
    assert_eq!(protect_shared_inputs(&mut tasks).len(),4);
    assert!(tasks[..4].iter().all(|t|!t.preset.delete_source_after));
    assert!(tasks[4].preset.delete_source_after);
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

#[test]
#[ignore = "runs the bundled FFmpeg and ffprobe"]
fn finish_current_leaves_rest_pending() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("input.mp4");
    let ffmpeg = crate::media::find_ffmpeg().unwrap();
    assert!(crate::media::hidden_command(&ffmpeg)
        .args(["-v","error","-f","lavfi","-i","testsrc2=size=160x96:rate=25","-t","2","-c:v","mpeg4"])
        .arg(&path).status()?.success());
    let mut preset=crate::models::Preset::default();
    preset.copy_video=true;
    let jobs:Vec<_>=(0..3).map(|_|QueueTask::new(path.clone(),preset.clone())).collect();
    crate::batch::save(dir.path(),&jobs)?;
    let (tx,rx)=mpsc::channel();
    let mut worker=start_worker(jobs,tx,dir.path().to_owned());
    worker.finish_current.store(true,Ordering::Release);
    worker.join.take().unwrap().join().unwrap();
    let results=Record::read(dir.path());
    assert_eq!(results.len(),1);
    assert_eq!(results[0].status,"Готово","{}",results[0].message);
    assert!(path.exists());
    assert!(results[0].output.as_ref().unwrap().is_file());
    assert!(matches!(rx.try_iter().last(),Some(WorkerEvent::QueueFinished)));
    let restored=crate::batch::load(dir.path(),&results)?;
    assert_eq!(restored[0].status,"Готово");
    assert_eq!(restored[1].status,"Ожидает");
    assert_eq!(restored[2].status,"Ожидает");
    Ok(())
}

#[test]
#[ignore = "requires FFmpeg with libx264"]
fn delete_only_after_decodable_export() -> anyhow::Result<()> {
    let dir=tempfile::tempdir()?;
    let ff=crate::media::find_ffmpeg().unwrap();
    let good=dir.path().join("good.mp4");
    assert!(crate::media::hidden_command(&ff)
        .args(["-v","error","-f","lavfi","-i","testsrc2=size=320x180:rate=25","-t","2","-c:v","mpeg4","-movflags","+faststart"])
        .arg(&good).status()?.success());
    let broken=dir.path().join("truncated.mp4");
    let bytes=std::fs::read(&good)?;
    let partial=&bytes[..bytes.len()/2];
    std::fs::write(&broken,partial)?;
    let probe=crate::media::find_ffprobe(Some(&ff)).unwrap();
    assert!(crate::media::probe_media(&broken,&probe).is_ok());
    assert!(verify_decode(&ff,&broken,&AtomicBool::new(false)).is_err());
    let mut preset=crate::models::Preset::default();
    preset.codec="libx264".into();
    preset.delete_source_after=true;
    preset.mass_compression=false;
    let (tx,_rx)=mpsc::channel();
    let tasks=[broken.clone(),good.clone()].map(|p|QueueTask::new(p,preset.clone()));
    let mut handle=start_worker(tasks.into(),tx,dir.path().to_owned());
    handle.join.take().unwrap().join().unwrap();
    let r=Record::read(dir.path());
    assert_eq!(r.len(),2);
    assert_eq!(r[0].status,"Ошибка");
    assert_eq!(std::fs::read(&broken)?,partial);
    assert!(r[0].output.is_none());
    assert_eq!(r[1].status,"Готово","{}",r[1].message);
    assert!(!good.exists());
    verify_decode(&ff,r[1].output.as_ref().unwrap(),&AtomicBool::new(false))?;
    Ok(())
}
