#[cfg(all(windows, feature = "windows-compatible-protection"))]
use crate::compatible_engine::{Mode, Session};
use crate::model::*;
#[cfg(not(all(windows, feature = "windows-compatible-protection")))]
use crate::process;
#[cfg(not(all(windows, feature = "windows-compatible-protection")))]
use std::io::Write;
use std::{
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
    time::Duration,
};
#[derive(Debug, Clone)]
pub enum EngineEvent {
    Progress {
        percent: Option<f64>,
        speed: Option<f64>,
        eta: Option<f64>,
    },
    Processing,
    File(PathBuf),
    Title(String),
}
pub fn parse_event(line: &str) -> Option<EngineEvent> {
    if let Some(raw) = line.strip_prefix("POTOK_FILE ") {
        return serde_json::from_str::<String>(raw)
            .ok()
            .map(|s| EngineEvent::File(s.into()));
    }
    if let Some(raw) = line.strip_prefix("POTOK_TITLE ") {
        return serde_json::from_str::<String>(raw)
            .ok()
            .map(EngineEvent::Title);
    }
    if line.starts_with("POTOK_PROCESS") {
        return Some(EngineEvent::Processing);
    }
    let raw = line.strip_prefix("POTOK_PROGRESS ")?;
    let v: serde_json::Value = serde_json::from_str(raw).ok()?;
    let total = v["total_bytes"]
        .as_f64()
        .or_else(|| v["total_bytes_estimate"].as_f64());
    let percent = total.filter(|n| *n > 0.).and_then(|n| {
        v["downloaded_bytes"]
            .as_f64()
            .map(|d| (d / n * 100.).clamp(0., 100.))
    });
    Some(EngineEvent::Progress {
        percent,
        speed: v["speed"].as_f64(),
        eta: v["eta"].as_f64(),
    })
}
pub fn redact(text: &str) -> String {
    text.split_whitespace()
        .map(|w| {
            if w.contains("://") {
                "[ссылка]"
            } else {
                w
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(600)
        .collect()
}
pub fn user_error(diagnostic: &str) -> String {
    let d = diagnostic.to_lowercase();
    if d.contains("sign in") || d.contains("confirm you") || d.contains("login required") {
        "Источник требует подтверждения сессии или входа. Для YouTube можно выбрать cookies.txt в настройках и повторить загрузку.".into()
    } else if d.contains("429") || d.contains("too many requests") || d.contains("try again later")
    {
        "Источник временно ограничил запросы. Подождите несколько минут и повторите загрузку."
            .into()
    } else if d.contains("403") || d.contains("cloudflare") || d.contains("bot") {
        "Источник отклонил доступ к видео (HTTP 403 / проверка браузера). Для YouTube попробуйте cookies.txt в настройках; также проверьте доступ через вашу сеть.".into()
    } else if d.contains("javascript")
        || d.contains("js runtime")
        || d.contains("challenge solving")
    {
        "Не удалось обработать JavaScript-проверку источника. Проверьте комплект движков рядом с приложением.".into()
    } else if d.contains("404") || d.contains("not available") || d.contains("private video") {
        "Видео недоступно или удалено. Проверьте ссылку.".into()
    } else if d.contains("requested format") {
        "Выбранный формат недоступен. Попробуйте исходный контейнер или другое качество.".into()
    } else if d.contains("no space") || d.contains("disk full") {
        "Недостаточно места на диске. Освободите место и повторите.".into()
    } else {
        "Не удалось скачать. Проверьте доступность ссылки и повторите.".into()
    }
}
pub fn base_args() -> Vec<String> {
    base_args_with("20", "3")
}
pub(crate) fn base_args_with(socket_timeout: &str, retries: &str) -> Vec<String> {
    vec![
        "--ignore-config",
        "--no-playlist",
        "--no-warnings",
        "--no-colors",
        "--extractor-args",
        "generic:impersonate",
        "--socket-timeout",
        socket_timeout,
        "--retries",
        retries,
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}
pub fn download_args(t: &Task) -> AppResult<Vec<String>> {
    let mut a = base_args();
    let id = crate::model::task_uuid(&t.id)?.to_string();
    let height = if t.options.quality == 0 {
        String::new()
    } else {
        format!("[height<=?{}]", t.options.quality)
    };
    let selector = match t.options.format.as_str() {
        "audio" | "mp3" | "m4a" => "bestaudio/best".to_string(),
        "mp4" => format!("bv*[ext=mp4]{height}+ba[ext=m4a]/b[ext=mp4]{height}"),
        _ => format!("bv*{height}+ba/b{height}"),
    };
    let template = if t.naming == "date" {
        "%(upload_date)s - %(title).160B [%(id)s].%(ext)s"
    } else {
        "%(title).180B [%(id)s].%(ext)s"
    };
    // Isolate partial streams; finished files are published into t.folder.
    let folder = t.folder.join(format!("Поток-{}", &id[..8]));
    a.extend([
        "--newline".into(),
        "--no-simulate".into(),
        "--progress".into(),
        "--progress-delta".into(),
        "0.4".into(),
        "--continue".into(),
        "--windows-filenames".into(),
        "--no-overwrites".into(),
        "-f".into(),
        selector,
        "-o".into(),
        folder.join(template).to_string_lossy().into(),
        "--print".into(),
        "before_dl:POTOK_TITLE %(title)j".into(),
        "--print".into(),
        "after_move:POTOK_FILE %(filepath)j".into(),
        "--progress-template".into(),
        "download:POTOK_PROGRESS %(progress)j".into(),
        "--progress-template".into(),
        "postprocess:POTOK_PROCESS".into(),
    ]);
    if t.options.format == "mp4" {
        a.extend([
            "--merge-output-format".into(),
            "mp4".into(),
            "--remux-video".into(),
            "mp4".into(),
        ]);
    }
    if ["audio", "mp3", "m4a"].contains(&t.options.format.as_str()) {
        a.extend([
            "-x".into(),
            "--audio-format".into(),
            if t.options.format == "audio" {
                "best".into()
            } else {
                t.options.format.clone()
            },
        ]);
    }
    if t.rate_kib > 0 {
        a.extend(["--limit-rate".into(), format!("{}K", t.rate_kib)]);
    }
    a.extend(["--".into(), t.url.clone()]);
    Ok(a)
}
#[derive(Clone)]
pub struct Engine {
    pub root: PathBuf,
    pub youtube_cookie_file: Option<PathBuf>,
}
impl Engine {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            youtube_cookie_file: None,
        }
    }
    pub fn ready(&self) -> bool {
        ["yt-dlp.exe", "ffmpeg.exe", "ffprobe.exe", "deno.exe"]
            .iter()
            .all(|n| self.root.join(n).is_file())
    }
    pub fn args(&self, mut args: Vec<String>) -> Vec<String> {
        let mut extra = vec![
            "--ffmpeg-location".into(),
            self.root.to_string_lossy().into(),
            "--js-runtimes".into(),
            format!("deno:{}", self.root.join("deno.exe").display()),
        ];
        extra.append(&mut args);
        extra
    }
    pub fn download(
        &self,
        t: &Task,
        stop: Arc<AtomicBool>,
        mut event: impl FnMut(EngineEvent),
    ) -> AppResult<PathBuf> {
        if !self.ready() {
            return Err("В комплекте отсутствуют движки. Восстановите папку resources.".into());
        }
        let mut args = download_args(t)?;
        #[cfg(all(windows, feature = "windows-compatible-protection"))]
        let session = {
            let session = Session::new(&self.root, Mode::Download, &stop)?;
            let index = args
                .iter()
                .position(|arg| arg == "-o")
                .ok_or("Missing output template")?
                + 1;
            let name = Path::new(&args[index])
                .file_name()
                .ok_or("Missing output name")?;
            args[index] = session.work().join(name).to_string_lossy().into_owned();
            session
        };
        // Resolve once and reject collections before any media download. Reuse the
        // resolved JSON so a playlist cannot expand between validation and download.
        let mut resolve_args = base_args();
        let cookies = crate::youtube::cookie_jar(self.youtube_cookie_file.as_deref(), &t.url)?;
        #[cfg(all(windows, feature = "windows-compatible-protection"))]
        let scoped_cookies = session.private_cookie_jar(&cookies)?;
        #[cfg(all(windows, feature = "windows-compatible-protection"))]
        Session::add_cookie_arg(&mut resolve_args, &scoped_cookies);
        #[cfg(not(all(windows, feature = "windows-compatible-protection")))]
        crate::youtube::add_cookie_arg(&mut resolve_args, &cookies);
        resolve_args.extend([
            "--dump-single-json".into(),
            "--skip-download".into(),
            "--flat-playlist".into(),
            "--playlist-end".into(),
            "1".into(),
            "--".into(),
            t.url.clone(),
        ]);
        let mut raw = String::new();
        let mut resolve_error = String::new();
        let on_resolve_line = |line: &str| {
            if line.starts_with('{') {
                raw = line.to_string();
            } else if line.starts_with("ERROR:") {
                resolve_error = line.to_string();
            }
        };
        let resolve_timeout = Duration::from_secs(60);
        #[cfg(all(windows, feature = "windows-compatible-protection"))]
        let result = session.run(
            &session.yt_args(resolve_args),
            &stop,
            resolve_timeout,
            on_resolve_line,
        );
        #[cfg(not(all(windows, feature = "windows-compatible-protection")))]
        let result = process::run(
            "resolve_source",
            &self.root.join("yt-dlp.exe"),
            &self.args(resolve_args),
            stop.clone(),
            resolve_timeout,
            on_resolve_line,
        );
        result.map_err(|e| {
            if resolve_error.is_empty() {
                e
            } else {
                user_error(&resolve_error)
            }
        })?;
        let metadata = crate::metadata::parse_metadata(&raw, &t.url)?;
        event(EngineEvent::Title(metadata.title));
        #[cfg(not(all(windows, feature = "windows-compatible-protection")))]
        let mut info =
            tempfile::NamedTempFile::new().map_err(|_| "Не удалось подготовить временный файл.")?;
        #[cfg(not(all(windows, feature = "windows-compatible-protection")))]
        info.write_all(raw.as_bytes())
            .map_err(|_| "Не удалось записать данные загрузки.")?;
        #[cfg(not(all(windows, feature = "windows-compatible-protection")))]
        let info = info.into_temp_path();
        #[cfg(all(windows, feature = "windows-compatible-protection"))]
        let info = session.write_input("resolved.json", raw.as_bytes())?;
        args.truncate(args.len() - 2);
        #[cfg(not(all(windows, feature = "windows-compatible-protection")))]
        crate::youtube::add_cookie_arg(&mut args, &cookies);
        #[cfg(all(windows, feature = "windows-compatible-protection"))]
        Session::add_cookie_arg(&mut args, &scoped_cookies);
        args.extend([
            "--load-info-json".into(),
            info.to_string_lossy().into_owned(),
        ]);
        if serde_json::from_str::<serde_json::Value>(&raw)
            .ok()
            .is_some_and(|v| v["extractor"] == "generic")
        {
            args.extend(["--impersonate".into(), "chrome".into()]);
        }
        let mut file = None;
        let mut diagnostic = String::new();
        let on_download_line = |line: &str| {
            if let Some(e) = parse_event(line) {
                if let EngineEvent::File(ref p) = e {
                    file = Some(p.clone());
                }
                event(e);
            } else if line.starts_with("ERROR:") {
                diagnostic = redact(line);
            }
        };
        let download_timeout = Duration::from_secs(24 * 3600);
        #[cfg(all(windows, feature = "windows-compatible-protection"))]
        let result = session.run(
            &session.yt_args(args),
            &stop,
            download_timeout,
            on_download_line,
        );
        #[cfg(not(all(windows, feature = "windows-compatible-protection")))]
        let result = process::run(
            "download",
            &self.root.join("yt-dlp.exe"),
            &self.args(args),
            stop,
            download_timeout,
            on_download_line,
        );
        result.map_err(|e| {
            if diagnostic.is_empty() {
                e
            } else {
                user_error(&diagnostic)
            }
        })?;
        let p = file.ok_or("Движок не сообщил путь готового файла.")?;
        #[cfg(all(windows, feature = "windows-compatible-protection"))]
        let p = session.copy_result(&p, &t.folder, &t.id, &stop)?;
        checked_file(&t.folder, &p)
    }
}
pub fn checked_file(folder: &Path, path: &Path) -> AppResult<PathBuf> {
    let root = folder.canonicalize().map_err(|_| "Папка недоступна.")?;
    let p = path
        .canonicalize()
        .map_err(|_| "Файл перемещён или удалён.")?;
    if !p.starts_with(root) || !p.is_file() {
        return Err("Файл этой задачи недоступен.".into());
    }
    Ok(p)
}
