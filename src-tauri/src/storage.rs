use crate::model::{task_uuid, AbandonedStaging, AppResult, Snapshot, Task, TaskState};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Component, Path, PathBuf},
};

#[derive(Debug, Default, Clone, Serialize, PartialEq, Eq)]
pub struct StorageInfo {
    pub temporary_bytes: u64,
    pub cover_bytes: u64,
    pub reclaimable_bytes: u64,
    pub removed_bytes: u64,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Tree {
    files: BTreeMap<PathBuf, u64>,
    directories: Vec<PathBuf>,
}
impl Tree {
    fn bytes(&self) -> u64 {
        self.files.values().copied().sum()
    }
}
struct StagePlan {
    path: PathBuf,
    tree: Tree,
    identity: Option<[u64; 3]>,
}

struct Cleanup {
    info: StorageInfo,
    staging: Vec<StagePlan>,
    covers: Vec<(PathBuf, u64)>,
}

fn failure(path: &Path, detail: impl std::fmt::Display) -> String {
    format!(
        "Не удалось проверить хранилище {}: {detail}",
        path.display()
    )
}

fn linked(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

// Inspect every ancestor as canonicalize alone would silently follow junctions.
fn checked_path(path: &Path) -> AppResult<Option<PathBuf>> {
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(failure(path, "ожидался абсолютный путь без переходов"));
    }
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component);
        if matches!(component, Component::Prefix(_)) {
            continue;
        }
        match fs::symlink_metadata(&current) {
            Ok(metadata) if linked(&metadata) => {
                return Err(failure(
                    &current,
                    "ссылки и точки повторного анализа запрещены",
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(failure(&current, error)),
        }
    }
    fs::canonicalize(path)
        .map(Some)
        .map_err(|error| failure(path, error))
}

fn contained(path: &Path, root: &Path) -> AppResult<PathBuf> {
    let resolved = checked_path(path)?.ok_or_else(|| failure(path, "путь исчез"))?;
    if !resolved.starts_with(root) || resolved == root {
        return Err(failure(path, "путь выходит за пределы проверенной папки"));
    }
    Ok(resolved)
}

fn read_tree(root: &Path) -> AppResult<Tree> {
    let mut tree = Tree::default();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        if checked_path(&directory)?.as_deref() != Some(directory.as_path()) {
            return Err(failure(&directory, "папка изменилась"));
        }
        let entries = fs::read_dir(&directory).map_err(|e| failure(&directory, e))?;
        for entry in entries {
            let path = entry.map_err(|e| failure(&directory, e))?.path();
            let metadata = fs::symlink_metadata(&path).map_err(|e| failure(&path, e))?;
            if linked(&metadata) {
                return Err(failure(
                    &path,
                    "ссылки и точки повторного анализа запрещены",
                ));
            }
            contained(&path, root)?;
            if metadata.is_dir() {
                pending.push(path);
            } else if metadata.is_file() {
                tree.files.insert(path, metadata.len());
            } else {
                return Err(failure(&path, "неизвестный тип файла"));
            }
        }
        tree.directories.push(directory);
    }
    tree.directories.sort();
    Ok(tree)
}

fn cover_name(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|byte| byte.is_ascii_hexdigit())
}

// Resolve the existing parent even when a recorded completed file has been moved.
fn recorded_path(path: &Path) -> AppResult<PathBuf> {
    if let Some(resolved) = checked_path(path)? {
        return Ok(resolved);
    }
    let parent = path
        .parent()
        .ok_or_else(|| failure(path, "нет родительской папки"))?;
    let name = path
        .file_name()
        .ok_or_else(|| failure(path, "нет имени файла"))?;
    Ok(recorded_path(parent)?.join(name))
}

fn stage_path(folder: &Path, id: &str) -> AppResult<Option<PathBuf>> {
    task_uuid(id)?;
    let Some(folder) = checked_path(folder)? else {
        return Ok(None);
    };
    let expected = folder.join(format!("Поток-{}", &id[..8]));
    let Some(staging) = checked_path(&expected)? else {
        return Ok(None);
    };
    if staging != expected || staging.parent() != Some(folder.as_path()) {
        return Err(failure(&staging, "неожиданный путь временной папки"));
    }
    Ok(Some(staging))
}

// These IDs bind an abandoned stage to the same on-disk directory, not just
// a name that somebody might later reuse. Native IDs and creation timestamps
// distinguish ordinary replacements on both Windows and Unix filesystems.
#[cfg(windows)]
fn directory_identity(path: &Path) -> AppResult<[u64; 3]> {
    use std::{os::windows::fs::OpenOptionsExt, os::windows::io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    let f = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|e| failure(path, e))?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is live and info is an initialized writable output.
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0 {
        return Err(failure(path, std::io::Error::last_os_error()));
    }
    if info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0
        || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
    {
        return Err(failure(path, "ожидалась обычная временная папка"));
    }
    Ok([
        u64::from(info.dwVolumeSerialNumber),
        (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
        (u64::from(info.ftCreationTime.dwHighDateTime) << 32)
            | u64::from(info.ftCreationTime.dwLowDateTime),
    ])
}

#[cfg(unix)]
fn directory_identity(path: &Path) -> AppResult<[u64; 3]> {
    use std::os::unix::fs::MetadataExt;
    let metadata = fs::symlink_metadata(path).map_err(|e| failure(path, e))?;
    if !metadata.is_dir() {
        return Err(failure(path, "ожидалась обычная временная папка"));
    }
    let created = metadata
        .created()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|elapsed| elapsed.as_nanos().min(u128::from(u64::MAX)) as u64)
        .unwrap_or_default();
    Ok([metadata.dev(), metadata.ino(), created])
}

pub(crate) fn remember_abandoned(task: &Task) -> AppResult<Option<AbandonedStaging>> {
    let Some(path) = stage_path(&task.folder, &task.id)? else {
        return Ok(None);
    };
    Ok(Some(AbandonedStaging {
        id: task.id.clone(),
        folder: task.folder.clone(),
        identity: directory_identity(&path)?,
    }))
}

pub(crate) fn prune_abandoned(state: &mut Snapshot) {
    state
        .abandoned_staging
        .retain(|record| match stage_path(&record.folder, &record.id) {
            Ok(None) => false,
            Ok(Some(path)) => directory_identity(&path).map_or(true, |id| id == record.identity),
            Err(_) => true,
        });
}

fn plan(state: &Snapshot, cache: &Path) -> AppResult<Cleanup> {
    let mut cleanup = Cleanup {
        info: StorageInfo::default(),
        staging: Vec::new(),
        covers: Vec::new(),
    };
    let mut candidates = BTreeMap::<PathBuf, bool>::new();
    let mut bounds = BTreeMap::<PathBuf, [u64; 3]>::new();
    let mut protected = Vec::new();
    if let Ok(Some(folder)) = checked_path(&state.settings.folder) {
        protected.push(folder);
    }
    let cache = checked_path(cache)?;
    if let Some(cache) = &cache {
        protected.push(cache.clone());
    }
    for task in &state.tasks {
        if let Some(path) = &task.final_path {
            protected.push(recorded_path(path)?);
        }
        task_uuid(&task.id)?;
        if task.state != TaskState::Cancelled {
            if let Some(folder) = checked_path(&task.folder)? {
                protected.push(folder);
            }
        }
        let Some(staging) = stage_path(&task.folder, &task.id)? else {
            continue;
        };
        let cancelled = task.state == TaskState::Cancelled;
        candidates
            .entry(staging)
            .and_modify(|eligible| *eligible &= cancelled)
            .or_insert(cancelled);
    }
    for record in &state.abandoned_staging {
        let Some(path) = stage_path(&record.folder, &record.id)? else {
            continue;
        };
        if directory_identity(&path)? == record.identity {
            bounds.insert(path.clone(), record.identity);
            candidates.entry(path).or_insert(true);
        }
    }
    for (directory, cancelled) in candidates {
        let tree = read_tree(&directory)?;
        let bytes = tree.bytes();
        cleanup.info.temporary_bytes += bytes;
        if cancelled && !protected.iter().any(|path| path.starts_with(&directory)) {
            cleanup.info.reclaimable_bytes += bytes;
            let identity = bounds.remove(&directory);
            cleanup.staging.push(StagePlan {
                path: directory,
                tree,
                identity,
            });
        }
    }
    if let Some(cache) = cache {
        let tree = read_tree(&cache)?;
        cleanup.info.cover_bytes = tree.bytes();
        let referenced: HashSet<_> = state
            .tasks
            .iter()
            .filter_map(|t| t.cover_id.as_deref())
            .collect();
        for (path, bytes) in tree.files {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if path.parent() == Some(cache.as_path())
                && cover_name(name)
                && !referenced.contains(name)
                && !protected.contains(&path)
            {
                cleanup.info.reclaimable_bytes += bytes;
                cleanup.covers.push((path, bytes));
            }
        }
    }
    Ok(cleanup)
}

pub fn inspect(state: &Snapshot, cache: &Path) -> AppResult<StorageInfo> {
    Ok(plan(state, cache)?.info)
}

// Caller holds the engine maintenance write lock and the snapshot lock throughout.
pub fn clean(state: &Snapshot, cache: &Path) -> AppResult<StorageInfo> {
    let cleanup = plan(state, cache)?;
    let mut removed = 0;
    for StagePlan {
        path: directory,
        tree,
        identity,
    } in cleanup.staging
    {
        if let Some(expected) = identity {
            if directory_identity(&directory)? != expected {
                return Err(failure(&directory, "временная папка изменилась"));
            }
        }
        if read_tree(&directory)? != tree {
            return Err(failure(
                &directory,
                "содержимое изменилось; повторите очистку",
            ));
        }
        for (path, bytes) in tree.files {
            contained(&path, &directory)?;
            fs::remove_file(&path).map_err(|e| failure(&path, e))?;
            removed += bytes;
        }
        // remove_dir refuses newly appeared files; never recursively delete an unchecked tree.
        for path in tree.directories.into_iter().rev() {
            if checked_path(&path)?.as_deref() != Some(path.as_path()) {
                return Err(failure(&path, "папка изменилась"));
            }
            fs::remove_dir(&path).map_err(|e| failure(&path, e))?;
        }
    }
    for (path, bytes) in cleanup.covers {
        let root = path
            .parent()
            .ok_or_else(|| failure(&path, "нет родительской папки"))?;
        contained(&path, root)?;
        let metadata = fs::symlink_metadata(&path).map_err(|e| failure(&path, e))?;
        if !metadata.is_file() || metadata.len() != bytes {
            return Err(failure(&path, "файл изменился; повторите очистку"));
        }
        fs::remove_file(&path).map_err(|e| failure(&path, e))?;
        removed += bytes;
    }
    let mut info = inspect(state, cache)?;
    info.removed_bytes = removed;
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Options;

    fn task(state: &mut Snapshot, id: &str, status: TaskState) -> PathBuf {
        let url = format!("https://example.org/{}", state.tasks.len());
        state.add_batch(&url, Options::default()).unwrap();
        let task = state.tasks.last_mut().unwrap();
        task.id = id.into();
        task.state = status;
        let staging = task.folder.join(format!("Поток-{}", &id[..8]));
        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join("video.part"), b"partial").unwrap();
        staging
    }

    #[test]
    fn abandoned_directory_replaced_by_user_is_not_cleaned() {
        let root = tempfile::tempdir().unwrap();
        let mut state = Snapshot::new(root.path().to_path_buf());
        let id = "10000000-0000-4000-8000-000000000001";
        let stage = task(&mut state, id, TaskState::Cancelled);
        state.action(id, "remove").unwrap();
        let old_stage = root.path().join("previous-stage");
        fs::rename(&stage, &old_stage).unwrap();
        fs::create_dir(&stage).unwrap();
        let kept = stage.join("keep.txt");
        fs::write(&kept, b"keep").unwrap();
        let cache = root.path().join("covers");
        assert_eq!(clean(&state, &cache).unwrap().removed_bytes, 0);
        prune_abandoned(&mut state);
        assert!(state.abandoned_staging.is_empty());
        assert!(kept.is_file());
        assert!(old_stage.join("video.part").is_file());
    }

    #[test]
    fn only_cancelled_staging_and_unreferenced_covers_are_removed() {
        let root = tempfile::tempdir().unwrap();
        let mut state = Snapshot::new(root.path().to_path_buf());
        let cancelled = task(
            &mut state,
            "10000000-0000-4000-8000-000000000001",
            TaskState::Cancelled,
        );
        let mut preserved = Vec::new();
        for (i, status) in [
            TaskState::Queued,
            TaskState::Preparing,
            TaskState::Downloading,
            TaskState::Processing,
            TaskState::Paused,
            TaskState::Failed,
            TaskState::Completed,
        ]
        .into_iter()
        .enumerate()
        {
            preserved.push(task(
                &mut state,
                &format!("2000000{i}-0000-4000-8000-000000000001"),
                status,
            ));
        }
        let user_dir = root.path().join("Поток-abcdefab");
        fs::create_dir(&user_dir).unwrap();
        fs::write(user_dir.join("user.txt"), b"user").unwrap();
        fs::write(root.path().join("finished.mp4"), b"finished").unwrap();
        let cache = root.path().join("covers");
        fs::create_dir(&cache).unwrap();
        let used = "a".repeat(64);
        let unused = "b".repeat(64);
        state.tasks[0].cover_id = Some(used.clone());
        fs::write(cache.join(&used), b"cover").unwrap();
        fs::write(cache.join(&unused), b"old").unwrap();
        fs::write(cache.join("unknown.tmp"), b"unknown").unwrap();
        let before = inspect(&state, &cache).unwrap();
        assert_eq!(before.temporary_bytes, 8 * 7);
        assert_eq!(before.cover_bytes, 15);
        assert_eq!(before.reclaimable_bytes, 10);
        let after = clean(&state, &cache).unwrap();
        assert_eq!(after.removed_bytes, 10);
        assert_eq!(after.reclaimable_bytes, 0);
        assert!(!cancelled.exists());
        assert!(preserved.iter().all(|p| p.join("video.part").is_file()));
        assert!(user_dir.join("user.txt").is_file());
        assert!(root.path().join("finished.mp4").is_file());
        assert!(cache.join(used).is_file());
        assert!(cache.join("unknown.tmp").is_file());
        assert!(!cache.join(unused).exists());
    }

    #[test]
    fn prefix_collision_and_completed_paths_protect_cancelled_directories() {
        let root = tempfile::tempdir().unwrap();
        let mut state = Snapshot::new(root.path().to_path_buf());
        let collision = task(
            &mut state,
            "10000000-0000-4000-8000-000000000001",
            TaskState::Cancelled,
        );
        task(
            &mut state,
            "10000000-0000-4000-8000-000000000002",
            TaskState::Paused,
        );
        let completed = task(
            &mut state,
            "20000000-0000-4000-8000-000000000001",
            TaskState::Cancelled,
        );
        state.tasks[0].final_path = Some(completed.join("video.part"));
        let info = clean(&state, &root.path().join("absent-cache")).unwrap();
        assert_eq!(info.temporary_bytes, 14);
        assert_eq!(info.removed_bytes, 0);
        assert!(collision.join("video.part").is_file());
        assert!(completed.join("video.part").is_file());
    }

    #[test]
    fn malformed_ids_and_parent_escape_fail_without_deleting() {
        let root = tempfile::tempdir().unwrap();
        let mut state = Snapshot::new(root.path().to_path_buf());
        let staging = task(
            &mut state,
            "10000000-0000-4000-8000-000000000001",
            TaskState::Cancelled,
        );
        state.tasks[0].id = "../escape".into();
        assert!(clean(&state, &root.path().join("covers")).is_err());
        assert!(staging.join("video.part").is_file());
        state.tasks[0].id = "10000000-0000-4000-8000-000000000001".into();
        state.tasks[0].folder = root.path().join("..");
        assert!(clean(&state, &root.path().join("covers")).is_err());
        assert!(staging.join("video.part").is_file());
    }

    #[test]
    fn containment_rejects_siblings() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("staging")).unwrap();
        fs::write(root.path().join("private.txt"), b"private").unwrap();
        let staging = fs::canonicalize(root.path().join("staging")).unwrap();
        assert!(contained(&root.path().join("private.txt"), &staging).is_err());
    }

    #[cfg(unix)]
    fn link_directory(target: &Path, link: &Path) {
        std::os::unix::fs::symlink(target, link).unwrap();
    }
    #[cfg(windows)]
    fn link_directory(target: &Path, link: &Path) {
        let result = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn nested_reparse_point_stops_the_entire_cleanup_before_deletion() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("private.txt"), b"private").unwrap();
        let mut state = Snapshot::new(root.path().to_path_buf());
        let first = task(
            &mut state,
            "10000000-0000-4000-8000-000000000001",
            TaskState::Cancelled,
        );
        let second = task(
            &mut state,
            "20000000-0000-4000-8000-000000000001",
            TaskState::Cancelled,
        );
        let junction = second.join("linked");
        link_directory(outside.path(), &junction);
        assert!(clean(&state, &root.path().join("covers")).is_err());
        assert!(first.join("video.part").is_file());
        assert!(outside.path().join("private.txt").is_file());
        #[cfg(windows)]
        fs::remove_dir(junction).unwrap();
        #[cfg(unix)]
        fs::remove_file(junction).unwrap();
    }
}
