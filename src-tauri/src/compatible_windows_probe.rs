//! Benign compatibility check: one controlled temporary canary and one
//! publisher-authorized CC0 transfer. Never uses personal files or credentials.
use crate::{
    broker_extractor_launch::launch_internet_client,
    broker_sandbox_provision::{RuntimeEntry, Sandbox},
};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsStr,
    fs::{self, File},
    io::{self, Read},
    net::TcpListener,
    os::windows::io::{FromRawHandle, OwnedHandle},
    path::Path,
    process::Command,
    ptr::null_mut,
};
use windows_sys::Win32::System::Pipes::CreatePipe;

fn pipe() -> (OwnedHandle, OwnedHandle) {
    let (mut read, mut write) = (null_mut(), null_mut());
    assert_ne!(
        unsafe { CreatePipe(&mut read, &mut write, null_mut(), 0) },
        0
    );
    unsafe {
        (
            OwnedHandle::from_raw_handle(read),
            OwnedHandle::from_raw_handle(write),
        )
    }
}

fn run(sandbox: &Sandbox, binary: &str, args: &[&OsStr]) -> io::Result<(u32, Vec<u8>)> {
    let parts = sandbox.launch_inputs()?;
    let (child_read, input) = pipe();
    let (output, child_write) = pipe();
    let child = unsafe {
        launch_internet_client(
            parts.sid,
            &parts.runtime.join(binary),
            parts.runtime,
            parts.work,
            args,
            child_read,
            child_write,
        )?
    };
    drop(input);
    let read = std::thread::spawn(move || {
        let mut bytes = vec![];
        File::from(output)
            .take(16_384)
            .read_to_end(&mut bytes)
            .map(|_| bytes)
    });
    let status = child.wait(60_000)?;
    let settled = child.await_job_empty(3_000)?;
    drop(child);
    let output = read
        .join()
        .map_err(|_| io::Error::other("probe reader failed"))??;
    match (status, settled) {
        (Some(code), true) => Ok((code, output)),
        _ => Err(io::Error::other("probe did not finish in its private Job")),
    }
}

fn entry<'a>(path: &'a str, bytes: &'a [u8]) -> RuntimeEntry<'a> {
    RuntimeEntry {
        path,
        bytes,
        length: bytes.len(),
        sha256: Sha256::digest(bytes).into(),
    }
}

#[test]
#[ignore = "explicit Windows compatibility run using independently pinned stock engine and CC0 sample"]
fn internet_client_keeps_private_canary_closed_and_fetches_permitted_sample() {
    let source = std::env::var_os("FLOW_COMPAT_YTDLP_EXE").expect("checked release input");
    let archive = fs::read(Path::new(&source)).unwrap();
    assert_eq!(archive.len(), 23_629_752);
    assert_eq!(
        format!("{:x}", Sha256::digest(&archive)),
        "75159ec1013cffc33a5e18fb7d78ae0d008eff51b4a95db57f963859e4d7ffda"
    );

    let anchor = tempfile::Builder::new()
        .prefix("flow-compat-check-")
        .tempdir()
        .unwrap();
    let root = anchor.path().canonicalize().unwrap();
    let canary = root.join("host-canary.txt");
    fs::write(&canary, b"private synthetic canary").unwrap();
    let local = TcpListener::bind("127.0.0.1:0").unwrap();
    let loopback = local.local_addr().unwrap().to_string();

    let script = root.join("canary.rs");
    let probe = root.join("canary.exe");
    fs::write(
        &script,
        r#"
use std::{io::ErrorKind, net::{SocketAddr, TcpStream}, path::PathBuf, time::Duration};
fn main() {
    let mut args = std::env::args_os().skip(1);
    let canary = PathBuf::from(args.next().unwrap());
    assert_eq!(std::fs::read(canary).unwrap_err().kind(), ErrorKind::PermissionDenied);
    let local: SocketAddr = args.next().unwrap().to_string_lossy().parse().unwrap();
    assert!(TcpStream::connect_timeout(&local, Duration::from_secs(2)).is_err());
    let scratch = PathBuf::from(args.next().unwrap());
    let temp = std::env::temp_dir();
    assert!(temp.starts_with(&scratch));
    assert!(temp.is_dir());
    println!("controlled temporary directory: {}", temp.strip_prefix(&scratch).unwrap().display());
    let mine = scratch.join("controlled.txt");
    std::fs::write(&mine, b"test output").unwrap();
    assert_eq!(std::fs::read(mine).unwrap(), b"test output");
    println!("private file and loopback blocked; own scratch writable");
}
"#,
    )
    .unwrap();
    let compiler = Command::new("rustc.exe")
        .arg("--edition=2021")
        .arg(&script)
        .arg("-o")
        .arg(&probe)
        .output()
        .unwrap();
    assert!(
        compiler.status.success(),
        "rustc could not build canary fixture"
    );
    let probe = fs::read(probe).unwrap();

    let mut sandbox = Sandbox::create(&root).unwrap();
    sandbox
        .stage_and_seal(&[entry("canary.exe", &probe), entry("yt-dlp.exe", &archive)])
        .unwrap();
    sandbox.prepare_appcontainer_temp().unwrap();
    let scratch = sandbox.launch_inputs().unwrap().work.to_path_buf();
    let (status, out) = run(
        &sandbox,
        "canary.exe",
        &[
            canary.as_os_str(),
            OsStr::new(&loopback),
            scratch.as_os_str(),
        ],
    )
    .unwrap();
    eprintln!("canary exit={status}: {}", String::from_utf8_lossy(&out));
    assert_eq!(status, 0);
    let output = scratch.join("sample.webm");
    let (status, log) = run(
        &sandbox,
        "yt-dlp.exe",
        &[
            OsStr::new("--ignore-config"),
            OsStr::new("--no-cache-dir"),
            OsStr::new("--no-playlist"),
            OsStr::new("--socket-timeout"),
            OsStr::new("15"),
            OsStr::new("--retries"),
            OsStr::new("0"),
            OsStr::new("--no-progress"),
            OsStr::new("-o"),
            output.as_os_str(),
            OsStr::new("--"),
            OsStr::new(
                "https://upload.wikimedia.org/wikipedia/commons/c/c9/Sample_Flash_Animation.webm",
            ),
        ],
    )
    .unwrap();
    // Public, fixed, rights-cleared content; output is not delivered as release.
    let bytes = fs::read(&output).ok();
    sandbox.finish().unwrap();
    eprintln!(
        "stock transfer exit={status}: {}",
        String::from_utf8_lossy(&log)
    );
    assert_eq!(status, 0);
    let bytes = bytes.expect("expected a file in the disposable scratch");
    assert_eq!(bytes.len(), 14_384);
    assert_eq!(
        format!("{:x}", Sha256::digest(bytes)),
        "e96efec0c3bf57836b54cbead8d195564ee4e1303a320b343b4fda6642ce5904"
    );
}

#[cfg(feature = "windows-compatible-protection")]
#[test]
#[ignore = "requires verified Windows engines and an authorized public sample"]
fn protected_normal_engine_publishes_and_inspects_real_media() {
    use crate::{
        engine::Engine,
        model::{Options, Snapshot},
    };
    use std::sync::{atomic::AtomicBool, Arc};
    let root = std::env::var_os("FLOW_COMPAT_ENGINE_ROOT").expect("checked release inputs");
    let dest = tempfile::tempdir().unwrap();
    let mut snapshot = Snapshot::new(dest.path().to_path_buf());
    let url = "https://upload.wikimedia.org/wikipedia/commons/c/c9/Sample_Flash_Animation.webm";
    snapshot.add_batch(url, Options::default()).unwrap();
    let engine = Engine::new(root.into());
    let stop = Arc::new(AtomicBool::new(false));
    let stage = engine
        .download(&snapshot.tasks[0], stop.clone(), |event| {
            eprintln!("{event:?}")
        })
        .expect("normal protected engine completes");
    let saved = crate::files::publish(dest.path(), &stage).unwrap();
    let payload = fs::read(&saved).unwrap();
    let sha = format!("{:x}", Sha256::digest(&payload));
    assert_eq!(payload.len(), 14_384);
    assert_eq!(
        sha,
        "e96efec0c3bf57836b54cbead8d195564ee4e1303a320b343b4fda6642ce5904"
    );
    let verified = crate::media::inspect(&engine.root, &saved, stop).unwrap();
    assert!(verified.video_codec.is_some());
    eprintln!(
        "normal protected engine: verified {} bytes, file info and hash {sha}",
        verified.size_bytes
    );
}

#[cfg(feature = "windows-compatible-protection")]
#[test]
#[ignore = "requires verified Windows engines and an authorized public sample"]
fn protected_queue_writes_complete_authorized_mp4() {
    use crate::{
        model::{Options, TaskState},
        service::Service,
    };
    use std::{
        path::PathBuf,
        time::{Duration, Instant},
    };
    let root = std::env::var_os("FLOW_COMPAT_ENGINE_ROOT").expect("checked release inputs");
    let work = tempfile::tempdir().unwrap();
    let dest = work.path().join("a test folder");
    fs::create_dir(&dest).unwrap();
    let flow = Service::new(work.path().join("settings"), root.into(), dest.clone()).unwrap();
    flow.change(|state| {
        state.add_batch(
            "https://media.w3.org/2010/05/sintel/trailer.mp4",
            Options {
                quality: 0,
                format: "mp4".into(),
            },
        )
    })
    .unwrap();
    flow.start();
    let started = Instant::now();
    loop {
        let task = flow.snapshot().tasks.pop().unwrap();
        match task.state {
            TaskState::Completed => {
                let path = PathBuf::from(task.final_path.unwrap());
                let content = fs::read(&path).unwrap();
                assert_eq!(path.parent(), Some(dest.canonicalize().unwrap().as_path()));
                assert_eq!(content.len(), 4_372_373);
                assert_eq!(
                    format!("{:x}", Sha256::digest(&content)),
                    "b670602fa00934ca27c4351bb0efe7ea7a07fae57284e44226025eeed7c51254"
                );
                let info = task
                    .file_info
                    .expect("confined ffprobe should populate media information");
                assert!(info.video_codec.is_some() && info.audio_codec.is_some());
                eprintln!("normal queue complete after {:?}: {} bytes, intact MP4 and audio/video inspection",
                    started.elapsed(), content.len());
                break;
            }
            TaskState::Failed | TaskState::Cancelled => {
                panic!("ordinary queue failed: {:?}", task.error)
            }
            stage => assert!(
                started.elapsed() < Duration::from_secs(180),
                "queue timed out in {stage:?}"
            ),
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}
