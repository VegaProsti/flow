use potok_lib::{engine::Engine, metadata::MetadataService, model::*};
use std::{
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc},
};
#[test]
#[ignore = "downloads a public Blender film trailer from W3C; requires network"]
fn public_video_and_mp3_end_to_end() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let dir = root.join("../test-results/live-download");
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let engine = Engine::new(root.join("resources"));
    let meta = MetadataService {
        engine: engine.clone(),
        cache: dir.join("covers"),
    };
    let url = "https://media.w3.org/2010/05/sintel/trailer.mp4";
    let m = meta.fetch(url, Arc::new(AtomicBool::new(false))).unwrap();
    assert!(!m.title.is_empty());
    for format in ["video", "mp3", "audio"] {
        let mut s = Snapshot::new(dir.clone());
        s.add_batch(
            url,
            Options {
                quality: 480,
                format: format.into(),
            },
        )
        .unwrap();
        let path = engine
            .download(&s.tasks[0], Arc::new(AtomicBool::new(false)), |_| {})
            .unwrap();
        assert!(path.is_file());
        let output = std::process::Command::new(engine.root.join("ffprobe.exe"))
            .args([
                "-v",
                "error",
                "-show_entries",
                "format=duration:stream=codec_type",
                "-of",
                "json",
            ])
            .arg(&path)
            .output()
            .unwrap();
        assert!(output.status.success());
        let v: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(
            v["format"]["duration"]
                .as_str()
                .unwrap()
                .parse::<f64>()
                .unwrap()
                > 10.
        );
        if format == "mp3" {
            assert_eq!(path.extension().unwrap(), "mp3");
            assert_eq!(v["streams"][0]["codec_type"], "audio");
        }
        if format == "audio" {
            assert!(v["streams"]
                .as_array()
                .unwrap()
                .iter()
                .all(|s| s["codec_type"] == "audio"));
        }
        println!("Verified {}: {}", format, path.display());
    }
}
#[test]
#[ignore = "requests public YouTube metadata and image; requires network"]
fn youtube_title_and_cover() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let cache = root.join("../test-results/covers");
    let service = MetadataService {
        engine: Engine::new(root.join("resources")),
        cache,
    };
    let m = service
        .fetch(
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
    assert!(m.title.contains("Big Buck Bunny"));
    let id = m.cover_id.unwrap();
    assert!(service.cover(&id).unwrap().starts_with("data:image/"));
    println!("Metadata and cached cover verified: {}", m.title);
}
