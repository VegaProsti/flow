//! Windows compatibility implementation: pinned stock tools run with a
//! Windows AppContainer, a private work directory and no ambient user files.
use crate::{
    broker_extractor_launch::{launch, launch_internet_client},
    broker_sandbox_provision::{RuntimeEntry, Sandbox},
    model::AppResult,
};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Write},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr::null_mut,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Mutex,
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION},
    System::Pipes::CreatePipe,
};

const YTDLP: (&str, usize, &str) = (
    "yt-dlp.exe",
    23_629_752,
    "75159ec1013cffc33a5e18fb7d78ae0d008eff51b4a95db57f963859e4d7ffda",
);
const FFMPEG: (&str, usize, &str) = (
    "ffmpeg.exe",
    102_856_192,
    "72a489eccd008c2ec2c0a5856c5c75bc3d8bbfa90166c4566865c246445e6aa3",
);
const FFPROBE: (&str, usize, &str) = (
    "ffprobe.exe",
    102_652_416,
    "19202b23c0043f15ad1b7bce2344f406fd52bd6efd8f995ce02e7392a1cec52f",
);
const DENO: (&str, usize, &str) = (
    "deno.exe",
    98_081_568,
    "924397800533d3eb0ed0c889b20ad70e18b970d93acd8135bc043f425e528266",
);

const YT_PREVIEW: &[(&str, usize, &str)] = &[YTDLP, DENO];
const YT_DOWNLOAD: &[(&str, usize, &str)] = &[YTDLP, DENO, FFMPEG];
const MEDIA_ONLY: &[(&str, usize, &str)] = &[FFPROBE];
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const REPARSE_ATTRIBUTE: u32 = 0x400;
static CREATE_CHILD: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy)]
pub(crate) enum Mode {
    Preview,
    Download,
    MediaInfo,
}
impl Mode {
    fn inputs(self) -> &'static [(&'static str, usize, &'static str)] {
        match self {
            Self::Preview => YT_PREVIEW,
            Self::Download => YT_DOWNLOAD,
            Self::MediaInfo => MEDIA_ONLY,
        }
    }

    fn program(self) -> &'static str {
        match self {
            Self::MediaInfo => FFPROBE.0,
            _ => YTDLP.0,
        }
    }
}

fn fail(message: &'static str) -> io::Error {
    io::Error::other(message)
}

fn cancel_check(stop: &AtomicBool) -> io::Result<()> {
    if stop.load(Ordering::Acquire) {
        return Err(io::ErrorKind::Interrupted.into());
    }
    Ok(())
}

fn open_owned_file(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(OPEN_REPARSE_POINT)
        .open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: File owns the live handle and info is an initialized output.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if info.dwFileAttributes & (REPARSE_ATTRIBUTE | 0x10) != 0 || info.nNumberOfLinks != 1 {
        return Err(fail("engine or output was not a regular single-link file"));
    }
    Ok(file)
}

fn read_verified(
    folder: &Path,
    (name, length, expected): (&str, usize, &str),
    stop: &AtomicBool,
) -> io::Result<(Vec<u8>, [u8; 32])> {
    cancel_check(stop)?;
    let file = open_owned_file(&folder.join(name))?;
    if file.metadata()?.len() != length as u64 {
        return Err(fail("unexpected engine size"));
    }
    let mut reader = file.take(length as u64 + 1);
    let mut bytes = Vec::with_capacity(length);
    copy_with_cancel(&mut reader, &mut bytes, stop)?;
    let actual = Sha256::digest(&bytes);
    if bytes.len() != length || format!("{actual:x}") != expected {
        return Err(fail("engine did not match its verified SHA-256"));
    }
    Ok((bytes, actual.into()))
}

/// Import only the four explicitly pinned executables after a native folder
/// selection. Work locally, never run input files here, publish all or nothing.
#[cfg(all(windows, feature = "windows-external-engines"))]
pub(crate) fn import_engines(source: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let parent = destination
        .parent()
        .ok_or_else(|| fail("missing engine store parent"))?;
    let parent_meta = fs::symlink_metadata(parent)?;
    if !parent_meta.is_dir() || parent_meta.file_attributes() & REPARSE_ATTRIBUTE != 0 {
        return Err(fail("unsafe engine store parent"));
    }
    if fs::symlink_metadata(destination).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "engine store exists",
        ));
    }
    let chosen = source.canonicalize()?;
    if !chosen.is_dir() || chosen.to_string_lossy().starts_with(r"\\?\UNC\") {
        return Err(fail("select a folder on a local disk"));
    }
    let staging = tempfile::Builder::new()
        .prefix("engine-import-")
        .tempdir_in(parent)?;
    let stop = AtomicBool::new(false);
    for pin in [YTDLP, FFMPEG, FFPROBE, DENO] {
        let (bytes, _) = read_verified(&chosen, pin, &stop)?;
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(staging.path().join(pin.0))?;
        out.write_all(&bytes)?;
        out.sync_all()?;
    }
    let from = staging
        .path()
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let to = destination
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _ = staging.keep();
    Ok(())
}

fn pipe() -> io::Result<(OwnedHandle, OwnedHandle)> {
    let (mut read, mut write) = (null_mut(), null_mut());
    // SAFETY: initialized output pointers, default noninheritable endpoints.
    if unsafe { CreatePipe(&mut read, &mut write, null_mut(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful CreatePipe transferred two independent handles.
    Ok(unsafe {
        (
            OwnedHandle::from_raw_handle(read),
            OwnedHandle::from_raw_handle(write),
        )
    })
}

pub(crate) struct Session {
    sandbox: Option<Sandbox>,
    anchor: Option<tempfile::TempDir>,
    mode: Mode,
}

impl Session {
    pub(crate) fn new(engine_root: &Path, mode: Mode, stop: &AtomicBool) -> AppResult<Self> {
        Self::new_inner(engine_root, mode, stop).map_err(|error| {
            if error.kind() == io::ErrorKind::Interrupted {
                "Остановлено.".to_owned()
            } else {
                "Не удалось безопасно подготовить проверенные компоненты Flow.".to_owned()
            }
        })
    }

    fn new_inner(engine_root: &Path, mode: Mode, stop: &AtomicBool) -> io::Result<Self> {
        let mut materials = Vec::new();
        for &pin in mode.inputs() {
            let (bytes, hash) = read_verified(engine_root, pin, stop)?;
            materials.push((pin.0, bytes, hash));
        }
        let anchor = tempfile::Builder::new()
            .prefix("flow-compatible-")
            .tempdir()?;
        let root = anchor.path().canonicalize()?;
        if root.parent() != Some(std::env::temp_dir().canonicalize()?.as_path()) {
            return Err(fail("unexpected Windows temporary parent"));
        }
        let sandbox = Sandbox::create(&root)?;
        let mut session = Self {
            sandbox: Some(sandbox),
            anchor: Some(anchor),
            mode,
        };
        let entries = materials
            .iter()
            .map(|(path, bytes, digest)| RuntimeEntry {
                path,
                bytes,
                length: bytes.len(),
                sha256: *digest,
            })
            .collect::<Vec<_>>();
        let sandbox = session.sandbox.as_mut().expect("owned private sandbox");
        sandbox.stage_compatible_stock(&entries)?;
        sandbox.prepare_appcontainer_temp()?;
        cancel_check(stop)?;
        Ok(session)
    }

    pub(crate) fn work(&self) -> PathBuf {
        self.sandbox
            .as_ref()
            .unwrap()
            .launch_inputs()
            .unwrap()
            .work
            .to_path_buf()
    }

    pub(crate) fn yt_args(&self, mut args: Vec<String>) -> Vec<String> {
        let runtime = self
            .sandbox
            .as_ref()
            .unwrap()
            .launch_inputs()
            .unwrap()
            .runtime;
        let mut prefix = vec![
            "--no-cache-dir".into(),
            "--no-plugin-dirs".into(),
            "--js-runtimes".into(),
            format!("deno:{}", runtime.join(DENO.0).display()),
        ];
        if matches!(self.mode, Mode::Download) {
            prefix.extend([
                "--ffmpeg-location".into(),
                runtime.to_string_lossy().into_owned(),
                "--postprocessor-args".into(),
                "ffmpeg_i:-protocol_whitelist file,pipe".into(),
            ]);
        }
        prefix.append(&mut args);
        prefix
    }

    pub(crate) fn write_input(&self, name: &'static str, bytes: &[u8]) -> AppResult<PathBuf> {
        let file = self.work().join(name);
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&file)
            .map_err(|_| "Не удалось создать временный файл задачи.")?;
        out.write_all(bytes)
            .map_err(|_| "Не удалось подготовить временный файл задачи.")?;
        Ok(file)
    }

    pub(crate) fn private_cookie_jar(
        &self,
        filtered_jar: &Option<tempfile::NamedTempFile>,
    ) -> AppResult<Option<PathBuf>> {
        let Some(jar) = filtered_jar else {
            return Ok(None);
        };
        let data = fs::read(jar.path()).map_err(|_| "Не удалось подготовить cookies YouTube.")?;
        self.write_input("cookies.txt", &data).map(Some)
    }

    pub(crate) fn add_cookie_arg(args: &mut Vec<String>, jar: &Option<PathBuf>) {
        if let Some(jar) = jar {
            args.extend(["--cookies".into(), jar.to_string_lossy().into_owned()]);
        }
    }

    pub(crate) fn put_media_input(&self, path: &Path, stop: &AtomicBool) -> AppResult<PathBuf> {
        let mut source = open_owned_file(path).map_err(|_| "Файл задачи недоступен.")?;
        let file = self.work().join("media-input");
        let mut target = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&file)
            .map_err(|_| "Не удалось подготовить временный файл анализа.")?;
        copy_with_cancel(&mut source, &mut target, stop)
            .map_err(|_| "Не удалось скопировать файл задачи.")?;
        Ok(file)
    }

    pub(crate) fn copy_result(
        &self,
        source: &Path,
        folder: &Path,
        id: &str,
        stop: &AtomicBool,
    ) -> AppResult<PathBuf> {
        let work = self.work();
        let name = source
            .file_name()
            .ok_or("Недопустимое имя скачанного файла.")?;
        if name.to_string_lossy().contains(':') || source.parent() != Some(work.as_path()) {
            return Err("Движок вернул путь вне рабочей папки задачи.".into());
        }
        let mut input = open_owned_file(source).map_err(|_| "Скачанный файл недоступен.")?;
        let root = folder
            .canonicalize()
            .map_err(|_| "Папка загрузок недоступна.")?;
        let id = crate::model::task_uuid(id)?.to_string();
        let stage = root.join(format!("Поток-{}", &id[..8]));
        match fs::create_dir(&stage) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err("Не удалось создать папку задачи.".into()),
        }
        let attributes = fs::symlink_metadata(&stage).map_err(|_| "Папка задачи недоступна.")?;
        if !attributes.is_dir()
            || attributes.file_attributes() & REPARSE_ATTRIBUTE != 0
            || stage.canonicalize().ok().as_ref() != Some(&stage)
        {
            return Err("Папка задачи перенаправлена. Выбери другую папку загрузок.".into());
        }
        let mut output = tempfile::NamedTempFile::new_in(&stage)
            .map_err(|_| "Не удалось открыть файл назначения.")?;
        copy_with_cancel(&mut input, &mut output, stop)
            .map_err(|_| "Не удалось сохранить готовый файл.")?;
        output
            .as_file()
            .sync_all()
            .map_err(|_| "Не удалось сохранить готовый файл.")?;
        cancel_check(stop).map_err(|_| "Остановлено.")?;
        let path = stage.join(name);
        output
            .persist_noclobber(&path)
            .map_err(|_| "Файл задачи уже существует или недоступен.")?;
        Ok(path)
    }

    pub(crate) fn run(
        &self,
        args: &[String],
        stop: &AtomicBool,
        timeout: Duration,
        mut on_line: impl FnMut(&str),
    ) -> AppResult<()> {
        self.run_inner(args, stop, timeout, &mut on_line)
            .map_err(|e| match e.kind() {
                io::ErrorKind::Interrupted => "Остановлено.".into(),
                io::ErrorKind::TimedOut => "Источник не ответил вовремя. Попробуй ещё раз.".into(),
                _ => "Защищённый загрузчик не смог выполнить задачу.".into(),
            })
    }

    fn run_inner(
        &self,
        args: &[String],
        stop: &AtomicBool,
        timeout: Duration,
        on_line: &mut dyn FnMut(&str),
    ) -> io::Result<()> {
        cancel_check(stop)?;
        let parts = self.sandbox.as_ref().unwrap().launch_inputs()?;
        let (child_read, input) = pipe()?;
        let (output, child_write) = pipe()?;
        let argv = args.iter().map(OsStr::new).collect::<Vec<_>>();
        let binary = parts.runtime.join(self.mode.program());
        let child = {
            let _create = CREATE_CHILD
                .lock()
                .map_err(|_| fail("Windows launch lock failed"))?;
            // SAFETY: verified immutable executable and owned isolated scratch.
            // Network is allowed only for yt-dlp, not for the media inspector.
            unsafe {
                match self.mode {
                    Mode::MediaInfo => launch(
                        parts.sid,
                        &binary,
                        parts.runtime,
                        parts.work,
                        &argv,
                        child_read,
                        child_write,
                    )?,
                    _ => launch_internet_client(
                        parts.sid,
                        &binary,
                        parts.runtime,
                        parts.work,
                        &argv,
                        child_read,
                        child_write,
                    )?,
                }
            }
        };
        drop(input);
        let (send, receive) = mpsc::sync_channel(64);
        let reader = std::thread::spawn(move || {
            let mut file = BufReader::new(File::from(output));
            loop {
                let mut line = Vec::new();
                match file
                    .by_ref()
                    .take(8 * 1024 * 1024)
                    .read_until(b'\n', &mut line)
                {
                    Ok(n) if n != 0 && n < 8 * 1024 * 1024 => {
                        if send.send(line).is_err() {
                            break;
                        }
                    }
                    _ => break,
                }
            }
        });
        let start = Instant::now();
        let result = loop {
            if let Ok(line) = receive.recv_timeout(Duration::from_millis(40)) {
                on_line(String::from_utf8_lossy(&line).trim_end());
            }
            if let Err(e) = cancel_check(stop) {
                break Err(e);
            }
            if start.elapsed() >= timeout {
                break Err(io::ErrorKind::TimedOut.into());
            }
            match child.wait(10) {
                Ok(Some(code)) => {
                    let drained = child.await_job_empty(2_000);
                    break if code == 0 && drained.unwrap_or(false) {
                        Ok(())
                    } else {
                        Err(fail(
                            "Windows tool or its private process tree did not finish",
                        ))
                    };
                }
                Ok(None) => {}
                Err(error) => break Err(error),
            }
        };
        // Kill the entire Job, then drain the bounded reader. Files are not
        // accepted from a process tree that did not itself drain successfully.
        drop(child);
        while let Ok(line) = receive.recv_timeout(Duration::from_millis(100)) {
            on_line(String::from_utf8_lossy(&line).trim_end());
        }
        drop(receive);
        let _ = reader.join();
        result
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self
            .sandbox
            .take()
            .is_some_and(|owned| owned.finish().is_err())
        {
            // Do not trigger generic recursive cleanup if an owned tree could
            // not be validated. The unreleased scope needs explicit recovery.
            if let Some(anchor) = self.anchor.take() {
                let _ = anchor.keep();
            }
        }
    }
}

fn copy_with_cancel(
    input: &mut impl Read,
    output: &mut impl Write,
    stop: &AtomicBool,
) -> io::Result<()> {
    let mut block = [0; 65536];
    loop {
        cancel_check(stop)?;
        let count = input.read(&mut block)?;
        if count == 0 {
            return Ok(());
        }
        output.write_all(&block[..count])?;
    }
}

#[cfg(all(test, feature = "windows-external-engines"))]
mod tests {
    use super::*;
    #[test]
    fn external_engine_import_refuses_unknown_bytes_and_keeps_source() {
        let scratch = tempfile::tempdir().unwrap();
        let source = scratch.path().join("chosen");
        let parent = scratch.path().join("store");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&parent).unwrap();
        let invalid = b"not an executable";
        fs::write(source.join(YTDLP.0), invalid).unwrap();
        let installed = parent.join("Verified Engines");
        assert!(import_engines(&source, &installed).is_err());
        assert!(!installed.exists());
        assert_eq!(fs::read(source.join(YTDLP.0)).unwrap(), invalid);
        assert_eq!(fs::read_dir(&parent).unwrap().count(), 0);
    }

    #[test]
    #[ignore = "requires externally obtained files matching all four released pins"]
    fn external_engine_import_is_atomic_and_refuses_to_replace() {
        let source: PathBuf = std::env::var_os("FLOW_COMPAT_ENGINE_ROOT").unwrap().into();
        let store = tempfile::tempdir().unwrap();
        let target = store.path().join("Verified Engines");
        import_engines(&source, &target).unwrap();
        let stop = AtomicBool::new(false);
        for pin in [YTDLP, FFMPEG, FFPROBE, DENO] {
            read_verified(&target, pin, &stop).unwrap();
        }
        assert_eq!(fs::read_dir(&target).unwrap().count(), 4);
        assert_eq!(
            import_engines(&source, &target).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
    }
}
