use potok_lib::{model::*, store::Store};

#[test]
fn query_is_identity_and_batch_reports_invalid_lines() {
    let mut s = Snapshot::new(std::env::temp_dir());
    let result = s.add_batch("https://youtube.com/watch?v=a\nhttps://youtube.com/watch?v=b\nhttps://youtube.com/watch?v=a#x\nhttp://127.0.0.1/a", Options::default()).unwrap();
    assert_eq!(result.added.len(), 2);
    assert_eq!(result.errors.len(), 2);
    assert!(s
        .add_batch(
            &vec!["https://example.com"; 101].join("\n"),
            Options::default()
        )
        .is_err());
}

#[test]
fn destination_is_per_task_and_restore_pauses_unfinished() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().join("state"));
    let mut s = Snapshot::new(dir.path().to_path_buf());
    s.add_batch("https://example.com/v", Options::default())
        .unwrap();
    s.settings.folder = dir.path().join("different");
    assert_eq!(s.tasks[0].folder, dir.path());
    store.save(&s).unwrap();
    let restored = store.load(dir.path().to_path_buf()).unwrap();
    assert_eq!(restored.tasks[0].state, TaskState::Paused);
}

#[test]
fn corrupt_primary_uses_backup_and_write_failure_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().join("state"));
    let s = Snapshot::new(dir.path().to_path_buf());
    store.save(&s).unwrap();
    store.save(&s).unwrap();
    std::fs::write(dir.path().join("state/state.json"), "broken").unwrap();
    assert!(store
        .load(dir.path().to_path_buf())
        .unwrap()
        .notice
        .is_some());
    std::fs::write(dir.path().join("file"), "x").unwrap();
    assert!(Store::new(dir.path().join("file")).save(&s).is_err());
}

#[test]
fn limit_and_actions_are_validated() {
    let mut s = Snapshot::new(std::env::temp_dir());
    s.add_batch(
        "https://example.com/a\nhttps://example.com/b\nhttps://example.com/c",
        Options::default(),
    )
    .unwrap();
    assert_eq!(s.ready_ids().len(), 2);
    let id = s.tasks[0].id.clone();
    s.action(&id, "pause").unwrap();
    assert_eq!(s.tasks[0].state, TaskState::Paused);
    s.action(&id, "resume").unwrap();
    assert_eq!(s.tasks[0].state, TaskState::Queued);
    s.action(&id, "cancel").unwrap();
    s.action(&id, "retry").unwrap();
    assert_eq!(s.tasks[0].state, TaskState::Queued);
    assert!(validate_url("http://[::ffff:127.0.0.1]/").is_err());
    assert!(validate_url("https://user:pass@example.com").is_err());
}

#[test]
fn missing_primary_recovers_backup_instead_of_starting_empty() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().join("state"));
    let mut state = Snapshot::new(dir.path().to_path_buf());
    state
        .add_batch("https://example.com/saved", Options::default())
        .unwrap();
    store.save(&state).unwrap();
    store.save(&state).unwrap();
    std::fs::remove_file(store.root.join("state.json")).unwrap();
    let recovered = store.load(dir.path().to_path_buf()).unwrap();
    assert_eq!(recovered.tasks[0].id, state.tasks[0].id);
    assert!(recovered.notice.is_some());
    std::fs::write(store.root.join("state.backup.json"), "broken").unwrap();
    assert!(store.load(dir.path().to_path_buf()).is_err());
}

#[test]
fn redownload_uses_current_settings_without_changing_original() {
    let mut state = Snapshot::new(std::env::temp_dir());
    state
        .add_batch("https://example.com/saved", Options::default())
        .unwrap();
    state.tasks[0].state = TaskState::Completed;
    state.tasks[0].created = 1;
    let original = state.tasks[0].clone();
    state.settings.folder = std::env::temp_dir().join("new-folder");
    state.settings.naming = "date".into();
    state.settings.rate_kib = 512;
    state.action(&original.id, "redownload").unwrap();
    let new = &state.tasks[1];
    assert_eq!(new.folder, state.settings.folder);
    assert_eq!(new.naming, "date");
    assert_eq!(new.rate_kib, 512);
    assert!(new.created > original.created);
    assert_ne!(new.id, original.id);
    assert_eq!(state.tasks[0].folder, original.folder);
}

#[test]
fn repeat_actions_cannot_duplicate_an_unfinished_task() {
    let mut state = Snapshot::new(std::env::temp_dir());
    state
        .add_batch("https://example.com/video", Options::default())
        .unwrap();
    let id = state.tasks[0].id.clone();
    state.tasks[0].state = TaskState::Completed;
    state.action(&id, "redownload").unwrap();
    assert!(state.action(&id, "redownload").is_err());
    state.tasks[0].state = TaskState::Cancelled;
    assert!(state.action(&id, "retry").is_err());
    assert_eq!(state.tasks.len(), 2);
}

#[test]
fn restored_idle_queue_runs_and_purposeful_pause_is_preserved() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().to_path_buf();
    let store = Store::new(folder.join("state"));
    let mut snapshot = Snapshot::new(folder.clone());
    snapshot
        .add_batch("https://example.com/complete", Options::default())
        .unwrap();
    snapshot.tasks[0].state = TaskState::Completed;
    store.save(&snapshot).unwrap();
    let mut restored = store.load(folder.clone()).unwrap();
    assert!(!restored.queue_paused);
    let next = restored
        .add_batch("https://example.com/next", Options::default())
        .unwrap();
    assert_eq!(restored.ready_ids(), next.added);

    snapshot.set_queue_paused(true);
    store.save(&snapshot).unwrap();
    assert!(store.load(folder.clone()).unwrap().queue_paused);
    snapshot.set_queue_paused(false);
    store.save(&snapshot).unwrap();
    assert!(!store.load(folder.clone()).unwrap().queue_paused);

    // Prior releases could set the queue flag on exit even with no pending work.
    snapshot.queue_paused = true;
    std::fs::write(
        store.root.join("state.json"),
        serde_json::to_vec(&snapshot).unwrap(),
    )
    .unwrap();
    assert!(!store.load(folder).unwrap().queue_paused);
}

#[test]
fn invalid_local_task_id_uses_valid_backup() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().to_path_buf();
    let store = Store::new(folder.join("state"));
    let mut snapshot = Snapshot::new(folder.clone());
    let id = snapshot
        .add_batch("https://example.com/valid", Options::default())
        .unwrap()
        .added
        .remove(0);
    store.save(&snapshot).unwrap();
    store.save(&snapshot).unwrap();
    snapshot.tasks[0].id = "invalid".into();
    std::fs::write(
        store.root.join("state.json"),
        serde_json::to_vec(&snapshot).unwrap(),
    )
    .unwrap();
    let recovered = store.load(folder).unwrap();
    assert_eq!(recovered.tasks[0].id, id);
    assert!(recovered.notice.is_some());
}
