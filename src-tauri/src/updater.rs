use crate::{model::AppResult, process, store::atomic_replace};
use reqwest::{blocking::Client, redirect::Policy, Url};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
    time::Duration,
};

const API_URL: &str = "https://api.github.com/repos/yt-dlp/yt-dlp-nightly-builds/releases/latest";
const RELEASE_URL: &str = "https://github.com/yt-dlp/yt-dlp-nightly-builds/releases/download";
const EXECUTABLE: &str = "yt-dlp.exe";
const STATE_FILE: &str = "yt-dlp-update.json";
const BACKUP_DIR: &str = ".yt-dlp-updates";
const MAX_BINARY: u64 = 100 * 1024 * 1024;
const MAX_METADATA: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct UpdateInfo {
    pub current: String,
    pub latest: Option<String>,
    pub can_rollback: bool,
    pub update_available: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Version {
    version: String,
    sha256: String,
}

#[derive(Clone, Deserialize, Serialize)]
struct State {
    schema: u32,
    current: Version,
    previous: Option<Version>,
    // The active file hash decides whether an interrupted replacement committed.
    pending: Option<Version>,
    latest: Option<String>,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
}

/// Callers must hold the engine maintenance lock throughout these operations.
pub fn status(root: &Path) -> AppResult<UpdateInfo> {
    let state = load_state(root)?;
    Ok(info(root, &state))
}

pub fn check(root: &Path) -> AppResult<UpdateInfo> {
    let mut state = load_state(root)?;
    state.latest = Some(latest_release(&client()?)?.tag_name);
    Ok(info(root, &state))
}

pub fn install(root: &Path) -> AppResult<UpdateInfo> {
    let mut state = load_state(root)?;
    let client = client()?;
    let release = latest_release(&client)?;
    state.latest = Some(release.tag_name.clone());
    if !newer(&release.tag_name, &state.current.version) {
        return Ok(info(root, &state));
    }
    let checks = download_bytes(
        &client,
        &asset_url(&release.tag_name, "SHA2-256SUMS"),
        256 * 1024,
    )?;
    let expected = parse_checksum(
        std::str::from_utf8(&checks).map_err(|_| "Некорректный список SHA256.".to_string())?,
    )?;
    let target = Version {
        version: release.tag_name,
        sha256: expected,
    };
    let response = request(&client, &asset_url(&target.version, EXECUTABLE), 180)?;
    let mut staged = temporary(root, ".exe")?;
    bounded_copy(response, staged.as_file_mut(), MAX_BINARY)?;
    staged.as_file().sync_all().map_err(io_error)?;
    let staged = staged.into_temp_path();
    verify_hash(&staged, &target.sha256)?;
    verify_version(&staged, &target.version)?;
    switch(root, state, target, &staged, atomic_replace)
}

pub fn rollback(root: &Path) -> AppResult<UpdateInfo> {
    let state = load_state(root)?;
    let target = state
        .previous
        .clone()
        .ok_or_else(|| "Нет сохранённой версии для отката.".to_string())?;
    let staged = copy_verified(&backup_path(root, &target), root, &target.sha256)?;
    verify_version(&staged, &target.version)?;
    switch(root, state, target, &staged, atomic_replace)
}

fn info(root: &Path, state: &State) -> UpdateInfo {
    UpdateInfo {
        current: state.current.version.clone(),
        latest: state.latest.clone(),
        can_rollback: state.previous.as_ref().is_some_and(|previous| {
            verify_hash(&backup_path(root, previous), &previous.sha256).is_ok()
        }),
        update_available: state
            .latest
            .as_ref()
            .is_some_and(|latest| newer(latest, &state.current.version)),
    }
}

fn version_parts(version: &str) -> AppResult<[u32; 4]> {
    let parts: Vec<_> = version.split('.').collect();
    if parts.len() != 4
        || parts
            .iter()
            .zip([4, 2, 2, 6])
            .any(|(part, width)| part.len() != width || !part.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err("Некорректная версия nightly yt-dlp.".into());
    }
    let mut numbers = [0; 4];
    for (number, part) in numbers.iter_mut().zip(parts) {
        *number = part.parse().map_err(|_| "Некорректная версия yt-dlp.")?;
    }
    if numbers[0] < 2020
        || !(1..=12).contains(&numbers[1])
        || !(1..=31).contains(&numbers[2])
        || numbers[3] / 10000 > 23
        || numbers[3] / 100 % 100 > 59
        || numbers[3] % 100 > 59
    {
        return Err("Некорректная дата nightly yt-dlp.".into());
    }
    Ok(numbers)
}

fn newer(latest: &str, current: &str) -> bool {
    matches!((version_parts(latest), version_parts(current)), (Ok(a), Ok(b)) if a > b)
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

fn parse_checksum(text: &str) -> AppResult<String> {
    let mut found = None;
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        if let (Some(hash), Some(name), None) = (fields.next(), fields.next(), fields.next()) {
            if name.strip_prefix('*').unwrap_or(name) == EXECUTABLE {
                if !valid_hash(hash) || found.is_some() {
                    return Err("Некорректный или неоднозначный SHA256 yt-dlp.".into());
                }
                found = Some(hash.to_ascii_lowercase());
            }
        }
    }
    found.ok_or_else(|| "В официальном списке нет SHA256 yt-dlp.exe.".into())
}

fn asset_url(version: &str, name: &str) -> String {
    format!("{RELEASE_URL}/{version}/{name}")
}

fn allowed_url(url: &Url) -> bool {
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some_and(|port| port != 443)
        || url.fragment().is_some()
    {
        return false;
    }
    match url.host_str() {
        Some("api.github.com") => url.as_str() == API_URL,
        Some("github.com") => {
            let Some(path) = url
                .path()
                .strip_prefix("/yt-dlp/yt-dlp-nightly-builds/releases/download/")
            else {
                return false;
            };
            path.split_once('/').is_some_and(|(version, name)| {
                version_parts(version).is_ok()
                    && [EXECUTABLE, "SHA2-256SUMS"].contains(&name)
                    && url.query().is_none()
            })
        }
        Some("release-assets.githubusercontent.com") => {
            url.path().starts_with("/github-production-release-asset/")
        }
        Some("objects.githubusercontent.com") => url
            .path()
            .starts_with("/github-production-release-asset-2e65be/"),
        _ => false,
    }
}

fn client() -> AppResult<Client> {
    Client::builder()
        .user_agent("Potok-yt-dlp-updater")
        .https_only(true)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .redirect(Policy::custom(|attempt| {
            if attempt.previous().len() > 4 || !allowed_url(attempt.url()) {
                attempt.error("Недопустимое перенаправление обновления.")
            } else {
                attempt.follow()
            }
        }))
        .build()
        .map_err(|_| "Не удалось подготовить HTTPS для обновления.".into())
}

fn request(client: &Client, url: &str, seconds: u64) -> AppResult<reqwest::blocking::Response> {
    let parsed = Url::parse(url).map_err(|_| "Некорректный адрес обновления.".to_string())?;
    if !allowed_url(&parsed) {
        return Err("Разрешены только официальные файлы yt-dlp.".into());
    }
    client
        .get(parsed)
        .timeout(Duration::from_secs(seconds))
        .header("Accept", "application/vnd.github+json")
        .send()
        .and_then(|response| response.error_for_status())
        .map_err(|_| "Не удалось получить обновление с GitHub. Проверьте сеть и повторите.".into())
}

fn download_bytes(client: &Client, url: &str, limit: u64) -> AppResult<Vec<u8>> {
    let response = request(client, url, 30)?;
    let mut bytes = Vec::new();
    bounded_copy(response, &mut bytes, limit)?;
    Ok(bytes)
}

fn bounded_copy(reader: impl Read, writer: &mut impl Write, limit: u64) -> AppResult<()> {
    let size = std::io::copy(&mut reader.take(limit + 1), writer).map_err(io_error)?;
    if size > limit {
        return Err("Файл обновления превышает допустимый размер.".into());
    }
    Ok(())
}

fn latest_release(client: &Client) -> AppResult<Release> {
    let bytes = download_bytes(client, API_URL, MAX_METADATA)?;
    let release: Release = serde_json::from_slice(&bytes)
        .map_err(|_| "Некорректный ответ GitHub о версии yt-dlp.".to_string())?;
    validate_release(&release)?;
    Ok(release)
}

fn validate_release(release: &Release) -> AppResult<()> {
    version_parts(&release.tag_name)?;
    if release.draft {
        return Err("Версия yt-dlp ещё не опубликована.".into());
    }
    for (name, limit) in [(EXECUTABLE, MAX_BINARY), ("SHA2-256SUMS", 256 * 1024)] {
        let matches: Vec<_> = release
            .assets
            .iter()
            .filter(|asset| asset.name == name)
            .collect();
        if matches.len() != 1
            || matches[0].browser_download_url != asset_url(&release.tag_name, name)
            || matches[0].size == 0
            || matches[0].size > limit
        {
            return Err("В официальном выпуске отсутствуют корректные файлы обновления.".into());
        }
    }
    Ok(())
}

fn regular_file(path: &Path) -> AppResult<fs::Metadata> {
    let metadata = fs::symlink_metadata(path).map_err(io_error)?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err("Ожидался обычный файл движка или его метаданных.".into());
    }
    Ok(metadata)
}

fn file_hash(path: &Path) -> AppResult<String> {
    if regular_file(path)?.len() > MAX_BINARY {
        return Err("Движок превышает допустимый размер.".into());
    }
    let mut file = fs::File::open(path).map_err(io_error)?;
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash).map_err(io_error)?;
    Ok(format!("{:x}", hash.finalize()))
}

fn verify_hash(path: &Path, expected: &str) -> AppResult<()> {
    if file_hash(path)? != expected {
        return Err("SHA256 yt-dlp не совпадает. Рабочая версия сохранена.".into());
    }
    Ok(())
}

fn verify_version(path: &Path, expected: &str) -> AppResult<()> {
    let mut version = None;
    process::run(
        "check_engine_version",
        path,
        &["--ignore-config".into(), "--version".into()],
        Arc::new(AtomicBool::new(false)),
        Duration::from_secs(20),
        |line| {
            if version_parts(line).is_ok() {
                version = Some(line.to_string());
            }
        },
    )
    .map_err(|_| "Новая версия yt-dlp не запускается. Рабочая версия сохранена.".to_string())?;
    if version.as_deref() != Some(expected) {
        return Err("Версия файла yt-dlp не совпадает с выпуском.".into());
    }
    Ok(())
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> AppResult<T> {
    if regular_file(path)?.len() > MAX_METADATA {
        return Err("Метаданные движка слишком велики.".into());
    }
    let bytes = fs::read(path).map_err(io_error)?;
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    serde_json::from_slice(bytes).map_err(|_| "Не удалось прочитать метаданные yt-dlp.".into())
}

fn validate_version(version: &Version) -> AppResult<()> {
    version_parts(&version.version)?;
    if !valid_hash(&version.sha256) || version.sha256 != version.sha256.to_ascii_lowercase() {
        return Err("Некорректный SHA256 в метаданных yt-dlp.".into());
    }
    Ok(())
}

fn load_state(root: &Path) -> AppResult<State> {
    let active_hash = file_hash(&root.join(EXECUTABLE))?;
    let state_path = root.join(STATE_FILE);
    if state_path.try_exists().map_err(io_error)? {
        let mut state: State = read_json(&state_path)?;
        if state.schema != 1 {
            return Err("Эти метаданные обновления требуют более новой версии Потока.".into());
        }
        for version in [&state.current]
            .into_iter()
            .chain(state.previous.as_ref())
            .chain(state.pending.as_ref())
        {
            validate_version(version)?;
        }
        if let Some(latest) = &state.latest {
            version_parts(latest)?;
        }
        if state
            .pending
            .as_ref()
            .is_some_and(|pending| pending.sha256 == active_hash)
        {
            state.previous = Some(state.current);
            state.current = state.pending.take().unwrap();
        } else if state.current.sha256 != active_hash {
            return Err(
                "Файл yt-dlp изменён вне обновления. Восстановите комплект приложения.".into(),
            );
        }
        state.pending = None;
        return Ok(state);
    }

    // manifest.json remains the original package's provenance; runtime changes
    // are described separately instead of rewriting unrelated package claims.
    let manifest: serde_json::Value = read_json(&root.join("manifest.json"))?;
    let version = manifest["yt_dlp"]
        .as_str()
        .ok_or_else(|| "В комплекте не указана версия yt-dlp.".to_string())?;
    version_parts(version)?;
    if manifest["yt_source"].as_str() != Some(asset_url(version, EXECUTABLE).as_str()) {
        return Err("Обновление доступно для официального nightly-комплекта yt-dlp.".into());
    }
    let hashes: Vec<_> = manifest["files"]
        .as_array()
        .ok_or_else(|| "В комплекте нет списка файлов движков.".to_string())?
        .iter()
        .filter(|entry| entry["name"].as_str() == Some(EXECUTABLE))
        .filter_map(|entry| entry["sha256"].as_str())
        .collect();
    if hashes.len() != 1 || hashes[0].to_ascii_lowercase() != active_hash {
        return Err("SHA256 установленного yt-dlp не совпадает с комплектом.".into());
    }
    Ok(State {
        schema: 1,
        current: Version {
            version: version.into(),
            sha256: active_hash,
        },
        previous: None,
        pending: None,
        latest: None,
    })
}

fn temporary(root: &Path, suffix: &str) -> AppResult<tempfile::NamedTempFile> {
    tempfile::Builder::new()
        .prefix(".yt-dlp-stage-")
        .suffix(suffix)
        .tempfile_in(root)
        .map_err(io_error)
}

fn backup_path(root: &Path, version: &Version) -> PathBuf {
    root.join(BACKUP_DIR)
        .join(format!("{}.exe", version.sha256))
}

fn copy_verified(source: &Path, root: &Path, expected: &str) -> AppResult<tempfile::TempPath> {
    regular_file(source)?;
    let mut temp = temporary(root, ".exe")?;
    let file = fs::File::open(source).map_err(io_error)?;
    bounded_copy(file, temp.as_file_mut(), MAX_BINARY)?;
    temp.as_file().sync_all().map_err(io_error)?;
    let temp = temp.into_temp_path();
    verify_hash(&temp, expected)?;
    Ok(temp)
}

fn save_state(root: &Path, state: &State) -> AppResult<()> {
    let mut temp = temporary(root, ".json")?;
    serde_json::to_writer(temp.as_file_mut(), state).map_err(|e| e.to_string())?;
    temp.as_file().sync_all().map_err(io_error)?;
    let temp = temp.into_temp_path();
    atomic_replace(&temp, &root.join(STATE_FILE)).map_err(io_error)
}

fn switch(
    root: &Path,
    mut state: State,
    target: Version,
    staged: &Path,
    replace: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> AppResult<UpdateInfo> {
    validate_version(&target)?;
    verify_hash(staged, &target.sha256)?;
    verify_hash(&root.join(EXECUTABLE), &state.current.sha256)?;
    let directory = root.join(BACKUP_DIR);
    if !directory.try_exists().map_err(io_error)? {
        fs::create_dir(&directory).map_err(io_error)?;
    }
    let metadata = fs::symlink_metadata(&directory).map_err(io_error)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err("Каталог резервной версии должен быть обычной папкой.".into());
    }
    // Copy into a fresh file, then rename: packaged hardlinks stay unchanged.
    let backup = copy_verified(&root.join(EXECUTABLE), &directory, &state.current.sha256)?;
    atomic_replace(&backup, &backup_path(root, &state.current)).map_err(io_error)?;
    state.pending = Some(target.clone());
    save_state(root, &state)?;
    // No fallible metadata write follows the atomic executable replacement.
    replace(staged, &root.join(EXECUTABLE)).map_err(io_error)?;
    state.previous = Some(state.current);
    state.current = target;
    state.pending = None;
    prune_backups(root, &state);
    Ok(info(root, &state))
}

fn prune_backups(root: &Path, state: &State) {
    let Ok(entries) = fs::read_dir(root.join(BACKUP_DIR)) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(hash) = name.to_str().and_then(|name| name.strip_suffix(".exe")) else {
            continue;
        };
        if valid_hash(hash)
            && hash != state.current.sha256
            && !state
                .previous
                .as_ref()
                .is_some_and(|previous| hash == previous.sha256)
            && entry
                .file_type()
                .is_ok_and(|kind| kind.is_file() && !kind.is_symlink())
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn io_error(error: std::io::Error) -> String {
    format!("Не удалось подготовить обновление yt-dlp: {error}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(label: &str, bytes: &[u8]) -> Version {
        Version {
            version: label.into(),
            sha256: format!("{:x}", Sha256::digest(bytes)),
        }
    }

    fn fixture() -> (tempfile::TempDir, Version) {
        let root = tempfile::tempdir().unwrap();
        let current = version("2026.11.17.232707", b"old engine");
        fs::write(root.path().join(EXECUTABLE), b"old engine").unwrap();
        let manifest = serde_json::json!({
            "yt_dlp": current.version,
            "yt_source": asset_url(&current.version, EXECUTABLE),
            "files": [{"name": EXECUTABLE, "sha256": current.sha256.to_uppercase()}],
            "ffmpeg_source": "unchanged"
        });
        fs::write(
            root.path().join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        (root, current)
    }

    #[test]
    fn checksums_match_exact_asset_and_reject_duplicates() {
        let hash = "a".repeat(64);
        assert_eq!(
            parse_checksum(&format!("{hash}  yt-dlp.exe\r\n")).unwrap(),
            hash
        );
        assert_eq!(
            parse_checksum(&format!("{hash} *yt-dlp.exe")).unwrap(),
            hash
        );
        assert!(parse_checksum(&format!("{hash}  other-yt-dlp.exe")).is_err());
        assert!(parse_checksum(&format!("{hash} yt-dlp.exe\n{hash} yt-dlp.exe")).is_err());
        assert!(parse_checksum("not-a-sha256 yt-dlp.exe").is_err());
    }

    #[test]
    fn versions_and_network_addresses_are_restricted() {
        assert!(newer("2026.11.24.232653", "2026.11.17.232707"));
        assert!(!newer("2026.11.17.232707", "2026.11.24.232653"));
        for invalid in [
            "2026.11.24",
            "../2026.11.24.232653",
            "2026.99.24.232653",
            "2026.11.24.996060",
        ] {
            assert!(version_parts(invalid).is_err());
        }
        assert!(allowed_url(
            &Url::parse(&asset_url("2026.11.24.232653", EXECUTABLE)).unwrap()
        ));
        for invalid in [
            "http://github.com/yt-dlp/yt-dlp-nightly-builds/releases/download/2026.11.24.232653/yt-dlp.exe",
            "https://github.com.evil.test/yt-dlp.exe",
            "https://github.com/other/repo/releases/download/2026.11.24.232653/yt-dlp.exe",
            "https://release-assets.githubusercontent.com.evil.test/github-production-release-asset/file",
            "https://github.com/yt-dlp/yt-dlp-nightly-builds/releases/download/2026.11.24.232653/yt-dlp.exe?url=bad",
        ] {
            assert!(!allowed_url(&Url::parse(invalid).unwrap()));
        }
    }

    #[test]
    fn bounded_reads_and_wrong_hash_fail_before_replacement() {
        assert!(bounded_copy(&b"oversized"[..], &mut Vec::new(), 3).is_err());
        let (root, old) = fixture();
        let source = root.path().join("candidate.exe");
        fs::write(&source, b"bad download").unwrap();
        let target = version("2026.11.24.232653", b"expected download");
        assert!(switch(
            root.path(),
            load_state(root.path()).unwrap(),
            target,
            &source,
            |_, _| panic!("must not replace")
        )
        .is_err());
        assert_eq!(
            file_hash(&root.path().join(EXECUTABLE)).unwrap(),
            old.sha256
        );
        assert!(!root.path().join(STATE_FILE).exists());
    }

    #[test]
    fn rollback_alternates_versions_and_preserves_hardlinks_and_manifest() {
        let (root, old) = fixture();
        let original_manifest = fs::read(root.path().join("manifest.json")).unwrap();
        let original = root.path().join("packaged-original.exe");
        fs::hard_link(root.path().join(EXECUTABLE), &original).unwrap();
        let new = version("2026.11.24.232653", b"new engine");
        let source = root.path().join("candidate.exe");
        fs::write(&source, b"new engine").unwrap();
        let mut state = load_state(root.path()).unwrap();
        state.latest = Some(new.version.clone());
        switch(root.path(), state, new.clone(), &source, atomic_replace).unwrap();
        assert_eq!(fs::read(&original).unwrap(), b"old engine");
        assert_eq!(status(root.path()).unwrap().current, new.version);
        for target in [&old, &new, &old] {
            let state = load_state(root.path()).unwrap();
            assert_eq!(state.previous.as_ref().unwrap().sha256, target.sha256);
            let staged = copy_verified(
                &backup_path(root.path(), target),
                root.path(),
                &target.sha256,
            )
            .unwrap();
            switch(root.path(), state, target.clone(), &staged, atomic_replace).unwrap();
            let info = status(root.path()).unwrap();
            assert_eq!(info.current, target.version);
            assert!(info.can_rollback);
            assert_eq!(info.update_available, target.version == old.version);
        }
        assert_eq!(
            fs::read(root.path().join("manifest.json")).unwrap(),
            original_manifest
        );
    }

    #[test]
    fn failed_atomic_replace_preserves_current_and_prior_rollback() {
        let (root, old) = fixture();
        let newer = version("2026.11.24.232653", b"new engine");
        let source = root.path().join("candidate.exe");
        fs::write(&source, b"new engine").unwrap();
        switch(
            root.path(),
            load_state(root.path()).unwrap(),
            newer.clone(),
            &source,
            atomic_replace,
        )
        .unwrap();
        let newest = version("2026.11.25.232653", b"newest engine");
        fs::write(&source, b"newest engine").unwrap();
        let error = switch(
            root.path(),
            load_state(root.path()).unwrap(),
            newest,
            &source,
            |_, _| {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "locked",
                ))
            },
        );
        assert!(error.is_err());
        let state = load_state(root.path()).unwrap();
        assert_eq!(state.current.sha256, newer.sha256);
        assert_eq!(state.previous.unwrap().sha256, old.sha256);
        assert!(status(root.path()).unwrap().can_rollback);
        fs::write(backup_path(root.path(), &old), b"corrupted").unwrap();
        assert!(!status(root.path()).unwrap().can_rollback);
        assert!(copy_verified(&backup_path(root.path(), &old), root.path(), &old.sha256).is_err());
        assert_eq!(
            file_hash(&root.path().join(EXECUTABLE)).unwrap(),
            newer.sha256
        );
    }

    #[test]
    fn failed_metadata_write_leaves_active_binary_unchanged() {
        let (root, old) = fixture();
        let state = load_state(root.path()).unwrap();
        fs::create_dir(root.path().join(STATE_FILE)).unwrap();
        let source = root.path().join("candidate.exe");
        fs::write(&source, b"new engine").unwrap();
        let target = version("2026.11.24.232653", b"new engine");
        assert!(switch(root.path(), state, target, &source, |_, _| panic!(
            "must not replace"
        ))
        .is_err());
        assert_eq!(
            file_hash(&root.path().join(EXECUTABLE)).unwrap(),
            old.sha256
        );
    }
}
