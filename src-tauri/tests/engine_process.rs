mod common;
use potok_lib::{engine::*, model::*};
#[test]
fn arguments_preserve_url_and_final_path_after_conversion() {
    let mut s = Snapshot::new(std::env::temp_dir());
    s.add_batch(
        "https://example.com/v?a=1&b=2",
        Options {
            quality: 1080,
            format: "mp3".into(),
        },
    )
    .unwrap();
    let a = download_args(&s.tasks[0]).unwrap();
    assert_eq!(a.last().unwrap(), "https://example.com/v?a=1&b=2");
    assert!(a.contains(&"--ignore-config".to_string()));
    assert!(matches!(
        parse_event("POTOK_FILE \"C:\\\\Videos\\\\a.mp3\""),
        Some(EngineEvent::File(_))
    ));
    assert!(matches!(
        parse_event("POTOK_PROGRESS {\"downloaded_bytes\":20,\"total_bytes\":null}"),
        Some(EngineEvent::Progress { percent: None, .. })
    ));
}
#[test]
fn diagnostics_redact_links() {
    let text = redact("ERROR https://example.org/a?token=secret failed");
    assert!(!text.contains("secret"));
}

#[test]
fn source_refusal_is_actionable_and_localized() {
    let message = user_error(
        "ERROR: HTTP Error 403 caused by Cloudflare anti-bot challenge; try --extractor-args",
    );
    assert!(message.contains("403"));
    assert!(!message.contains("--extractor"));
    assert!(!user_error("ERROR https://example.com/?token=secret").contains("secret"));
}

#[test]
fn youtube_auth_and_rate_limit_errors_are_distinct() {
    assert!(user_error("Sign in to confirm you're not a bot").contains("cookies.txt"));
    assert!(user_error("HTTP Error 429: Too Many Requests").contains("ограничил запросы"));
    assert!(user_error("No supported JavaScript runtime could be found").contains("JavaScript"));
}

#[test]
fn original_audio_extracts_track_and_playlist_is_rejected_before_download() {
    use std::sync::{atomic::AtomicBool, Arc};
    let dir = tempfile::tempdir().unwrap();
    let fixture = common::fake_engine(dir.path());
    let mut s = Snapshot::new(dir.path().to_path_buf());
    s.add_batch(
        "https://example.com/playlist-only",
        Options {
            quality: 0,
            format: "audio".into(),
        },
    )
    .unwrap();
    assert!(download_args(&s.tasks[0])
        .unwrap()
        .contains(&"-x".to_string()));
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    for name in ["yt-dlp.exe", "ffmpeg.exe", "ffprobe.exe", "deno.exe"] {
        std::fs::copy(fixture.as_path(), bin.join(name)).unwrap();
    }
    let error = Engine::new(bin)
        .download(&s.tasks[0], Arc::new(AtomicBool::new(false)), |_| {})
        .unwrap_err();
    assert!(error.contains("плейлист"), "{error}");
    assert!(!dir
        .path()
        .join(format!("Поток-{}", &s.tasks[0].id[..8]))
        .exists());
}

#[test]
fn child_success_and_failure_are_reported() {
    use std::{
        sync::{atomic::AtomicBool, Arc},
        time::Duration,
    };
    let dir = tempfile::tempdir().unwrap();
    let fixture = common::fake_engine(dir.path());
    let exe = fixture.as_path();
    let mut lines = vec![];
    potok_lib::process::run(
        "test",
        exe,
        &[],
        Arc::new(AtomicBool::new(false)),
        Duration::from_secs(5),
        |l| lines.push(l.to_string()),
    )
    .unwrap();
    assert!(lines.iter().any(|l| l.starts_with("POTOK_FILE")));
    assert!(potok_lib::process::run(
        "test",
        exe,
        &["fail".into()],
        Arc::new(AtomicBool::new(false)),
        Duration::from_secs(5),
        |_| {}
    )
    .is_err());
}
#[test]
fn tree_dies_on_stop() {
    use std::{
        sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        },
        time::Duration,
    };
    let dir = tempfile::tempdir().unwrap();
    let fixture = common::fake_engine(dir.path());
    let heartbeat = dir.path().join("heartbeat");
    let stop = Arc::new(AtomicBool::new(false));
    let signal = stop.clone();
    let result = potok_lib::process::run(
        "test",
        fixture.as_path(),
        &["tree".into(), heartbeat.to_string_lossy().into()],
        stop,
        Duration::from_secs(5),
        |line| {
            if line.starts_with("CHILD") {
                std::thread::sleep(Duration::from_millis(180));
                signal.store(true, Ordering::SeqCst);
            }
        },
    );
    assert!(result.is_err());
    let before = std::fs::read(&heartbeat).unwrap();
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(std::fs::read(&heartbeat).unwrap(), before);
}
