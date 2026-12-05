//! Local, bounded diagnostic events. Never persist free-form engine output.
use serde_json::{json, Value};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};

static DIRECTORY: OnceLock<PathBuf> = OnceLock::new();
static WRITER: Mutex<()> = Mutex::new(());
const MAX_BYTES: u64 = 512 * 1024;

#[cfg(all(feature = "desktop", feature = "test-diagnostics"))]
pub fn init(root: &Path) {
    let _ = DIRECTORY.set(root.join("diagnostics"));
    event(
        "app_started",
        json!({
            "version": env!("CARGO_PKG_VERSION"), "build": "test-diagnostics",
            "os": std::env::consts::OS, "arch": std::env::consts::ARCH
        }),
    );
}

pub fn enabled() -> bool {
    DIRECTORY.get().is_some()
}

pub fn event(name: &'static str, fields: Value) {
    let Some(dir) = DIRECTORY.get() else { return };
    let Ok(_writer) = WRITER.lock() else { return };
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let mut line = json!({"unix_ms": ts, "event": name, "details": fields}).to_string();
    line.push('\n');
    // Logging must not break downloads, even on a full disk or with no write access.
    let _ = append(dir, line.as_bytes(), MAX_BYTES);
}

fn append(dir: &Path, line: &[u8], max_bytes: u64) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let path = dir.join("potok-diagnostics.jsonl");
    if fs::metadata(&path).is_ok_and(|m| m.len().saturating_add(line.len() as u64) > max_bytes) {
        let old = dir.join("potok-diagnostics.previous.jsonl");
        match fs::remove_file(&old) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        fs::rename(&path, old)?;
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(line)
}

// Map only recognized engine messages to fixed labels. Do not retain arguments,
// URL, media title, command lines, stderr snippets, file paths or cookie data.
pub fn category(stderr: &str) -> Option<&'static str> {
    let s = stderr.to_ascii_lowercase();
    let result = if s.contains("http error 403") || s.contains("status code 403") {
        "http_403"
    } else if s.contains("http error 404") || s.contains("status code 404") {
        "http_404"
    } else if s.contains("http error 429") || s.contains("status code 429") {
        "http_429"
    } else if s.contains("timed out") || s.contains("timeout") {
        "network_timeout"
    } else if s.contains("getaddrinfo")
        || s.contains("name resolution")
        || s.contains("failed to resolve")
    {
        "dns"
    } else if s.contains("certificate verify failed") || s.contains("ssl error") {
        "tls"
    } else if s.contains("connection refused")
        || s.contains("connection reset")
        || s.contains("network is unreachable")
    {
        "connection"
    } else if s.contains("sign in")
        || s.contains("login required")
        || s.contains("cookies are required")
    {
        "authentication_required"
    } else if s.contains("unsupported url") || s.contains("no suitable extractor") {
        "unsupported_source"
    } else if s.contains("no space left")
        || s.contains("disk full")
        || s.contains("not enough space")
    {
        "disk_full"
    } else if s.contains("permission denied") || s.contains("access is denied") {
        "permission_denied"
    } else if s.contains("ffmpeg not found") || s.contains("ffprobe not found") {
        "media_tool_missing"
    } else if s.starts_with("error:") {
        "unclassified_engine_error"
    } else {
        return None;
    };
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn categorizes_without_persisting_source_details() {
        assert_eq!(
            category("ERROR: HTTP Error 403 https://example.test/x?token=secret"),
            Some("http_403")
        );
        assert_eq!(
            category("ERROR: private user path C:\\Users\\Name"),
            Some("unclassified_engine_error")
        );
        assert_eq!(category("arbitrary sensitive output"), None);
    }
    #[test]
    fn rotates_and_keeps_only_one_previous_file() {
        let dir = tempfile::tempdir().unwrap();
        for line in [b"111\n", b"222\n", b"333\n", b"444\n"] {
            append(dir.path(), line, 5).unwrap();
        }
        assert_eq!(
            fs::read(dir.path().join("potok-diagnostics.jsonl")).unwrap(),
            b"444\n"
        );
        assert_eq!(
            fs::read(dir.path().join("potok-diagnostics.previous.jsonl")).unwrap(),
            b"333\n"
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }
    #[cfg(windows)]
    #[test]
    fn windows_runner_persists_exit_and_timeout_without_raw_stderr() {
        use std::{
            sync::{atomic::AtomicBool, Arc},
            time::Duration,
        };
        let temp = tempfile::tempdir().unwrap();
        DIRECTORY.set(temp.path().to_path_buf()).unwrap();
        let sys = std::env::var_os("SystemRoot").unwrap();
        let cmd = PathBuf::from(sys).join("System32").join("cmd.exe");
        let run = |stage, args: &[&str], timeout| {
            crate::process::run(
                stage,
                &cmd,
                &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
                Arc::new(AtomicBool::new(false)),
                timeout,
                |_| {},
            )
        };
        assert!(run("test_failure",
            &["/D", "/C", "echo ERROR: HTTP Error 403 https://example.test/?token=privatemarker 1>&2 & exit /b 9"],
            Duration::from_secs(8),
        ).is_err());
        assert!(run(
            "test_timeout",
            &["/D", "/C", "ping -n 4 127.0.0.1"],
            Duration::from_millis(100),
        )
        .is_err());
        let raw = fs::read_to_string(temp.path().join("potok-diagnostics.jsonl")).unwrap();
        assert!(!raw.contains("privatemarker") && !raw.contains("example.test"));
        let events: Vec<Value> = raw
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let failed = &events[1]["details"];
        assert_eq!(events[0]["event"], "stage_started");
        assert_eq!(events[0]["details"]["id"], failed["id"]);
        assert_eq!(failed["outcome"], "nonzero_exit");
        assert_eq!(failed["exit_code"], 9);
        assert_eq!(failed["engine_categories"], json!(["http_403"]));
        assert_eq!(events[3]["details"]["outcome"], "timeout");
    }
}
