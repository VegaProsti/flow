use potok_lib::{
    engine::{download_args, parse_event, Engine, EngineEvent},
    model::*,
    process,
};
use std::{
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc},
    time::Duration,
};
#[test]
#[ignore = "requires bundled FFmpeg and yt-dlp; no network"]
fn progressive_video_becomes_audio_only() {
    let engines = Engine::new(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"));
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.mp4");
    let result = std::process::Command::new(engines.root.join("ffmpeg.exe"))
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=160x90:r=10",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=44100",
            "-t",
            "1",
            "-c:v",
            "mpeg4",
            "-c:a",
            "aac",
        ])
        .arg(&source)
        .status()
        .unwrap();
    assert!(result.success());
    for format in ["audio", "mp3", "m4a"] {
        let mut state = Snapshot::new(dir.path().to_path_buf());
        state
            .add_batch(
                "https://example.com/test",
                Options {
                    format: format.into(),
                    quality: 0,
                },
            )
            .unwrap();
        let mut args = download_args(&state.tasks[0]).unwrap();
        args.truncate(args.len() - 2);
        // The offline fixture uses file://, which has no browser HTTP transport.
        let transport = args.iter().position(|a| a == "--extractor-args").unwrap();
        args.drain(transport..transport + 2);
        args.extend([
            "--enable-file-urls".into(),
            "--".into(),
            url::Url::from_file_path(&source).unwrap().to_string(),
        ]);
        let mut path = None;
        process::run(
            "test",
            &engines.root.join("yt-dlp.exe"),
            &engines.args(args),
            Arc::new(AtomicBool::new(false)),
            Duration::from_secs(30),
            |l| {
                eprintln!("{l}");
                if let Some(EngineEvent::File(p)) = parse_event(l) {
                    path = Some(p);
                }
            },
        )
        .unwrap();
        let path = path.unwrap();
        let probe = std::process::Command::new(engines.root.join("ffprobe.exe"))
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_type",
                "-of",
                "json",
            ])
            .arg(&path)
            .output()
            .unwrap();
        assert!(probe.status.success());
        let v: serde_json::Value = serde_json::from_slice(&probe.stdout).unwrap();
        assert_eq!(v["streams"].as_array().unwrap().len(), 1);
        assert_eq!(v["streams"][0]["codec_type"], "audio");
        println!(
            "Verified {format}: {}",
            path.file_name().unwrap().to_string_lossy()
        );
    }
}
