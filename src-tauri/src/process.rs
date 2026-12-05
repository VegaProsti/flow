use crate::{diagnostics, model::AppResult};
use serde_json::json;
use std::collections::BTreeSet;
use std::{
    io::{BufRead, BufReader, Read},
    path::Path,
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};

#[cfg(windows)]
struct Job(windows_sys::Win32::Foundation::HANDLE);
#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}
#[cfg(windows)]
fn contain(child: &mut std::process::Child) -> AppResult<Job> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::JobObjects::*;
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtResumeProcess(handle: windows_sys::Win32::Foundation::HANDLE) -> i32;
    }
    unsafe {
        let job = Job(CreateJobObjectW(std::ptr::null(), std::ptr::null()));
        if job.0.is_null() {
            let _ = child.kill();
            return Err("Не удалось создать контейнер процесса.".into());
        }
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            &limits as *const _ as _,
            std::mem::size_of_val(&limits) as u32,
        ) == 0
            || AssignProcessToJobObject(job.0, child.as_raw_handle()) == 0
            || NtResumeProcess(child.as_raw_handle()) < 0
        {
            let _ = child.kill();
            return Err("Не удалось безопасно запустить движок.".into());
        }
        Ok(job)
    }
}
pub fn run(
    stage: &'static str,
    exe: &Path,
    args: &[String],
    stop: Arc<AtomicBool>,
    timeout: Duration,
    mut on_line: impl FnMut(&str),
) -> AppResult<()> {
    if stop.load(Ordering::SeqCst) {
        return Err("Остановлено.".into());
    }
    let id = diagnostics::enabled().then(uuid::Uuid::new_v4);
    let elapsed = Instant::now();
    if let Some(id) = id {
        diagnostics::event(
            "stage_started",
            json!({
                "id": id, "stage": stage, "timeout_ms": timeout.as_millis() as u64
            }),
        );
    }
    let failure = |outcome: &str, code: Option<i32>| {
        if let Some(id) = id {
            diagnostics::event(
                "stage_finished",
                json!({
                    "id": id, "stage": stage, "outcome": outcome,
                    "elapsed_ms": elapsed.elapsed().as_millis() as u64, "os_code": code
                }),
            );
        }
    };
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000 | 0x00000004);
    }
    let mut child = cmd.spawn().map_err(|e| {
        failure("spawn_failed", e.raw_os_error());
        "Движок не найден или не запускается. Проверьте комплект приложения.".to_string()
    })?;
    #[cfg(windows)]
    let job = contain(&mut child).map_err(|e| {
        failure("containment_failed", None);
        e
    })?;
    let (tx, rx) = mpsc::sync_channel::<(bool, String)>(128);
    let reader = |stream: Box<dyn Read + Send>, tx: mpsc::SyncSender<(bool, String)>, stderr| {
        std::thread::spawn(move || {
            let mut r = BufReader::new(stream);
            loop {
                let mut line = Vec::new();
                match r
                    .by_ref()
                    .take(8 * 1024 * 1024)
                    .read_until(b'\n', &mut line)
                {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if line.len() >= 8 * 1024 * 1024 {
                            break;
                        }
                        if tx
                            .send((
                                stderr,
                                String::from_utf8_lossy(&line).trim_end().to_string(),
                            ))
                            .is_err()
                        {
                            break;
                        }
                    }
                }
            }
        })
    };
    let a = reader(Box::new(child.stdout.take().unwrap()), tx.clone(), false);
    let b = reader(Box::new(child.stderr.take().unwrap()), tx, true);
    let (mut stdout_lines, mut stderr_lines) = (0_u64, 0_u64);
    let mut categories = BTreeSet::new();
    let mut handle_line = |(stderr, line): (bool, String)| {
        if id.is_some() {
            if stderr {
                stderr_lines += 1;
                if let Some(category) = diagnostics::category(&line) {
                    categories.insert(category);
                }
            } else {
                stdout_lines += 1;
            }
        }
        on_line(&line);
    };
    let start = Instant::now();
    let mut error = None;
    let mut outcome = "exited";
    let mut os_code = None;
    let mut status = None;
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(line) => handle_line(line),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                std::thread::sleep(Duration::from_millis(10))
            }
            Err(_) => {}
        }
        if stop.load(Ordering::SeqCst) {
            outcome = "cancelled";
            error = Some("Остановлено.".to_string());
            break;
        }
        if start.elapsed() > timeout {
            outcome = "timeout";
            error = Some("Источник не ответил вовремя. Попробуйте повторить.".to_string());
            break;
        }
        match child.try_wait() {
            Ok(Some(s)) => {
                status = Some(s);
                break;
            }
            Ok(None) => {}
            Err(e) => {
                outcome = "wait_failed";
                os_code = e.raw_os_error();
                error = Some(e.to_string());
                break;
            }
        }
    }
    #[cfg(windows)]
    drop(job);
    if status.is_none() {
        let _ = child.kill();
        status = child.wait().ok();
    }
    // Drain before joining: bounded pipe readers must never block shutdown.
    while let Ok(line) = rx.recv_timeout(Duration::from_millis(100)) {
        handle_line(line);
    }
    drop(rx);
    let _ = a.join();
    let _ = b.join();
    if outcome == "exited" {
        outcome = if status.is_some_and(|s| s.success()) {
            "success"
        } else {
            "nonzero_exit"
        };
    }
    if let Some(id) = id {
        diagnostics::event(
            "stage_finished",
            json!({
                "id": id, "stage": stage, "outcome": outcome,
                "elapsed_ms": elapsed.elapsed().as_millis() as u64,
                "exit_code": status.and_then(|s| s.code()), "os_code": os_code,
                "stdout_lines": stdout_lines, "stderr_lines": stderr_lines,
                "engine_categories": categories
            }),
        );
    }
    if let Some(e) = error {
        return Err(e);
    }
    if !status.is_some_and(|s| s.success()) {
        return Err("Не удалось скачать. Проверьте доступность ссылки и повторите.".into());
    }
    Ok(())
}
