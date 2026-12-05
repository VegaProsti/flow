use crate::{
    engine::{Engine, EngineEvent},
    metadata::MetadataService,
    model::*,
    store::Store,
};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, RwLock,
    },
    time::Duration,
};
type Notifier = Box<dyn Fn(&Snapshot) + Send + Sync>;
pub struct Service {
    pub state: Mutex<Snapshot>,
    pub maintenance: RwLock<()>,
    pub store: Store,
    pub engine: Engine,
    pub metadata: MetadataService,
    stops: Mutex<HashMap<String, Arc<AtomicBool>>>,
    meta: Mutex<HashSet<String>>,
    metadata_pending: Mutex<HashSet<String>>,
    pub closing: Arc<AtomicBool>,
    notify: Mutex<Option<Notifier>>,
    _lock: std::fs::File,
}
impl Service {
    pub fn new(root: PathBuf, engines: PathBuf, folder: PathBuf) -> AppResult<Arc<Self>> {
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join("app.lock"))
            .map_err(|e| e.to_string())?;
        fs2::FileExt::try_lock_exclusive(&lock)
            .map_err(|_| "Поток уже запущен. Откройте существующее окно.".to_string())?;
        let store = Store::new(root.clone());
        let state = store.load(folder)?;
        let engine = Engine::new(engines);
        Ok(Arc::new(Self {
            state: Mutex::new(state),
            maintenance: RwLock::new(()),
            store,
            metadata: MetadataService {
                engine: engine.clone(),
                cache: root.join("covers"),
            },
            engine,
            stops: Mutex::new(HashMap::new()),
            meta: Mutex::new(HashSet::new()),
            metadata_pending: Mutex::new(HashSet::new()),
            closing: Arc::new(AtomicBool::new(false)),
            notify: Mutex::new(None),
            _lock: lock,
        }))
    }
    pub fn notifier(&self, f: Notifier) {
        *self.notify.lock().unwrap() = Some(f);
    }
    pub fn snapshot(&self) -> Snapshot {
        self.state.lock().unwrap().clone()
    }
    pub fn change<T>(&self, f: impl FnOnce(&mut Snapshot) -> AppResult<T>) -> AppResult<T> {
        let mut state = self.state.lock().unwrap();
        let mut next = state.clone();
        let r = f(&mut next)?;
        next.revision += 1;
        self.store.save(&next)?;
        {
            let old: HashSet<_> = state.tasks.iter().map(|t| t.id.as_str()).collect();
            let mut pending = self.metadata_pending.lock().unwrap();
            pending.extend(
                next.tasks
                    .iter()
                    .filter(|t| !old.contains(t.id.as_str()))
                    .map(|t| t.id.clone()),
            );
            pending.retain(|id| next.tasks.iter().any(|t| &t.id == id && !t.metadata_done));
        }
        *state = next;
        if let Some(n) = self.notify.lock().unwrap().as_ref() {
            n(&state);
        }
        Ok(r)
    }
    pub fn action(&self, id: &str, action: &str) -> AppResult<()> {
        // A stopped generation retains its process slot until its worker actually exits.
        self.change(|s| s.action(id, action))?;
        if ["resume", "retry"].contains(&action) {
            let state = self.state.lock().unwrap();
            let mut pending = self.metadata_pending.lock().unwrap();
            pending.extend(
                state
                    .tasks
                    .iter()
                    .filter(|t| t.id == id && !t.metadata_done)
                    .map(|t| t.id.clone()),
            );
        }
        if ["pause", "cancel", "remove"].contains(&action) {
            if let Some(stop) = self.stops.lock().unwrap().get(id) {
                stop.store(true, Ordering::SeqCst);
            }
        }
        Ok(())
    }
    pub fn start(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        std::thread::spawn(move || {
            while let Some(service) = weak.upgrade() {
                if !service.closing.load(Ordering::SeqCst) {
                    service.tick();
                }
                drop(service);
                std::thread::sleep(Duration::from_millis(200));
            }
        });
    }
    fn tick(self: &Arc<Self>) {
        if !self.engine.ready() {
            return;
        }
        let snapshot = self.snapshot();
        for id in snapshot.ready_ids() {
            let mut stops = self.stops.lock().unwrap();
            if stops.len() >= snapshot.settings.parallel || stops.contains_key(&id) {
                continue;
            }
            let stop = Arc::new(AtomicBool::new(false));
            let task = self.change(|s| {
                if s.queue_paused || self.closing.load(Ordering::SeqCst) {
                    return Err("Очередь остановлена.".into());
                }
                let t = s
                    .tasks
                    .iter_mut()
                    .find(|t| t.id == id && t.state == TaskState::Queued)
                    .ok_or("Задача изменилась.")?;
                t.state = TaskState::Preparing;
                t.generation += 1;
                Ok(t.clone())
            });
            let Ok(task) = task else {
                continue;
            };
            stops.insert(id.clone(), stop.clone());
            drop(stops);
            let service = self.clone();
            let mut engine = self.engine.clone();
            engine.youtube_cookie_file = snapshot.settings.youtube_cookie_file.clone();
            std::thread::spawn(move || {
                let _maintenance = service.maintenance.read().unwrap();
                let result = engine.download(&task, stop.clone(), |event| {
                    let mut s = service.state.lock().unwrap();
                    if let Some(t) = s.tasks.iter_mut().find(|t| {
                        t.id == task.id && t.generation == task.generation && t.state.active()
                    }) {
                        match event {
                            EngineEvent::Progress {
                                percent,
                                speed,
                                eta,
                            } => {
                                t.state = TaskState::Downloading;
                                t.progress = percent;
                                t.speed = speed;
                                t.eta = eta;
                            }
                            EngineEvent::Processing => {
                                t.state = TaskState::Processing;
                                t.speed = None;
                                t.eta = None;
                            }
                            EngineEvent::Title(title) => t.title = title,
                            EngineEvent::File(_) => {}
                        }
                        s.revision += 1;
                        if let Some(n) = service.notify.lock().unwrap().as_ref() {
                            n(&s);
                        }
                    }
                });
                let info = result
                    .as_ref()
                    .ok()
                    .and_then(|path| crate::media::inspect(&engine.root, path, stop.clone()).ok());
                let saved = service.finish_download(&task, result, info);
                if let Err(e) = saved {
                    service.runtime_error(e);
                }
                service.stops.lock().unwrap().remove(&task.id);
            });
        }
        let snapshot = self.snapshot();
        let pending = self.metadata_pending.lock().unwrap().clone();
        for t in snapshot.tasks.iter().filter(|t| pending.contains(&t.id)) {
            if self.closing.load(Ordering::SeqCst) {
                break;
            }
            let mut meta = self.meta.lock().unwrap();
            if meta.len() >= 2 {
                break;
            }
            if !meta.insert(t.id.clone()) {
                continue;
            }
            drop(meta);
            let task = t.clone();
            let service = self.clone();
            let mut metadata = self.metadata.clone();
            metadata.engine.youtube_cookie_file = snapshot.settings.youtube_cookie_file.clone();
            std::thread::spawn(move || {
                let _maintenance = service.maintenance.read().unwrap();
                let result = metadata.fetch(&task.url, service.closing.clone());
                let saved = service.change(|s| {
                    if service.closing.load(Ordering::SeqCst) {
                        return Ok(());
                    }
                    if let Some(t) = s.tasks.iter_mut().find(|t| t.id == task.id) {
                        t.metadata_done = true;
                        if let Ok(m) = result {
                            t.title = m.title;
                            t.duration = m.duration;
                            t.cover_id = m.cover_id;
                        }
                    }
                    Ok(())
                });
                if let Err(e) = saved {
                    service.runtime_error(e);
                }
                service.meta.lock().unwrap().remove(&task.id);
            });
        }
    }
    fn finish_download(
        &self,
        task: &Task,
        result: AppResult<PathBuf>,
        info: Option<FileInfo>,
    ) -> AppResult<()> {
        let mut state = self.state.lock().unwrap();
        let Some(current) = state
            .tasks
            .iter_mut()
            .find(|t| t.id == task.id && t.generation == task.generation && t.state.active())
        else {
            // A paused/cancelled generation keeps its staged file for a later retry.
            // If its record was removed while this worker was shutting down, the
            // stage may have appeared just after the action checked for it.
            if !state.tasks.iter().any(|t| t.id == task.id)
                && !state
                    .abandoned_staging
                    .iter()
                    .any(|entry| entry.id == task.id)
            {
                if let Some(abandoned) = crate::storage::remember_abandoned(task)? {
                    let mut next = state.clone();
                    next.abandoned_staging.push(abandoned);
                    self.store.save(&next)?;
                    *state = next;
                }
            }
            return Ok(());
        };
        match result.and_then(|path| crate::files::publish(&current.folder, &path)) {
            Ok(path) => {
                current.final_path = Some(path);
                current.file_info = info;
                current.state = TaskState::Completed;
                current.progress = Some(100.);
                current.error = None;
            }
            Err(error) => {
                current.state = TaskState::Failed;
                current.error = Some(error);
            }
        }
        current.speed = None;
        current.eta = None;
        state.revision += 1;
        // A moved file cannot be rolled back with the snapshot: keep its path in
        // memory even if persistence fails, so a subsequent save can recover it.
        let saved = self.store.save(&state);
        if let Some(notify) = self.notify.lock().unwrap().as_ref() {
            notify(&state);
        }
        saved
    }
    fn runtime_error(&self, error: String) {
        let mut s = self.state.lock().unwrap();
        s.notice = Some(error);
        s.queue_paused = true;
        for t in &mut s.tasks {
            if t.state.active() {
                t.state = TaskState::Paused;
                t.generation += 1;
                t.speed = None;
                t.eta = None;
            }
        }
        s.revision += 1;
        if let Some(n) = self.notify.lock().unwrap().as_ref() {
            n(&s);
        }
        drop(s);
        for stop in self.stops.lock().unwrap().values() {
            stop.store(true, Ordering::SeqCst);
        }
    }
    // Caller holds the maintenance write lock, so no download can modify stages.
    pub fn clean_storage(&self) -> AppResult<crate::storage::StorageInfo> {
        let mut state = self.state.lock().unwrap();
        let info = crate::storage::clean(&state, &self.metadata.cache)?;
        let mut next = state.clone();
        crate::storage::prune_abandoned(&mut next);
        if next.abandoned_staging.len() != state.abandoned_staging.len() {
            next.revision += 1;
            self.store.save(&next)?;
            *state = next;
            if let Some(notify) = self.notify.lock().unwrap().as_ref() {
                notify(&state);
            }
        }
        Ok(info)
    }

    pub fn shutdown(&self) -> AppResult<()> {
        self.shutdown_with_timeout(Duration::from_secs(12))
    }

    fn shutdown_with_timeout(&self, timeout: Duration) -> AppResult<()> {
        self.closing.store(true, Ordering::SeqCst);
        for stop in self.stops.lock().unwrap().values() {
            stop.store(true, Ordering::SeqCst);
        }
        let saved = self.change(|s| {
            let mut interrupted = false;
            for t in &mut s.tasks {
                if t.state.active() || t.state == TaskState::Queued {
                    interrupted = true;
                    t.state = TaskState::Paused;
                    t.generation += 1;
                    t.speed = None;
                    t.eta = None;
                }
            }
            s.queue_paused |= interrupted;
            Ok(())
        });
        if let Err(error) = &saved {
            self.runtime_error(error.clone());
        }
        let started = std::time::Instant::now();
        loop {
            if self.stops.lock().unwrap().is_empty() && self.meta.lock().unwrap().is_empty() {
                if saved.is_err() {
                    self.closing.store(false, Ordering::SeqCst);
                }
                return saved;
            }
            let remaining = timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                break;
            }
            std::thread::sleep(remaining.min(Duration::from_millis(100)));
        }
        // Download stop tokens stay set and generations stay invalidated. Let the
        // open window resume normal scheduling without reviving stopped workers.
        self.closing.store(false, Ordering::SeqCst);
        Err("Завершение процессов ещё продолжается. Подождите и повторите.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn storage_failure_stops_all_generations() {
        let dir = tempfile::tempdir().unwrap();
        let service = Service::new(
            dir.path().join("state"),
            dir.path().join("engines"),
            dir.path().to_path_buf(),
        )
        .unwrap();
        service
            .change(|s| {
                s.add_batch(
                    "https://example.com/a\nhttps://example.com/b",
                    Options::default(),
                )
            })
            .unwrap();
        let signals: Vec<_> = service
            .snapshot()
            .tasks
            .iter()
            .map(|t| {
                let stop = Arc::new(AtomicBool::new(false));
                service
                    .stops
                    .lock()
                    .unwrap()
                    .insert(t.id.clone(), stop.clone());
                stop
            })
            .collect();
        service
            .change(|s| {
                for t in &mut s.tasks {
                    t.state = TaskState::Downloading;
                    t.generation = 1;
                }
                Ok(())
            })
            .unwrap();
        service.runtime_error("Диск недоступен".into());
        assert!(signals.iter().all(|s| s.load(Ordering::SeqCst)));
        assert!(service
            .snapshot()
            .tasks
            .iter()
            .all(|t| t.state == TaskState::Paused && t.generation > 1));
    }
    #[test]
    fn unsuccessful_shutdown_unlocks_the_scheduler_but_preserves_stopped_work() {
        let dir = tempfile::tempdir().unwrap();
        let service = Service::new(
            dir.path().join("state"),
            dir.path().join("engines"),
            dir.path().to_path_buf(),
        )
        .unwrap();
        let id = service
            .change(|s| {
                Ok(
                    s.add_batch("https://example.com/video", Options::default())?
                        .added
                        .remove(0),
                )
            })
            .unwrap();
        let token = Arc::new(AtomicBool::new(false));
        service
            .stops
            .lock()
            .unwrap()
            .insert(id.clone(), token.clone());

        assert!(service.shutdown_with_timeout(Duration::ZERO).is_err());
        assert!(!service.closing.load(Ordering::SeqCst));
        assert!(token.load(Ordering::SeqCst));
        assert_eq!(service.snapshot().tasks[0].state, TaskState::Paused);
        assert!(service.snapshot().ready_ids().is_empty());
        assert!(service.stops.lock().unwrap().contains_key(&id));
    }

    #[test]
    fn cleanup_of_removed_task_is_persisted_without_exposing_history() {
        let dir = tempfile::tempdir().unwrap();
        let state_dir = dir.path().join("state");
        let service = Service::new(
            state_dir.clone(),
            dir.path().join("engines"),
            dir.path().to_path_buf(),
        )
        .unwrap();
        let id = service
            .change(|s| {
                let id = s
                    .add_batch("https://example.com/video", Options::default())?
                    .added
                    .remove(0);
                s.tasks[0].state = TaskState::Failed;
                Ok(id)
            })
            .unwrap();
        let stage = dir.path().join(format!("Поток-{}", &id[..8]));
        std::fs::create_dir(&stage).unwrap();
        std::fs::write(stage.join("video.part"), b"partial").unwrap();
        let kept = dir.path().join("kept.mp4");
        std::fs::write(&kept, b"keep").unwrap();
        service.action(&id, "remove").unwrap();
        let state = service.snapshot();
        assert!(state.tasks.is_empty());
        assert_eq!(state.abandoned_staging.len(), 1);
        assert!(!serde_json::to_value(state)
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("abandoned_staging"));
        drop(service);

        let service = Service::new(
            state_dir,
            dir.path().join("engines"),
            dir.path().to_path_buf(),
        )
        .unwrap();
        {
            let _guard = service.maintenance.write().unwrap();
            let info = service.clean_storage().unwrap();
            assert_eq!(info.removed_bytes, 7);
        }
        let restored = service.store.load(dir.path().to_path_buf()).unwrap();
        assert!(restored.tasks.is_empty());
        assert!(restored.abandoned_staging.is_empty());
        assert!(!stage.exists());
        assert!(kept.is_file());
    }

    #[test]
    fn removed_task_stage_created_during_stop_is_tracked_on_worker_exit() {
        let dir = tempfile::tempdir().unwrap();
        let service = Service::new(
            dir.path().join("state"),
            dir.path().join("engines"),
            dir.path().to_path_buf(),
        )
        .unwrap();
        service
            .change(|s| {
                s.add_batch("https://example.com/video", Options::default())?;
                s.tasks[0].state = TaskState::Downloading;
                Ok(())
            })
            .unwrap();
        let task = service.snapshot().tasks[0].clone();
        service.action(&task.id, "cancel").unwrap();
        service.action(&task.id, "remove").unwrap();
        assert!(service.snapshot().abandoned_staging.is_empty());

        let stage = dir.path().join(format!("Поток-{}", &task.id[..8]));
        std::fs::create_dir(&stage).unwrap();
        std::fs::write(stage.join("video.part"), b"partial").unwrap();
        service
            .finish_download(&task, Err("cancel".into()), None)
            .unwrap();
        assert_eq!(service.snapshot().abandoned_staging.len(), 1);
    }

    #[test]
    fn stale_completion_keeps_staged_file_and_save_failure_keeps_final_path() {
        let dir = tempfile::tempdir().unwrap();
        let service = Service::new(
            dir.path().join("state"),
            dir.path().join("bin"),
            dir.path().to_path_buf(),
        )
        .unwrap();
        service
            .change(|s| {
                s.add_batch("https://example.com/video", Options::default())?;
                s.tasks[0].state = TaskState::Downloading;
                Ok(())
            })
            .unwrap();
        let task = service.snapshot().tasks[0].clone();
        let staging = dir.path().join("staging");
        std::fs::create_dir(&staging).unwrap();
        let file = staging.join("video.mp4");
        std::fs::write(&file, b"test media").unwrap();
        service.action(&task.id, "pause").unwrap();
        service
            .change(|s| {
                s.tasks[0].state = TaskState::Downloading;
                Ok(())
            })
            .unwrap();
        service
            .finish_download(&task, Ok(file.clone()), None)
            .unwrap();
        assert!(file.exists());
        assert!(!dir.path().join("video.mp4").exists());
        assert!(service.snapshot().tasks[0].final_path.is_none());

        service
            .change(|s| {
                s.tasks[0].state = TaskState::Downloading;
                Ok(())
            })
            .unwrap();
        let current = service.snapshot().tasks[0].clone();
        std::fs::create_dir(service.store.root.join("state.tmp")).unwrap();
        assert!(service
            .finish_download(&current, Ok(file.clone()), None)
            .is_err());
        let completed = service.snapshot().tasks[0].clone();
        assert_eq!(completed.state, TaskState::Completed);
        assert_eq!(
            completed.final_path.as_ref().unwrap().parent().unwrap(),
            dir.path().canonicalize().unwrap()
        );
        assert_eq!(
            std::fs::read(completed.final_path.as_ref().unwrap()).unwrap(),
            b"test media"
        );
        std::fs::remove_dir(service.store.root.join("state.tmp")).unwrap();
        service.shutdown().unwrap();
        let restored = service.store.load(dir.path().to_path_buf()).unwrap();
        assert_eq!(restored.tasks[0].final_path, completed.final_path);
    }
}
