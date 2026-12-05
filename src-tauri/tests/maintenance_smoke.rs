use potok_lib::{media, process, updater};
use std::{
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc},
    time::Duration,
};

fn engines() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources")
}

#[test]
#[ignore = "read-only official GitHub release check; no video requests"]
fn official_update_check_reads_installed_manifest() {
    let current = updater::status(&engines()).unwrap();
    let checked = updater::check(&engines()).unwrap();
    assert_eq!(current.current, checked.current);
    assert!(checked.latest.is_some());
    println!("installed={} latest={:?}", checked.current, checked.latest);
}

#[test]
#[ignore = "requires bundled FFmpeg/ffprobe; synthetic media only, no network"]
fn bundled_probe_reads_real_local_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Проверка, 2⧸3.mp4");
    let args = vec![
        "-v".into(),
        "error".into(),
        "-f".into(),
        "lavfi".into(),
        "-i".into(),
        "color=c=black:s=128x72:d=0.1".into(),
        "-c:v".into(),
        "libx264".into(),
        file.to_string_lossy().into_owned(),
    ];
    let stop = Arc::new(AtomicBool::new(false));
    process::run(
        "test",
        &engines().join("ffmpeg.exe"),
        &args,
        stop.clone(),
        Duration::from_secs(20),
        |_| {},
    )
    .unwrap();
    let info = media::inspect(&engines(), &file, stop).unwrap();
    assert_eq!(info.width, Some(128));
    assert_eq!(info.height, Some(72));
    assert_eq!(info.video_codec.as_deref(), Some("h264"));
    assert_eq!(info.size_bytes, std::fs::metadata(file).unwrap().len());
}

#[test]
#[ignore = "downloads official yt-dlp to a disposable directory; never changes installed resources"]
fn official_install_and_rollback_in_disposable_folder() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["yt-dlp.exe", "manifest.json"] {
        std::fs::copy(engines().join(name), dir.path().join(name)).unwrap();
    }
    let before = updater::status(dir.path()).unwrap();
    let checked = updater::check(dir.path()).unwrap();
    if !checked.update_available {
        return;
    }
    let updated = updater::install(dir.path()).unwrap();
    assert_ne!(updated.current, before.current);
    assert!(updated.can_rollback);
    let restored = updater::rollback(dir.path()).unwrap();
    assert_eq!(restored.current, before.current);
    assert_eq!(
        std::fs::read(dir.path().join("yt-dlp.exe")).unwrap(),
        std::fs::read(engines().join("yt-dlp.exe")).unwrap()
    );
    println!("updated={} rollback={}", updated.current, restored.current);
}
