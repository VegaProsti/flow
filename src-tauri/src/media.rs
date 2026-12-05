#[cfg(all(windows, feature = "windows-compatible-protection"))]
use crate::compatible_engine::{Mode, Session};
use crate::model::{AppResult, FileInfo};
#[cfg(not(all(windows, feature = "windows-compatible-protection")))]
use crate::process;
use std::{
    fs,
    path::Path,
    sync::{atomic::AtomicBool, Arc},
    time::Duration,
};

const MAX_PROBE_BYTES: usize = 512 * 1024;

pub fn parse_probe(raw: &str, size_bytes: u64) -> AppResult<FileInfo> {
    if raw.len() > MAX_PROBE_BYTES {
        return Err("Слишком много данных о файле.".into());
    }
    let value: serde_json::Value =
        serde_json::from_str(raw).map_err(|_| "Не удалось прочитать сведения о файле.")?;
    let container = value["format"]["format_name"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .ok_or("Контейнер файла не определён.")?
        .to_string();
    let streams = value["streams"]
        .as_array()
        .ok_or("Потоки файла не определены.")?;
    let video = streams.iter().find(|stream| {
        stream["codec_type"] == "video"
            && stream["disposition"]["attached_pic"] != 1
            && stream["disposition"]["attached_pic"] != true
    });
    let audio = streams
        .iter()
        .find(|stream| stream["codec_type"] == "audio");
    if video.is_none() && audio.is_none() {
        return Err("Аудио и видео в файле не найдены.".into());
    }
    let dimension = |name: &str| {
        video
            .and_then(|stream| stream[name].as_u64())
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0)
    };
    let codec = |stream: Option<&serde_json::Value>| {
        stream
            .and_then(|s| s["codec_name"].as_str())
            .filter(|s| !s.is_empty() && s.len() <= 64)
            .map(str::to_string)
    };
    Ok(FileInfo {
        size_bytes,
        container,
        width: dimension("width"),
        height: dimension("height"),
        video_codec: codec(video),
        audio_codec: codec(audio),
    })
}

pub fn inspect(root: &Path, path: &Path, stop: Arc<AtomicBool>) -> AppResult<FileInfo> {
    let path = path
        .canonicalize()
        .map_err(|_| "Готовый файл недоступен.")?;
    let file = fs::metadata(&path).map_err(|_| "Готовый файл недоступен.")?;
    if !file.is_file() {
        return Err("Готовый файл недоступен.".into());
    }
    // File details are optional; avoid duplicating very large media in the scratch area.
    #[cfg(all(windows, feature = "windows-compatible-protection"))]
    if file.len() > 128 * 1024 * 1024 {
        return Err("File is too large for optional protected media inspection.".into());
    }
    #[cfg(all(windows, feature = "windows-compatible-protection"))]
    let session = Session::new(root, Mode::MediaInfo, &stop)?;
    #[cfg(all(windows, feature = "windows-compatible-protection"))]
    let path = session.put_media_input(&path, &stop)?;
    let args = vec![
        "-v".into(),
        "quiet".into(),
        "-protocol_whitelist".into(),
        "file".into(),
        "-show_entries".into(),
        "format=format_name:stream=codec_type,codec_name,width,height:stream_disposition=attached_pic"
            .into(),
        "-of".into(),
        "json".into(),
        "-i".into(),
        path.to_string_lossy().into_owned(),
    ];
    let mut raw = String::new();
    let mut overflow = false;
    let on_line = |line: &str| {
        if raw.len().saturating_add(line.len()).saturating_add(1) > MAX_PROBE_BYTES {
            overflow = true;
        }
        if !overflow {
            raw.push_str(line);
            raw.push('\n');
        }
    };
    let timeout = Duration::from_secs(20);
    #[cfg(all(windows, feature = "windows-compatible-protection"))]
    session.run(&args, &stop, timeout, on_line)?;
    #[cfg(not(all(windows, feature = "windows-compatible-protection")))]
    process::run(
        "inspect_media",
        &root.join("ffprobe.exe"),
        &args,
        stop,
        timeout,
        on_line,
    )?;
    if overflow {
        return Err("Слишком много данных о файле.".into());
    }
    parse_probe(&raw, file.len())
}
