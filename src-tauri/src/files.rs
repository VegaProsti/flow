use crate::model::AppResult;
use std::path::{Path, PathBuf};

/// Publish a finished download beside the other files without ever replacing one.
/// Incomplete downloads keep their task directory so pause/resume remains intact.
pub fn publish(folder: &Path, source: &Path) -> AppResult<PathBuf> {
    let source = crate::engine::checked_file(folder, source)?;
    let folder = folder
        .canonicalize()
        .map_err(|_| "Папка загрузок недоступна.")?;
    let parent = source.parent().ok_or("Папка файла недоступна.")?;
    if parent == folder {
        return Ok(source);
    }
    let name = source.file_name().ok_or("Имя файла недоступно.")?;
    let stem = source.file_stem().unwrap_or(name).to_string_lossy();
    let extension = source
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy()))
        .unwrap_or_default();
    for number in 1..=10000 {
        let destination = if number == 1 {
            folder.join(name)
        } else {
            folder.join(format!("{stem} ({number}){extension}"))
        };
        match move_without_overwrite(&source, &destination) {
            Ok(()) => {
                // Only remove the now-empty job directory, never recurse into user files.
                let _ = std::fs::remove_dir(parent);
                return Ok(destination);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err("Не удалось перенести готовый файл в общую папку. Он сохранён в папке задачи; проверьте доступ и повторите.".into()),
        }
    }
    Err("Слишком много файлов с одинаковым названием.".into())
}

#[cfg(windows)]
fn move_without_overwrite(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let from: Vec<_> = from.as_os_str().encode_wide().chain(Some(0)).collect();
    let to: Vec<_> = to.as_os_str().encode_wide().chain(Some(0)).collect();
    // No REPLACE_EXISTING: existence check and move must be one operation.
    if unsafe {
        windows_sys::Win32::Storage::FileSystem::MoveFileExW(from.as_ptr(), to.as_ptr(), 0)
    } == 0
    {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(windows))]
fn move_without_overwrite(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::hard_link(from, to)?;
    std::fs::remove_file(from)
}

/// Shell APIs expect ordinary drive/UNC paths, unlike canonical filesystem paths.
pub fn shell_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{unc}"));
    }
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finished_files_share_folder_and_collisions_never_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let name = "Видео, часть [2⧸3].mp4";
        std::fs::write(dir.path().join(name), b"existing").unwrap();
        let handles: Vec<_> = (0..2)
            .map(|n| {
                let folder = dir.path().to_path_buf();
                let staging = folder.join(format!("Поток-{n}"));
                std::fs::create_dir(&staging).unwrap();
                let source = staging.join(name);
                std::fs::write(&source, [n]).unwrap();
                std::thread::spawn(move || {
                    let result = publish(&folder, &source).unwrap();
                    assert!(!staging.exists());
                    result
                })
            })
            .collect();
        let paths: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert_ne!(paths[0], paths[1]);
        for path in &paths {
            assert_eq!(path.parent().unwrap(), dir.path().canonicalize().unwrap());
        }
        assert_eq!(std::fs::read(dir.path().join(name)).unwrap(), b"existing");
        assert_eq!(std::fs::read(&paths[0]).unwrap(), [0]);
        assert_eq!(std::fs::read(&paths[1]).unwrap(), [1]);
    }
    #[test]
    fn shell_paths_preserve_unicode_and_network_shares() {
        assert_eq!(
            shell_path(Path::new(r"\\?\C:\Видео\Ролик, часть [2⧸3].mp4")),
            PathBuf::from(r"C:\Видео\Ролик, часть [2⧸3].mp4")
        );
        assert_eq!(
            shell_path(Path::new(r"\\?\UNC\server\share\video.mp4")),
            PathBuf::from(r"\\server\share\video.mp4")
        );
    }
}
