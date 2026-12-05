use crate::{engine::checked_file, model::*, service::Service};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        Arc,
    },
};
use tauri::{Emitter, Manager, State};
type AppState = Arc<Service>;
static DIALOG_LANGUAGE: AtomicU8 = AtomicU8::new(0);
fn set_native_language(language: &str) {
    DIALOG_LANGUAGE.store(
        match language {
            "ru" => 1,
            "zh-CN" => 2,
            _ => 0,
        },
        Ordering::Relaxed,
    );
}
#[tauri::command]
fn set_dialog_language(language: String) {
    set_native_language(&language);
}
fn dialog_text(ru: &'static str, en: &'static str, zh: &'static str) -> &'static str {
    match DIALOG_LANGUAGE.load(Ordering::Relaxed) {
        1 => ru,
        2 => zh,
        _ => en,
    }
}
fn region_language(region: &str) -> Option<&'static str> {
    if region.len() != 2 || !region.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    Some(match region {
        "CN" => "zh-CN",
        "AM" | "AZ" | "BY" | "KZ" | "KG" | "MD" | "RU" | "TJ" | "TM" | "UA" | "UZ" => "ru",
        _ => "en",
    })
}
#[tauri::command]
fn system_language() -> Option<&'static str> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Globalization::{GetUserDefaultGeoName, GetUserDefaultUILanguage};
        let mut region = [0_u16; 16];
        let count = unsafe { GetUserDefaultGeoName(region.as_mut_ptr(), region.len() as i32) };
        if (2..=region.len() as i32).contains(&count) {
            let end = region
                .iter()
                .position(|&value| value == 0)
                .unwrap_or(count as usize);
            let code = String::from_utf16_lossy(&region[..end]).to_ascii_uppercase();
            if let Some(language) = region_language(&code) {
                return Some(language);
            }
        }
        // A Windows LANGID consists of the low 10-bit primary language and a sublanguage.
        let primary = unsafe { GetUserDefaultUILanguage() } & 0x03ff;
        Some(match primary {
            0x19 | 0x22 | 0x23 | 0x3f => "ru", // Russian, Ukrainian, Belarusian, Kazakh
            _ => "en",
        })
    }
    #[cfg(not(windows))]
    None
}
#[tauri::command]
fn get_state(s: State<AppState>) -> Snapshot {
    s.snapshot()
}
#[tauri::command]
fn engine_ready(s: State<AppState>) -> bool {
    s.engine.ready()
}
#[tauri::command]
fn external_engines_required() -> bool {
    cfg!(all(windows, feature = "windows-external-engines"))
}

#[tauri::command]
async fn install_online_engines(app: tauri::AppHandle, s: State<'_, AppState>) -> AppResult<bool> {
    #[cfg(all(windows, feature = "windows-external-engines"))]
    {
        if s.engine.ready() { return Ok(true); }
        let destination = s.engine.root.clone();
        let result = tauri::async_runtime::spawn_blocking(move || {
            crate::online_setup::install(&destination, |stage| {
                let _ = app.emit("engine-setup-progress", stage);
            })
        })
        .await
        .map_err(|_| dialog_text("Не удалось запустить установку компонентов.", "Component setup could not start.", "无法启动组件安装。"))?;
        result.map(|_| true).map_err(|error| {
            use crate::online_setup::SetupError::*;
            match error {
                Network => dialog_text("Не удалось скачать компоненты. Проверьте подключение и повторите.", "Could not download the components. Check your connection and retry.", "无法下载组件。请检查网络连接后重试。"),
                Integrity => dialog_text("Проверка файлов не прошла. Ничего не установлено.", "File verification failed. Nothing was installed.", "文件验证失败，未安装任何组件。"),
                Local => dialog_text("Не удалось установить компоненты. Проверьте свободное место или подключите файлы вручную.", "Could not install the components. Check your free disk space or select the files manually.", "无法安装组件。请检查可用磁盘空间，或手动选择文件。"),
                Busy => dialog_text("Компоненты уже устанавливаются.", "Component setup is already in progress.", "组件正在安装。"),
            }.to_owned()
        })
    }
    #[cfg(not(all(windows, feature = "windows-external-engines")))]
    {
        let _ = (app, s);
        Ok(false)
    }
}

#[tauri::command]
async fn import_external_engines(s: State<'_, AppState>) -> AppResult<bool> {
    #[cfg(all(windows, feature = "windows-external-engines"))]
    {
        let destination = s.engine.root.clone();
        let err = dialog_text(
            "Компоненты не совпали с проверенными версиями или недоступны.",
            "The files do not match the verified versions or could not be opened.",
            "文件与已验证的版本不符，或无法打开。",
        );
        let exists = dialog_text(
            "Комплект уже установлен. Flow не перезаписывает компоненты.",
            "Components are already present. Flow does not overwrite them.",
            "组件已存在。Flow 不会覆盖它们。",
        );
        let title = dialog_text(
            "Папка с четырьмя проверенными компонентами",
            "Folder containing the four verified components",
            "包含四个已验证组件的文件夹",
        );
        tauri::async_runtime::spawn_blocking(move || {
            let Some(chosen) = rfd::FileDialog::new().set_title(title).pick_folder() else {
                return Ok(false);
            };
            crate::compatible_engine::import_engines(&chosen, &destination).map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    exists
                } else {
                    err
                }
                .to_owned()
            })?;
            Ok(true)
        })
        .await
        .map_err(|e| e.to_string())?
    }
    #[cfg(not(all(windows, feature = "windows-external-engines")))]
    {
        let _ = s;
        Ok(false)
    }
}

#[tauri::command]
fn add_tasks(s: State<AppState>, input: String, options: Options) -> AppResult<BatchResult> {
    s.change(|v| v.add_batch(&input, options))
}
#[tauri::command]
fn task_action(s: State<AppState>, id: String, action: String) -> AppResult<()> {
    s.action(&id, &action)
}
#[tauri::command]
fn update_settings(s: State<AppState>, mut settings: Settings) -> AppResult<()> {
    settings.validate()?;
    s.change(|v| {
        settings.default_options = v.settings.default_options.clone();
        v.settings = settings;
        Ok(())
    })
}
#[tauri::command]
fn set_default_options(s: State<AppState>, options: Options) -> AppResult<()> {
    options.validate()?;
    s.change(|v| {
        v.settings.default_options = options;
        Ok(())
    })
}
#[tauri::command]
fn engine_updates_enabled() -> bool {
    cfg!(feature = "engine-self-update")
}

#[tauri::command]
async fn engine_update(
    s: State<'_, AppState>,
    action: String,
) -> AppResult<crate::updater::UpdateInfo> {
    if !engine_updates_enabled() {
        return Err("Загрузчик обновляется вместе с Flow.".into());
    }
    let svc = s.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = svc.maintenance.try_write().map_err(|_| {
            "Дождитесь завершения загрузок и предпросмотра или приостановите задачи."
        })?;
        match action.as_str() {
            "status" => crate::updater::status(&svc.engine.root),
            "check" => crate::updater::check(&svc.engine.root),
            "install" => crate::updater::install(&svc.engine.root),
            "rollback" => crate::updater::rollback(&svc.engine.root),
            _ => Err("Неизвестное действие обновления.".into()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn storage_info(
    s: State<'_, AppState>,
    clean: bool,
) -> AppResult<crate::storage::StorageInfo> {
    let svc = s.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = svc.maintenance.try_write().map_err(|_| {
            "Дождитесь завершения загрузок и предпросмотра или приостановите задачи."
        })?;
        if clean {
            svc.clean_storage()
        } else {
            let state = svc.state.lock().unwrap();
            crate::storage::inspect(&state, &svc.metadata.cache)
        }
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
fn set_queue_paused(s: State<AppState>, paused: bool) -> AppResult<()> {
    s.change(|v| {
        v.set_queue_paused(paused);
        Ok(())
    })
}
#[tauri::command]
fn clear_history(s: State<AppState>) -> AppResult<()> {
    s.change(|v| {
        v.tasks.retain(|t| t.state != TaskState::Completed);
        Ok(())
    })
}
#[tauri::command]
async fn preview(s: State<'_, AppState>, url: String) -> AppResult<MediaMetadata> {
    let svc = s.inner().clone();
    let mut metadata = svc.metadata.clone();
    metadata.engine.youtube_cookie_file = svc.snapshot().settings.youtube_cookie_file;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = svc.maintenance.read().unwrap();
        metadata.fetch(&url, svc.closing.clone())
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
fn get_cover(s: State<AppState>, id: String) -> AppResult<String> {
    s.metadata.cover(&id)
}
#[tauri::command]
async fn choose_folder() -> AppResult<Option<String>> {
    tauri::async_runtime::spawn_blocking(|| {
        rfd::FileDialog::new()
            .set_title(dialog_text(
                "Папка загрузок",
                "Downloads folder",
                "下载文件夹",
            ))
            .pick_folder()
            .map(|p| p.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| e.to_string())
}
#[tauri::command]
async fn choose_youtube_cookies() -> AppResult<Option<String>> {
    tauri::async_runtime::spawn_blocking(|| {
        let Some(path) = rfd::FileDialog::new()
            .set_title(dialog_text(
                "Cookies YouTube — формат Netscape",
                "YouTube cookies — Netscape format",
                "YouTube Cookie（Netscape 格式）",
            ))
            .add_filter("Cookies", &["txt"])
            .pick_file()
        else {
            return Ok(None);
        };
        crate::youtube::cookie_jar(Some(&path), "https://www.youtube.com/")?;
        Ok(Some(path.to_string_lossy().into_owned()))
    })
    .await
    .map_err(|e| e.to_string())?
}
fn explorer(path: PathBuf, reveal: bool) -> AppResult<()> {
    let path = crate::files::shell_path(&path);
    #[cfg(windows)]
    if reveal {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::{System::Com::*, UI::Shell::*};
        let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let result = std::thread::spawn(move || unsafe {
            let initialized = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
            if initialized < 0 {
                return Err("Не удалось открыть Проводник.".to_string());
            }
            let item = ILCreateFromPathW(path.as_ptr());
            let result = if item.is_null() {
                Err("Файл перемещён или недоступен.".to_string())
            } else {
                let status = SHOpenFolderAndSelectItems(item, 0, std::ptr::null(), 0);
                ILFree(item);
                if status < 0 {
                    Err("Не удалось показать файл в Проводнике.".to_string())
                } else {
                    Ok(())
                }
            };
            CoUninitialize();
            result
        })
        .join()
        .map_err(|_| "Не удалось открыть Проводник.".to_string())?;
        return result;
    }
    let mut cmd = std::process::Command::new("explorer.exe");
    if reveal {
        cmd.arg(format!("/select,{}", path.display()));
    } else {
        cmd.arg(path);
    }
    cmd.spawn()
        .map_err(|_| "Не удалось открыть Проводник.".to_string())?;
    Ok(())
}
#[tauri::command]
fn open_task_file(s: State<AppState>, id: String, reveal: bool) -> AppResult<()> {
    let v = s.snapshot();
    let t = v
        .tasks
        .iter()
        .find(|t| t.id == id && t.state == TaskState::Completed)
        .ok_or("Готовая задача не найдена.")?;
    let path = checked_file(
        &t.folder,
        t.final_path.as_ref().ok_or("Путь файла неизвестен.")?,
    )?;
    if reveal {
        return explorer(path, true);
    }
    // Only media extensions are opened through the Windows file association.
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ![
        "mp4", "mkv", "webm", "mp3", "m4a", "aac", "ogg", "opus", "wav", "flac", "mov", "avi",
        "m4v", "ts",
    ]
    .contains(&ext.as_str())
    {
        return explorer(path, true);
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let p: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let result = unsafe {
            windows_sys::Win32::UI::Shell::ShellExecuteW(
                std::ptr::null_mut(),
                std::ptr::null(),
                p.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            )
        };
        if result as isize <= 32 {
            return Err("Не удалось открыть файл. Выберите приложение в Проводнике.".into());
        }
    }
    Ok(())
}
#[tauri::command]
fn open_download_folder(s: State<AppState>) -> AppResult<()> {
    let path = s.snapshot().settings.folder;
    if !path.is_dir() {
        return Err("Папка недоступна.".into());
    }
    explorer(path, false)
}
// Own the complete close workflow in Rust: a lost WebView must not strand
// the native window waiting for a JavaScript event/IPC response.
fn request_shutdown(app: tauri::AppHandle, service: Arc<Service>, requested: Arc<AtomicBool>) {
    if requested.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        if service
            .snapshot()
            .tasks
            .iter()
            .any(|t| t.state.active() || t.state == TaskState::Queued)
        {
            let leave = dialog_text("Остановить и выйти", "Stop and quit", "停止并退出");
            let stay = dialog_text("Остаться", "Stay", "留在应用中");
            let answer = rfd::MessageDialog::new().set_title("Flow")
                .set_description(dialog_text(
                    "Остановить загрузки и выйти? Незавершённые задачи сохранятся для следующего запуска.",
                    "Stop downloads and quit? Unfinished downloads will be saved for next time.",
                    "停止下载并退出？未完成的任务将在下次启动时保留。",
                ))
                .set_buttons(rfd::MessageButtons::OkCancelCustom(leave.into(), stay.into()))
                .show();
            if answer != rfd::MessageDialogResult::Custom(leave.into())
                && answer != rfd::MessageDialogResult::Ok
            {
                requested.store(false, Ordering::SeqCst);
                return;
            }
        }
        match service.shutdown() {
            Ok(()) => app.exit(0),
            Err(error) => {
                requested.store(false, Ordering::SeqCst);
                rfd::MessageDialog::new()
                    .set_title(dialog_text(
                        "Не удалось завершить Flow",
                        "Could not quit Flow",
                        "无法退出 Flow",
                    ))
                    .set_description(error)
                    .set_level(rfd::MessageLevel::Error)
                    .show();
            }
        }
    });
}
pub fn run() -> AppResult<()> {
    set_native_language(system_language().unwrap_or("en"));
    let root = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or("LOCALAPPDATA недоступна.")?
        .join(if cfg!(all(windows, feature = "windows-compatible-qa")) {
            "Flow Compatibility QA"
        } else {
            "Potok"
        });
    let folder = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .ok_or("Папка пользователя недоступна.")?
        .join("Videos");
    #[cfg(all(windows, feature = "windows-compatible-qa"))]
    let folder = folder.join("Flow Compatibility QA");
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    #[cfg(not(all(windows, feature = "windows-external-engines")))]
    let beside = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .parent()
        .unwrap()
        .join("resources");
    // Release executables must never read bundled engines from the build machine.
    #[cfg(all(
        debug_assertions,
        not(all(windows, feature = "windows-external-engines"))
    ))]
    let engines = if beside.is_dir() {
        beside
    } else {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources")
    };
    #[cfg(all(
        not(debug_assertions),
        not(all(windows, feature = "windows-external-engines"))
    ))]
    let engines = beside;
    #[cfg(all(windows, feature = "windows-external-engines"))]
    let engines = root.join("Verified Engines");
    #[cfg(feature = "test-diagnostics")]
    crate::diagnostics::init(&root);
    let service = Service::new(root, engines, folder)?;
    let close_requested = Arc::new(AtomicBool::new(false));
    tauri::Builder::default()
        .manage(service.clone())
        .setup(move |app| {
            let handle = app.handle().clone();
            service.notifier(Box::new(move |s| {
                let _ = handle.emit("state-changed", s);
            }));
            service.start();
            Ok(())
        })
        .on_window_event(move |window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                request_shutdown(
                    window.app_handle().clone(),
                    window.state::<AppState>().inner().clone(),
                    close_requested.clone(),
                );
            }
        })
        .invoke_handler(tauri::generate_handler![
            system_language,
            set_dialog_language,
            get_state,
            set_default_options,
            engine_update,
            engine_updates_enabled,
            storage_info,
            engine_ready,
            external_engines_required,
            import_external_engines,
            install_online_engines,
            add_tasks,
            task_action,
            update_settings,
            set_queue_paused,
            clear_history,
            preview,
            get_cover,
            choose_folder,
            choose_youtube_cookies,
            open_task_file,
            open_download_folder,
        ])
        .run(tauri::generate_context!())
        .map_err(|e| e.to_string())
}
