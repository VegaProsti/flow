use crate::model::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
struct StoredSnapshot {
    #[serde(flatten)]
    snapshot: Snapshot,
    #[serde(default)]
    user_queue_paused: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    abandoned_staging: Vec<AbandonedStaging>,
}

fn decode(bytes: &[u8]) -> AppResult<Snapshot> {
    let persisted: StoredSnapshot = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let mut snapshot = persisted.snapshot;
    if snapshot.version != 1 {
        return Err("Версия данных новее приложения. Обновите Поток.".into());
    }
    if !(1..=3).contains(&snapshot.settings.parallel) {
        return Err("Некорректное состояние.".into());
    }
    let mut seen = HashSet::new();
    for id in snapshot.tasks.iter().map(|task| task.id.as_str()).chain(
        persisted
            .abandoned_staging
            .iter()
            .map(|stage| stage.id.as_str()),
    ) {
        if !seen.insert(task_uuid(id)?) {
            return Err("Повторяющийся идентификатор задачи.".into());
        }
    }
    // Older builds set the global flag on every exit. For an idle legacy queue
    // it cannot distinguish an intentional pause from that shutdown artifact.
    snapshot.user_queue_paused = persisted.user_queue_paused.unwrap_or(false);
    snapshot.abandoned_staging = persisted.abandoned_staging;
    Ok(snapshot)
}

pub struct Store {
    pub root: PathBuf,
}
impl Store {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }
    pub fn load(&self, folder: PathBuf) -> AppResult<Snapshot> {
        let primary = self.root.join("state.json");
        if !primary.exists() && !self.root.join("state.backup.json").exists() {
            return Ok(Snapshot::new(folder));
        }
        let read = |p: &Path| -> AppResult<Snapshot> {
            let bytes = fs::read(p).map_err(|e| e.to_string())?;
            decode(&bytes)
        };
        // Do not overwrite a valid future-version store with an older backup.
        if let Ok(bytes) = fs::read(&primary) {
            if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                if v["version"].as_u64().is_some_and(|v| v != 1) {
                    return Err("Версия данных новее приложения. Обновите Поток.".into());
                }
            }
        }
        let mut s = match read(&primary) {
            Ok(s) => s,
            Err(_) => {
                let mut b=read(&self.root.join("state.backup.json")).map_err(|_|"Не удалось прочитать очередь и резервную копию. Данные сохранены для восстановления.".to_string())?;
                b.notice = Some("Очередь восстановлена из резервной копии.".into());
                b
            }
        };
        let interrupted = s
            .tasks
            .iter()
            .any(|task| task.state.active() || task.state == TaskState::Queued);
        let had_unfinished = s.tasks.iter().any(|task| task.state.unfinished());
        s.queue_paused = s.user_queue_paused || interrupted || (s.queue_paused && had_unfinished);
        for t in &mut s.tasks {
            if t.state.unfinished() {
                t.state = TaskState::Paused;
                t.speed = None;
                t.eta = None;
            }
        }
        Ok(s)
    }
    pub fn save(&self, s: &Snapshot) -> AppResult<()> {
        fs::create_dir_all(&self.root).map_err(io_error)?;
        let path = self.root.join("state.json");
        let tmp = self.root.join("state.tmp");
        let mut f = fs::File::create(&tmp).map_err(io_error)?;
        let persisted = StoredSnapshot {
            snapshot: s.clone(),
            user_queue_paused: Some(s.user_queue_paused),
            abandoned_staging: s.abandoned_staging.clone(),
        };
        let bytes = serde_json::to_vec(&persisted).map_err(|e| e.to_string())?;
        f.write_all(&bytes).map_err(io_error)?;
        f.sync_all().map_err(io_error)?;
        drop(f);
        if path.exists() && fs::read(&path).ok().and_then(|b| decode(&b).ok()).is_some() {
            fs::copy(&path, self.root.join("state.backup.json")).map_err(io_error)?;
        }
        atomic_replace(&tmp, &path).map_err(io_error)
    }
}
fn io_error(e: std::io::Error) -> String {
    format!("Не удалось сохранить данные: {e}")
}
#[cfg(windows)]
pub fn atomic_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let a: Vec<u16> = from.as_os_str().encode_wide().chain(Some(0)).collect();
    let b: Vec<u16> = to.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        if windows_sys::Win32::Storage::FileSystem::MoveFileExW(
            a.as_ptr(),
            b.as_ptr(),
            windows_sys::Win32::Storage::FileSystem::MOVEFILE_REPLACE_EXISTING
                | windows_sys::Win32::Storage::FileSystem::MOVEFILE_WRITE_THROUGH,
        ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}
#[cfg(not(windows))]
pub fn atomic_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::rename(from, to)
}
