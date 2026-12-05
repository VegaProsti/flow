//! Fetch exactly the reviewed upstream Windows release files, without redistribution.
use reqwest::{blocking::Client, header::LOCATION, redirect::Policy, StatusCode};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Read, Write},
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{mpsc, Mutex, TryLockError},
    time::{Duration, Instant},
};
use url::Url;
use windows_sys::Win32::System::{
    SystemInformation::GetSystemDirectoryW, Threading::CREATE_NO_WINDOW,
};

static INSTALL: Mutex<()> = Mutex::new(());
const CDN: &str = "release-assets.githubusercontent.com";

struct Asset {
    filename: &'static str,
    url: &'static str,
    cdn_path: &'static str,
    size: u64,
    sha: &'static str,
}

const ASSETS: [Asset; 3] = [
    Asset {
        filename: "yt-dlp.exe",
        url: "https://github.com/yt-dlp/yt-dlp-nightly-builds/releases/download/2026.11.17.232707/yt-dlp.exe",
        cdn_path: "/github-production-release-asset/606935641/d7a39731-9a45-4077-9703-f80352b37070",
        size: 23_629_752,
        sha: "75159ec1013cffc33a5e18fb7d78ae0d008eff51b4a95db57f963859e4d7ffda",
    },
    Asset {
        filename: "deno.zip",
        url: "https://github.com/denoland/deno/releases/download/v2.9.8/deno-x86_64-pc-windows-msvc.zip",
        cdn_path: "/github-production-release-asset/133442384/4fa0823b-6bb5-4715-b313-b6dccac10630",
        size: 42_917_472,
        sha: "cba84b26e0df5ae7f74fc66b86a95b866872a86292ebd84fa1e959927edd93bf",
    },
    Asset {
        filename: "ffmpeg.7z",
        url: "https://github.com/GyanD/codexffmpeg/releases/download/9.0.1/ffmpeg-9.0.1-essentials_build.7z",
        cdn_path: "/github-production-release-asset/306803927/ef8312ea-c424-4b27-85ab-fb100d85228a",
        size: 34_372_199,
        sha: "49a73bdf0850092a252ac4641d922f3048d63ed113e196cc65ce1e4f7fb33e85",
    },
];

#[derive(Debug)]
pub(crate) enum SetupError {
    Network,
    Integrity,
    Local,
    Busy,
}

fn pinned_redirect(location: &str, asset: &Asset) -> Option<Url> {
    let url = Url::parse(location).ok()?;
    (url.scheme() == "https"
        && url.host_str() == Some(CDN)
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.query().is_some_and(|q| !q.is_empty())
        && url.path() == asset.cdn_path)
        .then_some(url)
}

fn copy_exact(mut input: impl Read, mut output: impl Write, size: u64) -> io::Result<String> {
    let mut hash = Sha256::new();
    let mut count = 0;
    let mut block = [0; 64 * 1024];
    loop {
        let n = input.read(&mut block)?;
        if n == 0 {
            break;
        }
        count += n as u64;
        if count > size {
            return Err(io::Error::other("asset exceeds pinned size"));
        }
        hash.update(&block[..n]);
        output.write_all(&block[..n])?;
    }
    if count != size {
        return Err(io::Error::other("asset size differs from pin"));
    }
    output.flush()?;
    Ok(format!("{:x}", hash.finalize()))
}

fn fetch(client: &Client, asset: &Asset, folder: &Path) -> Result<(), SetupError> {
    let first = client
        .get(asset.url)
        .send()
        .map_err(|_| SetupError::Network)?;
    let response = if first.status() == StatusCode::OK {
        first
    } else if matches!(
        first.status(),
        StatusCode::FOUND | StatusCode::TEMPORARY_REDIRECT
    ) {
        let location = first
            .headers()
            .get(LOCATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| pinned_redirect(v, asset))
            .ok_or(SetupError::Integrity)?;
        client
            .get(location)
            .send()
            .map_err(|_| SetupError::Network)?
    } else {
        return Err(SetupError::Network);
    };
    if response.status() != StatusCode::OK {
        return Err(SetupError::Network);
    }
    if response.content_length().is_some_and(|n| n != asset.size) {
        return Err(SetupError::Integrity);
    }
    let file = File::create_new(folder.join(asset.filename)).map_err(|_| SetupError::Local)?;
    let digest = copy_exact(response, &file, asset.size).map_err(|_| SetupError::Integrity)?;
    if digest != asset.sha {
        return Err(SetupError::Integrity);
    }
    file.sync_all().map_err(|_| SetupError::Local)
}

fn system_tar() -> io::Result<PathBuf> {
    let mut path = vec![0_u16; 32768];
    let len = unsafe { GetSystemDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
    if len == 0 || len >= path.len() {
        return Err(io::Error::last_os_error());
    }
    let binary = PathBuf::from(OsString::from_wide(&path[..len])).join("tar.exe");
    if !binary.is_file() {
        return Err(io::Error::other("Windows tar is not available"));
    }
    Ok(binary)
}

// An already authenticated archive is read by Windows tar. Use stdout only;
// the archive never chooses a target path, symlink, executable or command.
fn extract(
    tar: &Path,
    work: &Path,
    archive: &str,
    member: &str,
    output: &str,
    size: u64,
    sha: &str,
) -> Result<(), SetupError> {
    let file = File::create_new(work.join(output)).map_err(|_| SetupError::Local)?;
    let mut child = Command::new(tar)
        .env_clear()
        .env(
            "SystemRoot",
            tar.parent()
                .and_then(Path::parent)
                .ok_or(SetupError::Local)?,
        )
        .current_dir(work)
        .args(["-xOf", archive, member])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|_| SetupError::Local)?;
    let pipe = child.stdout.take().expect("piped stdout");
    let (tx, rx) = mpsc::sync_channel(1);
    let worker = std::thread::spawn(move || {
        let result = copy_exact(pipe, &file, size).and_then(|digest| {
            file.sync_all()?;
            Ok(digest)
        });
        let _ = tx.send(result);
    });
    let started = Instant::now();
    let result = loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    break Err(SetupError::Integrity);
                }
                break match rx.recv_timeout(Duration::from_secs(2)) {
                    Ok(Ok(actual)) if actual == sha => Ok(()),
                    _ => Err(SetupError::Integrity),
                };
            }
            Ok(None) if started.elapsed() < Duration::from_secs(120) => {
                std::thread::sleep(Duration::from_millis(100));
            }
            _ => break Err(SetupError::Local),
        }
    };
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let _ = worker.join();
    result
}

fn prepare_archives(work: &Path) -> Result<(), SetupError> {
    let tar = system_tar().map_err(|_| SetupError::Local)?;
    // Digests are checked here and again by the existing import/launch path.
    for (archive, path, output, size, sha) in [
        (
            "deno.zip",
            "deno.exe",
            "deno.exe",
            98_081_568,
            "924397800533d3eb0ed0c889b20ad70e18b970d93acd8135bc043f425e528266",
        ),
        (
            "ffmpeg.7z",
            "ffmpeg-9.0.1-essentials_build/bin/ffmpeg.exe",
            "ffmpeg.exe",
            102_856_192,
            "72a489eccd008c2ec2c0a5856c5c75bc3d8bbfa90166c4566865c246445e6aa3",
        ),
        (
            "ffmpeg.7z",
            "ffmpeg-9.0.1-essentials_build/bin/ffprobe.exe",
            "ffprobe.exe",
            102_652_416,
            "19202b23c0043f15ad1b7bce2344f406fd52bd6efd8f995ce02e7392a1cec52f",
        ),
    ] {
        extract(&tar, work, archive, path, output, size, sha)?;
    }
    Ok(())
}

pub(crate) fn install(
    destination: &Path,
    mut progress: impl FnMut(&'static str),
) -> Result<(), SetupError> {
    let _guard = INSTALL.try_lock().map_err(|err| match err {
        TryLockError::WouldBlock => SetupError::Busy,
        _ => SetupError::Local,
    })?;
    if fs::symlink_metadata(destination).is_ok() {
        return Err(SetupError::Local);
    }
    let temp = tempfile::Builder::new()
        .prefix("flow-upstream-verified-")
        .tempdir()
        .map_err(|_| SetupError::Local)?;
    let client = Client::builder()
        .https_only(true)
        .redirect(Policy::none())
        .referer(false)
        .no_proxy()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(180))
        .user_agent("Flow Windows component setup")
        .build()
        .map_err(|_| SetupError::Local)?;
    for (asset, stage) in ASSETS.iter().zip(["yt-dlp", "Deno", "FFmpeg"]) {
        progress(stage);
        fetch(&client, asset, temp.path())?;
    }
    progress("verify");
    prepare_archives(temp.path())?;
    crate::compatible_engine::import_engines(temp.path(), destination)
        .map_err(|_| SetupError::Local)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_pinned_release_redirect_is_accepted() {
        let asset = &ASSETS[0];
        let good = format!("https://{CDN}{}?signed=sample", asset.cdn_path);
        assert!(pinned_redirect(&good, asset).is_some());
        assert!(pinned_redirect(&good, &ASSETS[1]).is_none());
        assert!(pinned_redirect(&good.replace("https:", "http:"), asset).is_none());
        assert!(pinned_redirect(&good.replace(CDN, "example.org"), asset).is_none());
        assert!(pinned_redirect(&format!("{good}#extra"), asset).is_none());
    }
    #[test]
    fn rejects_wrong_size_and_accepts_a_known_digest() {
        let mut dest = Vec::new();
        assert_eq!(
            copy_exact(&b"abc"[..], &mut dest, 3).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(copy_exact(&b"abc"[..], io::sink(), 2).is_err());
        assert!(copy_exact(&b"abc"[..], io::sink(), 4).is_err());
    }
    #[test]
    #[ignore = "downloads the three fixed public upstream release assets"]
    fn smoke_installs_all_upstream_engines() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("Verified Engines");
        install(&folder, |p| eprintln!("setup: {p}")).unwrap();
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 4);
        assert!(matches!(install(&folder, |_| {}), Err(SetupError::Local)));
    }
}
