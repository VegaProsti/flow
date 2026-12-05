use potok_lib::{
    engine::download_args,
    media::parse_probe,
    metadata::parse_metadata,
    model::{FileInfo, MediaMetadata, Options, Snapshot, TaskState},
    store::Store,
};
use serde_json::{json, Value};

#[test]
fn old_state_and_metadata_load_with_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = Snapshot::new(dir.path().to_path_buf());
    state
        .add_batch("https://example.com/video", Options::default())
        .unwrap();
    let mut legacy = serde_json::to_value(&state).unwrap();
    legacy["settings"]["reduce_motion"] = serde_json::Value::Bool(true);
    legacy["settings"]["reduce_transparency"] = serde_json::Value::Bool(true);
    legacy["settings"]
        .as_object_mut()
        .unwrap()
        .remove("default_options");
    legacy["tasks"][0]
        .as_object_mut()
        .unwrap()
        .remove("file_info");
    let store = Store::new(dir.path().join("state"));
    std::fs::create_dir_all(&store.root).unwrap();
    std::fs::write(
        store.root.join("state.json"),
        serde_json::to_vec(&legacy).unwrap(),
    )
    .unwrap();
    let restored = store.load(dir.path().to_path_buf()).unwrap();
    assert_eq!(restored.settings.default_options, Options::default());
    assert!(restored.tasks[0].file_info.is_none());
    assert_eq!(restored.tasks[0].id, state.tasks[0].id);
    let metadata: MediaMetadata = serde_json::from_value(json!({
        "title": "Old video", "source": "example.com", "duration": null, "cover_id": null
    }))
    .unwrap();
    assert!(metadata.formats.is_empty());
}

#[test]
fn saved_defaults_allow_source_heights_and_keep_mp4_selector() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = Snapshot::new(dir.path().to_path_buf());
    state.settings.default_options = Options {
        quality: 1440,
        format: "mp4".into(),
    };
    state.settings.validate().unwrap();
    let store = Store::new(dir.path().join("state"));
    store.save(&state).unwrap();
    assert_eq!(
        store
            .load(dir.path().to_path_buf())
            .unwrap()
            .settings
            .default_options,
        state.settings.default_options
    );
    state
        .add_batch(
            "https://example.com/video",
            state.settings.default_options.clone(),
        )
        .unwrap();
    let args = download_args(&state.tasks[0]).unwrap();
    let selector = &args[args.iter().position(|arg| arg == "-f").unwrap() + 1];
    assert_eq!(
        selector,
        "bv*[ext=mp4][height<=?1440]+ba[ext=m4a]/b[ext=mp4][height<=?1440]"
    );
    for quality in [0, 1, 1440, 8640] {
        Options {
            quality,
            format: "video".into(),
        }
        .validate()
        .unwrap();
    }
    state.settings.default_options.quality = 8641;
    assert!(state.settings.validate().is_err());
    state.settings.default_options = Options {
        quality: 1080,
        format: "invalid".into(),
    };
    assert!(state.settings.validate().is_err());
}

#[test]
fn redownload_resets_only_new_file_details() {
    let mut state = Snapshot::new(std::env::temp_dir());
    state
        .add_batch("https://example.com/video", Options::default())
        .unwrap();
    assert!(state.tasks[0].file_info.is_none());
    state.tasks[0].state = TaskState::Completed;
    state.tasks[0].file_info = Some(FileInfo {
        size_bytes: 10,
        container: "mp4".into(),
        width: Some(1920),
        height: Some(1080),
        video_codec: Some("av1".into()),
        audio_codec: Some("aac".into()),
    });
    let id = state.tasks[0].id.clone();
    state.action(&id, "redownload").unwrap();
    assert!(state.tasks[0].file_info.is_some());
    assert!(state.tasks[1].file_info.is_none());
}

#[test]
fn format_sizes_keep_video_only_distinct_from_progressive() {
    let metadata = parse_metadata(&json!({"formats": [
        {"height": 1080, "ext": "mp4", "vcodec": "av1", "acodec": "none", "filesize_approx": 900.4},
        {"height": 1080, "ext": "mp4", "vcodec": "h264", "acodec": "none", "filesize": 800},
        {"height": 1080, "ext": "mp4", "vcodec": "h264", "acodec": "aac", "filesize": 1200},
        {"height": 1440, "ext": "webm", "vcodec": "vp9", "acodec": "none", "filesize_approx": 1600.7},
        {"height": 2160, "ext": "webm", "vcodec": "av1", "acodec": "none"},
        {"height": 720, "ext": "mp4", "vcodec": "h264"}
    ]}).to_string(), "https://example.com/video").unwrap();
    assert_eq!(metadata.formats.len(), 5);
    let video = metadata
        .formats
        .iter()
        .find(|f| f.height == 1080 && f.video_only)
        .unwrap();
    assert_eq!(video.size_bytes, Some(800));
    assert!(!video.approximate);
    let progressive = metadata
        .formats
        .iter()
        .find(|f| f.height == 1080 && !f.video_only)
        .unwrap();
    assert_eq!(progressive.size_bytes, Some(1200));
    let estimate = metadata.formats.iter().find(|f| f.height == 1440).unwrap();
    assert_eq!(estimate.size_bytes, Some(1601));
    assert!(estimate.approximate);
    let missing = metadata.formats.iter().find(|f| f.height == 2160).unwrap();
    assert!(missing.size_bytes.is_none());
    assert!(!missing.approximate);
    assert_eq!(
        serde_json::to_value(missing).unwrap()["size_bytes"],
        Value::Null
    );
    assert!(
        metadata
            .formats
            .iter()
            .find(|f| f.height == 720)
            .unwrap()
            .video_only
    );
}

#[test]
fn format_summaries_skip_nonvideo_and_drm_and_limit_output() {
    let invalid = json!({"formats": [
        {"height": 1080, "ext": "mp4", "vcodec": "h264", "has_drm": true},
        {"height": 1080, "ext": "mp4", "vcodec": "h264", "has_drm": "maybe"},
        {"height": 90, "ext": "mhtml", "vcodec": "images", "protocol": "mhtml"},
        {"height": 90, "ext": "jpg", "vcodec": "mjpeg"},
        {"height": 720, "ext": "m4a", "vcodec": "none", "acodec": "aac"},
        {"ext": "m4a", "vcodec": "none", "acodec": "aac"},
        {"height": 0, "ext": "mp4", "vcodec": "h264"},
        {"height": 9000, "ext": "mp4", "vcodec": "h264"}
    ]});
    assert!(
        parse_metadata(&invalid.to_string(), "https://example.com/video")
            .unwrap()
            .formats
            .is_empty()
    );
    let formats: Vec<Value> = (1..=200)
        .map(|height| {
            json!({
                "height": height, "ext": "mp4", "vcodec": "h264", "acodec": "aac", "has_drm": false
            })
        })
        .collect();
    assert_eq!(
        parse_metadata(
            &json!({"formats": formats}).to_string(),
            "https://example.com/video"
        )
        .unwrap()
        .formats
        .len(),
        64
    );
}

#[test]
fn probe_uses_actual_stream_codecs_dimensions_and_file_bytes() {
    let info = parse_probe(
        &json!({
            "format": {"format_name": "mov,mp4,m4a,3gp,3g2,mj2", "size": "999999"},
            "streams": [
                {"codec_type": "video", "codec_name": "av1", "width": 2560, "height": 1440},
                {"codec_type": "audio", "codec_name": "opus"}
            ]
        })
        .to_string(),
        4321,
    )
    .unwrap();
    assert_eq!(info.size_bytes, 4321);
    assert_eq!(info.width, Some(2560));
    assert_eq!(info.height, Some(1440));
    assert_eq!(info.video_codec.as_deref(), Some("av1"));
    assert_eq!(info.audio_codec.as_deref(), Some("opus"));
    assert_eq!(info.container, "mov,mp4,m4a,3gp,3g2,mj2");
}

#[test]
fn audio_cover_is_not_reported_as_video_and_bad_probe_is_rejected() {
    let info = parse_probe(
        &json!({
            "format": {"format_name": "mp3"},
            "streams": [
                {"codec_type": "video", "codec_name": "mjpeg", "width": 600, "height": 600,
                    "disposition": {"attached_pic": 1}},
                {"codec_type": "audio", "codec_name": "mp3"}
            ]
        })
        .to_string(),
        200,
    )
    .unwrap();
    assert_eq!(info.container, "mp3");
    assert_eq!(info.width, None);
    assert_eq!(info.height, None);
    assert_eq!(info.video_codec, None);
    assert_eq!(info.audio_codec.as_deref(), Some("mp3"));
    assert!(parse_probe("not json", 0).is_err());
    assert!(parse_probe(r#"{"format":{"format_name":"mp4"},"streams":[]}"#, 0).is_err());
    assert!(parse_probe(&" ".repeat(512 * 1024 + 1), 0).is_err());
}
