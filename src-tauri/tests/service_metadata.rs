mod common;
use potok_lib::{model::*, service::Service};
use std::time::{Duration, Instant};
#[test]
fn shutdown_stops_busy_workers_and_saves_paused_queue() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = common::fake_engine(dir.path());
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    for n in ["yt-dlp.exe", "ffmpeg.exe", "ffprobe.exe", "deno.exe"] {
        std::fs::copy(fixture.as_path(), bin.join(n)).unwrap();
    }
    let svc = Service::new(dir.path().join("state"), bin, dir.path().to_path_buf()).unwrap();
    svc.change(|s| s.add_batch("https://example.com/slow-close", Options::default()))
        .unwrap();
    svc.start();
    let started = Instant::now();
    while svc.snapshot().tasks[0].state == TaskState::Queued
        && started.elapsed() < Duration::from_secs(3)
    {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(svc.snapshot().tasks[0].state, TaskState::Preparing);
    let closing = Instant::now();
    svc.shutdown().unwrap();
    assert!(closing.elapsed() < Duration::from_secs(4));
    let saved = svc.store.load(dir.path().to_path_buf()).unwrap();
    assert!(saved.queue_paused);
    assert_eq!(saved.tasks[0].state, TaskState::Paused);
}
#[test]
fn completed_jobs_still_receive_metadata_after_slots_free() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = common::fake_engine(dir.path());
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    for n in ["yt-dlp.exe", "ffmpeg.exe", "ffprobe.exe", "deno.exe"] {
        std::fs::copy(fixture.as_path(), bin.join(n)).unwrap();
    }
    let svc = Service::new(dir.path().join("state"), bin, dir.path().to_path_buf()).unwrap();
    svc.change(|s| {
        s.add_batch(
            "https://example.com/a\nhttps://example.com/b\nhttps://example.com/c",
            Options::default(),
        )?;
        s.queue_paused = true;
        for t in &mut s.tasks {
            t.state = TaskState::Completed;
        }
        Ok(())
    })
    .unwrap();
    svc.start();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(4)
        && svc.snapshot().tasks.iter().any(|t| !t.metadata_done)
    {
        std::thread::sleep(Duration::from_millis(50));
    }
    let snapshot = svc.snapshot();
    svc.shutdown().unwrap();
    assert!(snapshot
        .tasks
        .iter()
        .all(|t| t.title == "Test" && t.metadata_done));
}

#[test]
fn failed_shutdown_can_resume_and_restored_metadata_is_requested_on_resume() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = common::fake_engine(dir.path());
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    for name in ["yt-dlp.exe", "ffmpeg.exe", "ffprobe.exe", "deno.exe"] {
        std::fs::copy(fixture.as_path(), bin.join(name)).unwrap();
    }
    let root = dir.path().join("state");
    let svc = Service::new(root.clone(), bin.clone(), dir.path().to_path_buf()).unwrap();
    svc.change(|s| s.add_batch("https://example.com/restored", Options::default()))
        .unwrap();
    let id = svc.snapshot().tasks[0].id.clone();
    svc.shutdown().unwrap();
    drop(svc);
    let svc = Service::new(root.clone(), bin, dir.path().to_path_buf()).unwrap();
    svc.start();
    std::thread::sleep(Duration::from_millis(250));
    assert!(!svc.snapshot().tasks[0].metadata_done);
    std::fs::create_dir(root.join("state.tmp")).unwrap();
    assert!(svc.shutdown().is_err());
    std::fs::remove_dir(root.join("state.tmp")).unwrap();
    svc.action(&id, "resume").unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    while !svc.snapshot().tasks[0].metadata_done && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(svc.snapshot().tasks[0].metadata_done);
    assert_eq!(svc.snapshot().tasks[0].title, "Test");
    svc.shutdown().unwrap();
}

#[test]
fn download_completes_when_optional_preview_fails() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = common::fake_engine(dir.path());
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    for n in ["yt-dlp.exe", "ffmpeg.exe", "ffprobe.exe", "deno.exe"] {
        std::fs::copy(fixture.as_path(), bin.join(n)).unwrap();
    }
    let svc = Service::new(dir.path().join("state"), bin, dir.path().to_path_buf()).unwrap();
    svc.change(|s| {
        s.add_batch(
            "https://example.com/download-without-preview",
            Options::default(),
        )
    })
    .unwrap();
    svc.start();
    let start = Instant::now();
    loop {
        let task = svc.snapshot().tasks.remove(0);
        if task.state == TaskState::Completed && task.metadata_done {
            assert!(task.cover_id.is_none());
            assert!(task.error.is_none());
            assert_eq!(
                std::fs::read(task.final_path.unwrap()).unwrap(),
                b"fixture media"
            );
            break;
        }
        assert_ne!(task.state, TaskState::Failed, "{:?}", task.error);
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "last state: {:?}",
            task.state
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    svc.shutdown().unwrap();
}
