use serde::{Deserialize, Serialize};
use std::{net::IpAddr, path::PathBuf};
use url::Url;

pub type AppResult<T> = Result<T, String>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Queued,
    Preparing,
    Downloading,
    Processing,
    Paused,
    Cancelled,
    Completed,
    Failed,
}
impl TaskState {
    pub fn active(&self) -> bool {
        matches!(self, Self::Preparing | Self::Downloading | Self::Processing)
    }
    pub fn unfinished(&self) -> bool {
        self.active() || matches!(self, Self::Queued | Self::Paused)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Options {
    pub quality: u32,
    pub format: String,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            quality: 1080,
            format: "video".into(),
        }
    }
}
impl Options {
    pub fn validate(&self) -> AppResult<()> {
        if self.quality > 8640
            || !["video", "mp4", "audio", "mp3", "m4a"].contains(&self.format.as_str())
        {
            return Err("Выберите качество и формат из списка.".into());
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub default_options: Options,
    #[serde(default)]
    pub youtube_cookie_file: Option<PathBuf>,
    pub folder: PathBuf,
    pub parallel: usize,
    pub rate_kib: u32,
    pub naming: String,
    pub theme: String,
}
impl Settings {
    pub fn validate(&self) -> AppResult<()> {
        self.default_options.validate()?;
        if !(1..=3).contains(&self.parallel)
            || self.rate_kib > 1_000_000
            || !["source", "date"].contains(&self.naming.as_str())
            || !["system", "light", "dark"].contains(&self.theme.as_str())
        {
            return Err("Некорректные настройки.".into());
        }
        if !self.folder.is_absolute() || !self.folder.is_dir() {
            return Err("Выберите существующую папку.".into());
        }
        if let Some(path) = self.youtube_cookie_file.as_deref() {
            if !path.is_absolute() {
                return Err("Выберите файл cookies через диалог.".into());
            }
            crate::youtube::cookie_jar(Some(path), "https://www.youtube.com/")?;
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MediaMetadata {
    pub title: String,
    pub source: String,
    pub duration: Option<f64>,
    pub cover_id: Option<String>,
    #[serde(default)]
    pub formats: Vec<MediaFormat>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MediaFormat {
    pub height: u32,
    pub ext: String,
    pub size_bytes: Option<u64>,
    pub approximate: bool,
    pub video_only: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileInfo {
    pub size_bytes: u64,
    pub container: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub url: String,
    pub title: String,
    pub source: String,
    pub duration: Option<f64>,
    pub cover_id: Option<String>,
    pub metadata_done: bool,
    pub options: Options,
    pub folder: PathBuf,
    pub naming: String,
    pub rate_kib: u32,
    pub state: TaskState,
    pub progress: Option<f64>,
    pub speed: Option<f64>,
    pub eta: Option<f64>,
    pub final_path: Option<PathBuf>,
    #[serde(default)]
    pub file_info: Option<FileInfo>,
    pub error: Option<String>,
    pub created: u64,
    pub generation: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    #[serde(skip)]
    pub(crate) user_queue_paused: bool,
    #[serde(skip)]
    pub(crate) abandoned_staging: Vec<AbandonedStaging>,
    pub version: u32,
    pub revision: u64,
    pub settings: Settings,
    pub tasks: Vec<Task>,
    pub queue_paused: bool,
    pub notice: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct AbandonedStaging {
    pub id: String,
    pub folder: PathBuf,
    pub identity: [u64; 3],
}

pub(crate) fn task_uuid(id: &str) -> AppResult<uuid::Uuid> {
    let invalid = || "Некорректный идентификатор задачи.".to_string();
    let parsed = uuid::Uuid::parse_str(id).map_err(|_| invalid())?;
    if parsed.hyphenated().to_string() != id {
        return Err(invalid());
    }
    Ok(parsed)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LineError {
    pub line: usize,
    pub message: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchResult {
    pub added: Vec<String>,
    pub errors: Vec<LineError>,
}

pub fn validate_url(raw: &str) -> AppResult<Url> {
    let mut u =
        Url::parse(raw.trim()).map_err(|_| "Введите полную ссылку https://…".to_string())?;
    if !["http", "https"].contains(&u.scheme())
        || !u.username().is_empty()
        || u.password().is_some()
    {
        return Err("Нужна публичная HTTP/HTTPS-ссылка без пароля.".into());
    }
    let host = u
        .host_str()
        .ok_or("В ссылке отсутствует адрес сайта.")?
        .trim_matches(['[', ']'])
        .trim_end_matches('.');
    if host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || !host.contains('.') && !host.contains(':')
    {
        return Err("Локальные адреса не поддерживаются.".into());
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        let private = match ip {
            IpAddr::V4(v) => {
                v.is_private()
                    || v.is_loopback()
                    || v.is_link_local()
                    || v.is_unspecified()
                    || v.is_broadcast()
                    || v.is_multicast()
                    || v.is_documentation()
                    || v.octets()[0] == 0
                    || v.octets()[0] >= 240
                    || (v.octets()[0] == 100 && (64..128).contains(&v.octets()[1]))
            }
            IpAddr::V6(v) => {
                if let Some(v4) = v.to_ipv4_mapped() {
                    validate_url(&format!("https://{v4}/")).is_err()
                } else {
                    v.is_loopback()
                        || v.is_unspecified()
                        || v.is_multicast()
                        || v.is_unique_local()
                        || v.is_unicast_link_local()
                }
            }
        };
        if private {
            return Err("Локальные и служебные адреса не поддерживаются.".into());
        }
    }
    u.set_fragment(None);
    Ok(u)
}
impl Snapshot {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            version: 1,
            revision: 0,
            settings: Settings {
                default_options: Options::default(),
                youtube_cookie_file: None,
                folder,
                parallel: 2,
                rate_kib: 0,
                naming: "source".into(),
                theme: "dark".into(),
            },
            tasks: vec![],
            queue_paused: false,
            user_queue_paused: false,
            abandoned_staging: Vec::new(),
            notice: None,
        }
    }
    pub fn add_batch(&mut self, input: &str, options: Options) -> AppResult<BatchResult> {
        options.validate()?;
        if input.len() > 100_000 {
            return Err("Слишком большой список ссылок.".into());
        }
        if input.lines().filter(|l| !l.trim().is_empty()).count() > 100 {
            return Err("Добавляйте не более 100 ссылок за раз.".into());
        }
        let mut r = BatchResult {
            added: vec![],
            errors: vec![],
        };
        for (i, line) in input
            .lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty())
        {
            let result =
                (|| {
                    let url = validate_url(line)?;
                    if self.tasks.iter().any(|t| {
                        t.state.unfinished() && t.url == url.as_str() && t.options == options
                    }) {
                        return Err("Такая загрузка уже есть в очереди.".into());
                    }
                    let source = url.host_str().unwrap_or("Видео").to_string();
                    let id = uuid::Uuid::new_v4().to_string();
                    self.tasks.push(Task {
                        id: id.clone(),
                        url: url.to_string(),
                        title: source.clone(),
                        source,
                        duration: None,
                        cover_id: None,
                        metadata_done: false,
                        options: options.clone(),
                        folder: self.settings.folder.clone(),
                        naming: self.settings.naming.clone(),
                        rate_kib: self.settings.rate_kib,
                        state: TaskState::Queued,
                        progress: None,
                        speed: None,
                        eta: None,
                        final_path: None,
                        file_info: None,
                        error: None,
                        created: std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs(),
                        generation: 0,
                    });
                    Ok(id)
                })();
            match result {
                Ok(id) => r.added.push(id),
                Err(message) => r.errors.push(LineError {
                    line: i + 1,
                    message,
                }),
            }
        }
        Ok(r)
    }
    pub fn set_queue_paused(&mut self, paused: bool) {
        self.user_queue_paused = paused;
        self.queue_paused = paused;
    }

    pub fn ready_ids(&self) -> Vec<String> {
        if self.queue_paused {
            return vec![];
        }
        let slots = self
            .settings
            .parallel
            .saturating_sub(self.tasks.iter().filter(|t| t.state.active()).count());
        self.tasks
            .iter()
            .filter(|t| t.state == TaskState::Queued)
            .take(slots)
            .map(|t| t.id.clone())
            .collect()
    }
    pub fn action(&mut self, id: &str, action: &str) -> AppResult<()> {
        let index = self
            .tasks
            .iter()
            .position(|t| t.id == id)
            .ok_or("Задача не найдена.")?;
        if ["resume", "retry", "redownload"].contains(&action)
            && self.tasks.iter().enumerate().any(|(other_index, other)| {
                other_index != index
                    && other.state.unfinished()
                    && other.url == self.tasks[index].url
                    && other.options == self.tasks[index].options
            })
        {
            return Err("Такая загрузка уже есть в очереди.".into());
        }
        let t = &mut self.tasks[index];
        match action {
            "pause"
                if t.state == TaskState::Queued
                    || matches!(t.state, TaskState::Preparing | TaskState::Downloading) =>
            {
                t.state = TaskState::Paused
            }
            "cancel" if t.state.unfinished() => t.state = TaskState::Cancelled,
            "resume" if t.state == TaskState::Paused => t.state = TaskState::Queued,
            "retry" if matches!(t.state, TaskState::Failed | TaskState::Cancelled) => {
                t.state = TaskState::Queued;
                t.error = None;
                t.progress = None;
            }
            "remove" if !t.state.active() => {
                if t.state != TaskState::Completed {
                    if let Some(abandoned) = crate::storage::remember_abandoned(t)? {
                        self.abandoned_staging.push(abandoned);
                    }
                }
                self.tasks.remove(index);
                return Ok(());
            }
            "redownload" if t.state == TaskState::Completed => {
                let mut new = t.clone();
                new.id = uuid::Uuid::new_v4().to_string();
                new.state = TaskState::Queued;
                new.final_path = None;
                new.file_info = None;
                new.progress = None;
                new.error = None;
                new.generation = 0;
                new.folder = self.settings.folder.clone();
                new.naming = self.settings.naming.clone();
                new.rate_kib = self.settings.rate_kib;
                new.created = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                // Separate partial streams; publish assigns a suffix for an existing filename.
                self.tasks.push(new);
                return Ok(());
            }
            _ => return Err("Действие недоступно для текущего состояния.".into()),
        }
        t.speed = None;
        t.eta = None;
        t.generation += 1;
        Ok(())
    }
}
