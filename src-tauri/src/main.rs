#![cfg_attr(not(test), windows_subsystem = "windows")]

mod external;
mod file_editor;
mod single_instance;
mod titlebar;
mod webview2;

use file_editor::{
    FileEditorController, FileEditorRequest, EVENT_CLOSE_REQUESTED, EVENT_OPEN_CONTEXT,
    FILE_EDITOR_LABEL,
};
use forkline_backend::desktop_store::{
    self, DataDirs, RecentRepository, WindowBounds, WindowState, DEFAULT_ZOOM_FACTOR,
};
use forkline_backend::draft::RendererDraftStore;
use forkline_backend::updater::{InstallActionResult, InstallerUpdateState, UpdateManager};
use forkline_repo_reader::Desktop;
use serde_json::{json, Value};
use single_instance::{AcquireOutcome, PendingRepository, SingleInstanceGuard};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tauri::{Emitter, EventTarget, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use titlebar::TitleBarTheme;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, MessageBoxW, SetForegroundWindow, ShowWindow, MB_ICONERROR, SW_RESTORE,
};

const ORIGIN: &str = "http://tauri.localhost";
const MAIN_LABEL: &str = "main";
const WINDOW_CLASS: &str = "Forkline.Desktop.Main";
const EVENT_OPEN_REPOSITORY: &str = "forkline:open-repository";
const EVENT_INSTALLER_UPDATE_STATE: &str = "forkline:installer-update:state";
const WINDOW_STATE_SAVE_DELAY: Duration = Duration::from_millis(250);

struct DesktopRuntime {
    data_dirs: DataDirs,
    bridge_script: String,
    zoom_factor: Mutex<f64>,
    titlebar_theme: Mutex<TitleBarTheme>,
    draft_store: RendererDraftStore,
    file_editor: FileEditorController,
    pending_repo: PendingRepository,
    repo_listener_ready: AtomicBool,
    updater: Arc<UpdateManager>,
    window_tracker: Mutex<Option<Arc<WindowStateTracker>>>,
}

impl DesktopRuntime {
    fn new(data_dirs: DataDirs, bridge_script: String, updater: Arc<UpdateManager>) -> Self {
        let initial_zoom = desktop_store::read_zoom_factor(&data_dirs.zoom_path());
        Self {
            data_dirs,
            bridge_script,
            zoom_factor: Mutex::new(initial_zoom),
            titlebar_theme: Mutex::new(TitleBarTheme::default()),
            draft_store: RendererDraftStore::default(),
            file_editor: FileEditorController::new(),
            pending_repo: PendingRepository::new(),
            repo_listener_ready: AtomicBool::new(false),
            updater,
            window_tracker: Mutex::new(None),
        }
    }

    fn set_window_tracker(&self, tracker: Arc<WindowStateTracker>) {
        let mut slot = self
            .window_tracker
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *slot = Some(tracker);
    }

    fn flush_window_state(&self, window: &tauri::WebviewWindow) {
        let tracker = self
            .window_tracker
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(tracker) = tracker {
            tracker.flush_now(window);
        }
    }

    fn current_zoom(&self) -> f64 {
        *self.zoom_factor.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set_zoom(&self, app: &tauri::AppHandle, value: f64) -> f64 {
        let applied = desktop_store::write_zoom_factor(&self.data_dirs.zoom_path(), value)
            .unwrap_or_else(|_| desktop_store::normalize_zoom_factor(value));
        {
            let mut slot = self.zoom_factor.lock().unwrap_or_else(|e| e.into_inner());
            *slot = applied;
        }
        for label in [MAIN_LABEL, FILE_EDITOR_LABEL] {
            if let Some(win) = app.get_webview_window(label) {
                let _ = win.set_zoom(applied);
            }
        }
        applied
    }

    fn current_titlebar_theme(&self) -> TitleBarTheme {
        *self
            .titlebar_theme
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    fn set_titlebar_theme(&self, theme: TitleBarTheme) {
        let mut slot = self
            .titlebar_theme
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *slot = theme;
    }
}

struct DebounceState {
    deadline: Option<Instant>,
    stop: bool,
}

struct WindowStateTracker {
    path: std::path::PathBuf,
    current: Arc<Mutex<WindowState>>,
    debounce: Arc<(Mutex<DebounceState>, Condvar)>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl WindowStateTracker {
    fn new(path: std::path::PathBuf, initial: WindowState) -> Arc<Self> {
        let current = Arc::new(Mutex::new(initial));
        let debounce = Arc::new((
            Mutex::new(DebounceState {
                deadline: None,
                stop: false,
            }),
            Condvar::new(),
        ));
        let worker_path = path.clone();
        let worker_current = Arc::clone(&current);
        let worker_debounce = Arc::clone(&debounce);

        let handle = std::thread::spawn(move || {
            let (lock, cvar) = &*worker_debounce;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if guard.stop {
                    break;
                }
                let Some(deadline) = guard.deadline else {
                    guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
                    continue;
                };
                let now = Instant::now();
                if now < deadline {
                    let wait = deadline.saturating_duration_since(now);
                    let (next, _) = cvar
                        .wait_timeout(guard, wait)
                        .unwrap_or_else(|e| e.into_inner());
                    guard = next;
                    continue;
                }
                guard.deadline = None;
                let snapshot = *worker_current.lock().unwrap_or_else(|e| e.into_inner());
                drop(guard);
                let _ = desktop_store::write_window_state(&worker_path, snapshot);
                guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            }
        });

        Arc::new(Self {
            path,
            current,
            debounce,
            worker: Mutex::new(Some(handle)),
        })
    }

    fn capture(&self, window: &tauri::WebviewWindow) {
        let minimized = window.is_minimized().unwrap_or(false);
        let maximized = window.is_maximized().unwrap_or(false);
        let mut slot = self.current.lock().unwrap_or_else(|e| e.into_inner());
        if minimized {
            return;
        }
        slot.is_maximized = maximized;
        if !maximized {
            let scale = window.scale_factor().unwrap_or(1.0);
            let safe_scale = if scale.is_finite() && scale > 0.0 {
                scale
            } else {
                1.0
            };
            if let (Ok(pos), Ok(size)) = (window.outer_position(), window.inner_size()) {
                let width = (f64::from(size.width) / safe_scale).round() as i32;
                let height = (f64::from(size.height) / safe_scale).round() as i32;
                if width > 0 && height > 0 {
                    slot.bounds = Some(WindowBounds {
                        x: (f64::from(pos.x) / safe_scale).round() as i32,
                        y: (f64::from(pos.y) / safe_scale).round() as i32,
                        width,
                        height,
                    });
                }
            }
        }
    }

    fn schedule_save(&self, window: &tauri::WebviewWindow) {
        self.capture(window);
        let (lock, cvar) = &*self.debounce;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        if !state.stop {
            state.deadline = Some(Instant::now() + WINDOW_STATE_SAVE_DELAY);
            cvar.notify_one();
        }
    }

    fn flush_now(&self, window: &tauri::WebviewWindow) {
        self.capture(window);
        let (lock, _) = &*self.debounce;
        {
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            state.deadline = None;
        }
        let snapshot = *self.current.lock().unwrap_or_else(|e| e.into_inner());
        let _ = desktop_store::write_window_state(&self.path, snapshot);
    }

    fn shutdown(&self) {
        let (lock, cvar) = &*self.debounce;
        {
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            state.deadline = None;
            state.stop = true;
            cvar.notify_one();
        }
        let handle = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(h) = handle {
            let _ = h.join();
        }
    }
}

fn verify_origin(window: &tauri::WebviewWindow, allowed: &[&str]) -> Result<(), String> {
    if !allowed.contains(&window.label())
        || window
            .url()
            .map_err(|e| e.to_string())?
            .origin()
            .ascii_serialization()
            != ORIGIN
    {
        return Err("请求来源不合法".into());
    }
    Ok(())
}

fn activate_existing_window_fallback() -> bool {
    let class: Vec<u16> = WINDOW_CLASS.encode_utf16().chain([0]).collect();
    unsafe {
        let window = FindWindowW(class.as_ptr(), std::ptr::null());
        if window.is_null() {
            return false;
        }
        if IsIconic(window) != 0 {
            ShowWindow(window, SW_RESTORE);
        }
        SetForegroundWindow(window);
    }
    true
}

fn focus_window(window: &tauri::WebviewWindow) {
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
    if let Ok(hwnd) = window.hwnd() {
        unsafe {
            if IsIconic(hwnd.0) != 0 {
                ShowWindow(hwnd.0, SW_RESTORE);
            }
            SetForegroundWindow(hwnd.0);
        }
    }
}

fn monitor_work_areas(app: &tauri::App) -> Vec<WindowBounds> {
    let Ok(monitors) = app.available_monitors() else {
        return Vec::new();
    };
    monitors
        .into_iter()
        .map(|monitor| {
            let scale = monitor.scale_factor();
            let safe_scale = if scale.is_finite() && scale > 0.0 {
                scale
            } else {
                1.0
            };
            let area = monitor.work_area();
            WindowBounds {
                x: (f64::from(area.position.x) / safe_scale).round() as i32,
                y: (f64::from(area.position.y) / safe_scale).round() as i32,
                width: (f64::from(area.size.width) / safe_scale).round() as i32,
                height: (f64::from(area.size.height) / safe_scale).round() as i32,
            }
        })
        .collect()
}

// ---------- Repository & External URL Commands ----------

#[tauri::command]
async fn repository_request(
    window: tauri::WebviewWindow,
    desktop: tauri::State<'_, Arc<Desktop>>,
    request: Value,
) -> Result<Value, String> {
    verify_origin(&window, &[MAIN_LABEL, FILE_EDITOR_LABEL])?;
    let backend = Arc::clone(&desktop);
    tauri::async_runtime::spawn_blocking(move || backend.request(request))
        .await
        .map_err(|err| err.to_string())
}

#[tauri::command]
fn open_external_url(window: tauri::WebviewWindow, url: String) -> Result<(), String> {
    verify_origin(&window, &[MAIN_LABEL, FILE_EDITOR_LABEL])?;
    external::open_external_url(&url, ORIGIN)
}

// ---------- Batch 1 Desktop Bridge Commands ----------

#[tauri::command]
fn desktop_zoom_get(
    window: tauri::WebviewWindow,
    runtime: tauri::State<'_, Arc<DesktopRuntime>>,
) -> Result<f64, String> {
    verify_origin(&window, &[MAIN_LABEL, FILE_EDITOR_LABEL])?;
    Ok(runtime.current_zoom())
}

#[tauri::command]
fn desktop_zoom_set(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    runtime: tauri::State<'_, Arc<DesktopRuntime>>,
    value: f64,
) -> Result<f64, String> {
    verify_origin(&window, &[MAIN_LABEL, FILE_EDITOR_LABEL])?;
    Ok(runtime.set_zoom(&app, value))
}

#[tauri::command]
fn desktop_zoom_step(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    runtime: tauri::State<'_, Arc<DesktopRuntime>>,
    direction: i32,
) -> Result<f64, String> {
    verify_origin(&window, &[MAIN_LABEL, FILE_EDITOR_LABEL])?;
    let target = if direction == 0 {
        DEFAULT_ZOOM_FACTOR
    } else {
        desktop_store::step_zoom_factor(runtime.current_zoom(), direction)
    };
    Ok(runtime.set_zoom(&app, target))
}

#[tauri::command]
fn desktop_titlebar_theme(
    window: tauri::WebviewWindow,
    runtime: tauri::State<'_, Arc<DesktopRuntime>>,
    color: Option<String>,
    symbol_color: Option<String>,
) -> Result<(), String> {
    verify_origin(&window, &[MAIN_LABEL, FILE_EDITOR_LABEL])?;
    let theme = titlebar::normalize_theme(color.as_deref(), symbol_color.as_deref());
    if window.label() == MAIN_LABEL {
        runtime.set_titlebar_theme(theme);
    }
    titlebar::apply_to_window(&window, theme);
    Ok(())
}

#[tauri::command]
fn desktop_recent_repositories_read(
    window: tauri::WebviewWindow,
    runtime: tauri::State<'_, Arc<DesktopRuntime>>,
) -> Result<Vec<RecentRepository>, String> {
    verify_origin(&window, &[MAIN_LABEL, FILE_EDITOR_LABEL])?;
    Ok(desktop_store::read_recent_repositories(
        &runtime.data_dirs.recent_repositories_path(),
    ))
}

#[tauri::command]
fn desktop_recent_repositories_write(
    window: tauri::WebviewWindow,
    runtime: tauri::State<'_, Arc<DesktopRuntime>>,
    value: Value,
) -> Result<Vec<RecentRepository>, String> {
    verify_origin(&window, &[MAIN_LABEL])?;
    desktop_store::write_recent_repositories(
        &runtime.data_dirs.recent_repositories_path(),
        &value,
    )
}

#[tauri::command]
fn desktop_preferences_read(
    window: tauri::WebviewWindow,
    runtime: tauri::State<'_, Arc<DesktopRuntime>>,
) -> Result<BTreeMap<String, String>, String> {
    verify_origin(&window, &[MAIN_LABEL, FILE_EDITOR_LABEL])?;
    Ok(desktop_store::read_preferences(
        &runtime.data_dirs.preferences_path(),
    ))
}

#[tauri::command]
fn desktop_preferences_write(
    window: tauri::WebviewWindow,
    runtime: tauri::State<'_, Arc<DesktopRuntime>>,
    key: String,
    value: String,
) -> Result<bool, String> {
    verify_origin(&window, &[MAIN_LABEL])?;
    Ok(desktop_store::write_preference(
        &runtime.data_dirs.preferences_path(),
        &key,
        &value,
    ))
}

#[tauri::command]
fn desktop_preferences_remove(
    window: tauri::WebviewWindow,
    runtime: tauri::State<'_, Arc<DesktopRuntime>>,
    key: String,
) -> Result<bool, String> {
    verify_origin(&window, &[MAIN_LABEL])?;
    Ok(desktop_store::remove_preference(
        &runtime.data_dirs.preferences_path(),
        &key,
    ))
}

// ---------- Batch 2 Desktop Bridge Commands ----------

#[tauri::command]
fn desktop_recovery_state_report(
    window: tauri::WebviewWindow,
    runtime: tauri::State<'_, Arc<DesktopRuntime>>,
    value: Value,
) -> Result<(), String> {
    verify_origin(&window, &[MAIN_LABEL])?;
    let _ = runtime.draft_store.report_state(&value);
    Ok(())
}

#[tauri::command]
fn desktop_recovery_draft_save(
    window: tauri::WebviewWindow,
    runtime: tauri::State<'_, Arc<DesktopRuntime>>,
    value: Value,
) -> Result<bool, String> {
    verify_origin(&window, &[MAIN_LABEL])?;
    runtime.draft_store.save(&value)
}

#[tauri::command]
fn desktop_recovery_draft_read(
    window: tauri::WebviewWindow,
    runtime: tauri::State<'_, Arc<DesktopRuntime>>,
) -> Result<Option<Value>, String> {
    verify_origin(&window, &[MAIN_LABEL])?;
    Ok(runtime.draft_store.read())
}

#[tauri::command]
fn desktop_file_editor_open(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    runtime: tauri::State<'_, Arc<DesktopRuntime>>,
    request: Value,
) -> Result<bool, String> {
    verify_origin(&window, &[MAIN_LABEL])?;
    let Some(normalized) = file_editor::normalize_request(&request) else {
        return Ok(false);
    };
    if let Some(existing) = app.get_webview_window(FILE_EDITOR_LABEL) {
        runtime.file_editor.set_pending_context(normalized.clone());
        focus_window(&existing);
        let _ = app.emit_to(
            EventTarget::labeled(FILE_EDITOR_LABEL),
            EVENT_OPEN_CONTEXT,
            &normalized,
        );
        return Ok(true);
    }

    let url_path = file_editor::build_window_url_path(&normalized);
    let editor_window = WebviewWindowBuilder::new(
        &app,
        FILE_EDITOR_LABEL,
        WebviewUrl::App(url_path.into()),
    )
    .initialization_script(&runtime.bridge_script)
    .data_directory(runtime.data_dirs.webview2_dir.clone())
    .title("Forkline 编辑器")
    .inner_size(1480.0, 980.0)
    .min_inner_size(800.0, 640.0)
    .zoom_hotkeys_enabled(false)
    .on_navigation(|next| {
        if next.origin().ascii_serialization() == ORIGIN {
            return true;
        }
        let _ = external::open_external_url(next.as_str(), ORIGIN);
        false
    })
    .on_new_window(|url, _| {
        let _ = external::open_external_url(url.as_str(), ORIGIN);
        tauri::webview::NewWindowResponse::Deny
    })
    .build()
    .map_err(|e| e.to_string())?;

    let _ = editor_window.set_zoom(runtime.current_zoom());
    titlebar::apply_to_window(&editor_window, runtime.current_titlebar_theme());
    runtime.file_editor.reset_close_flag();

    let runtime_events = Arc::clone(&runtime);
    let app_events = app.clone();
    editor_window.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            if !runtime_events.file_editor.should_allow_close() {
                api.prevent_close();
                let _ = app_events.emit_to(
                    EventTarget::labeled(FILE_EDITOR_LABEL),
                    EVENT_CLOSE_REQUESTED,
                    (),
                );
            }
        }
        WindowEvent::Destroyed => {
            runtime_events.file_editor.on_destroyed();
        }
        _ => {}
    });

    Ok(true)
}

#[tauri::command]
fn desktop_file_editor_close(
    window: tauri::WebviewWindow,
    runtime: tauri::State<'_, Arc<DesktopRuntime>>,
) -> Result<bool, String> {
    verify_origin(&window, &[FILE_EDITOR_LABEL])?;
    runtime.file_editor.allow_next_close();
    window.close().map_err(|e| e.to_string())?;
    Ok(true)
}

#[tauri::command]
fn desktop_file_editor_take_pending(
    window: tauri::WebviewWindow,
    runtime: tauri::State<'_, Arc<DesktopRuntime>>,
) -> Result<Option<FileEditorRequest>, String> {
    verify_origin(&window, &[FILE_EDITOR_LABEL])?;
    Ok(runtime.file_editor.take_pending_context())
}

#[tauri::command]
fn take_pending_repository(
    window: tauri::WebviewWindow,
    runtime: tauri::State<'_, Arc<DesktopRuntime>>,
) -> Result<Option<String>, String> {
    verify_origin(&window, &[MAIN_LABEL])?;
    runtime.repo_listener_ready.store(true, Ordering::Release);
    Ok(runtime.pending_repo.take())
}

// ---------- Batch 3 Desktop Updater Commands ----------

#[tauri::command]
fn desktop_updater_state(
    window: tauri::WebviewWindow,
    runtime: tauri::State<'_, Arc<DesktopRuntime>>,
) -> Result<InstallerUpdateState, String> {
    verify_origin(&window, &[MAIN_LABEL])?;
    Ok(runtime.updater.get_state())
}

#[tauri::command]
async fn desktop_updater_check(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    runtime: tauri::State<'_, Arc<DesktopRuntime>>,
) -> Result<InstallerUpdateState, String> {
    verify_origin(&window, &[MAIN_LABEL])?;
    let updater = Arc::clone(&runtime.updater);
    let app_emit = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        updater.check_for_updates(|state| {
            let _ = app_emit.emit_to(
                EventTarget::labeled(MAIN_LABEL),
                EVENT_INSTALLER_UPDATE_STATE,
                state,
            );
        })
    })
    .await
    .map_err(|err| err.to_string())
}

#[tauri::command]
async fn desktop_updater_install(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    runtime: tauri::State<'_, Arc<DesktopRuntime>>,
    desktop: tauri::State<'_, Arc<Desktop>>,
    version: String,
) -> Result<InstallerUpdateState, String> {
    verify_origin(&window, &[MAIN_LABEL])?;
    let updater = Arc::clone(&runtime.updater);
    let backend = Arc::clone(&desktop);
    let app_emit = app.clone();

    let outcome = tauri::async_runtime::spawn_blocking(move || {
        updater.install_update(
            &version,
            |url| external::open_external_url(url, ORIGIN),
            || {
                if backend.has_active_operation() {
                    Err("Forkline 还有操作正在执行，请等待完成后再更新。".into())
                } else {
                    Ok(())
                }
            },
            |state| {
                let _ = app_emit.emit_to(
                    EventTarget::labeled(MAIN_LABEL),
                    EVENT_INSTALLER_UPDATE_STATE,
                    state,
                );
            },
        )
    })
    .await
    .map_err(|err| err.to_string())??;

    match outcome {
        InstallActionResult::OpenedReleasePage(state) => Ok(state),
        InstallActionResult::PreparedPortableReplace {
            state,
            apply_file,
            cancel_file,
        } => {
            runtime.flush_window_state(&window);
            if let Err(err) = std::fs::write(&apply_file, b"ready") {
                let _ = std::fs::write(&cancel_file, b"cancel");
                let message = format!("无法通知便携版替换助手开始替换：{err}");
                runtime.updater.record_apply_failure(&message, |failed| {
                    let _ = app.emit_to(
                        EventTarget::labeled(MAIN_LABEL),
                        EVENT_INSTALLER_UPDATE_STATE,
                        failed,
                    );
                });
                return Err(message);
            }
            runtime.file_editor.mark_quitting();
            if let Some(editor) = app.get_webview_window(FILE_EDITOR_LABEL) {
                let _ = editor.close();
            }
            let app_exit = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(120));
                app_exit.exit(0);
            });
            Ok(state)
        }
    }
}

fn show_error(error: &dyn std::error::Error) {
    let title = windows_sys::w!("Forkline");
    let message: Vec<u16> = format!("无法启动 Forkline：{error}\0")
        .encode_utf16()
        .collect();
    unsafe { MessageBoxW(std::ptr::null_mut(), message.as_ptr(), title, MB_ICONERROR) };
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf));
    let startup_repo = single_instance::find_startup_repository(
        std::env::args_os(),
        exe_dir.as_deref(),
    );

    let data_dirs = desktop_store::resolve_data_dir();
    let _ = std::fs::create_dir_all(&data_dirs.data_dir);
    let _ = std::fs::create_dir_all(&data_dirs.webview2_dir);

    let (mutex_name, pipe_name) = single_instance::names_for_data_dir(&data_dirs.data_dir);
    let mut instance_guard = match SingleInstanceGuard::acquire_named(&mutex_name, &pipe_name)? {
        AcquireOutcome::Secondary => {
            if single_instance::send_to_primary(
                &pipe_name,
                startup_repo.as_deref(),
                Duration::from_secs(2),
            )
            .is_err()
            {
                let _ = activate_existing_window_fallback();
            }
            return Ok(());
        }
        AcquireOutcome::Primary(guard) => guard,
    };

    webview2::ensure_webview2_available()?;

    let bridge = include_str!("../desktop.js")
        .replace(
            "/* 响应本地化 */",
            include_str!("../../server/response-locale.js"),
        )
        .replace("/* 桌面样式 */", include_str!("../preview.css"));

    let updater = Arc::new(UpdateManager::from_runtime(
        &data_dirs,
        std::env::current_exe().ok(),
        env!("CARGO_PKG_VERSION"),
    ));
    let backend = Arc::new(Desktop::with_updater(Arc::clone(&updater))?);
    let runtime = Arc::new(DesktopRuntime::new(data_dirs, bridge, updater));
    let app_handle_slot: Arc<Mutex<Option<tauri::AppHandle>>> = Arc::new(Mutex::new(None));

    // 首实例立即开启 Named Pipe，确保并发次实例在建窗前也能无损转发仓库参数。
    let listener_runtime = Arc::clone(&runtime);
    let listener_app = Arc::clone(&app_handle_slot);
    if let Err(err) = instance_guard.start_listener(move |forwarded_repo| {
        let app_opt = listener_app
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(path) = forwarded_repo {
            let emitted = if listener_runtime.repo_listener_ready.load(Ordering::Acquire) {
                app_opt
                    .as_ref()
                    .and_then(|app| {
                        app.emit_to(
                            EventTarget::labeled(MAIN_LABEL),
                            EVENT_OPEN_REPOSITORY,
                            &path,
                        )
                        .ok()
                    })
                    .is_some()
            } else {
                false
            };
            if !emitted {
                listener_runtime.pending_repo.set(path);
            }
        }
        if let Some(win) = app_opt
            .as_ref()
            .and_then(|app| app.get_webview_window(MAIN_LABEL))
        {
            focus_window(&win);
        }
    }) {
        eprintln!("[Forkline] 单实例管道监听启动失败：{err}");
    }

    // 首实例冷启动携带仓库路径时先尝试预打开；若失败则交由前端按正常重试/提示流接管。
    if let Some(repo_path) = startup_repo {
        let repo_str = repo_path.to_string_lossy().into_owned();
        let preload = backend.request(json!({
            "path": "/api/open",
            "method": "POST",
            "body": { "path": repo_str, "progressive": true }
        }));
        if preload.get("error").is_some() {
            runtime.pending_repo.set(repo_str);
        }
    }

    let app = tauri::Builder::default()
        .manage(Arc::clone(&backend))
        .manage(Arc::clone(&runtime))
        .invoke_handler(tauri::generate_handler![
            repository_request,
            open_external_url,
            desktop_zoom_get,
            desktop_zoom_set,
            desktop_zoom_step,
            desktop_titlebar_theme,
            desktop_recent_repositories_read,
            desktop_recent_repositories_write,
            desktop_preferences_read,
            desktop_preferences_write,
            desktop_preferences_remove,
            desktop_recovery_state_report,
            desktop_recovery_draft_save,
            desktop_recovery_draft_read,
            desktop_file_editor_open,
            desktop_file_editor_close,
            desktop_file_editor_take_pending,
            take_pending_repository,
            desktop_updater_state,
            desktop_updater_check,
            desktop_updater_install
        ])
        .build(tauri::generate_context!())?;

    {
        let mut slot = app_handle_slot.lock().unwrap_or_else(|e| e.into_inner());
        *slot = Some(app.handle().clone());
    }

    let work_areas = monitor_work_areas(&app);
    let window_state_path = runtime.data_dirs.window_state_path();
    let initial_state = desktop_store::read_window_state(&window_state_path, &work_areas);
    let state_tracker = WindowStateTracker::new(window_state_path, initial_state);
    runtime.set_window_tracker(Arc::clone(&state_tracker));

    let mut builder = WebviewWindowBuilder::new(&app, MAIN_LABEL, WebviewUrl::App("index.html".into()))
        .initialization_script(&runtime.bridge_script)
        .data_directory(runtime.data_dirs.webview2_dir.clone())
        .window_classname(WINDOW_CLASS)
        .title("Forkline")
        .min_inner_size(800.0, 640.0)
        .maximized(initial_state.is_maximized)
        .zoom_hotkeys_enabled(false)
        .on_navigation(|next| {
            if next.origin().ascii_serialization() == ORIGIN {
                return true;
            }
            let _ = external::open_external_url(next.as_str(), ORIGIN);
            false
        })
        .on_new_window(|url, _| {
            let _ = external::open_external_url(url.as_str(), ORIGIN);
            tauri::webview::NewWindowResponse::Deny
        });

    builder = if let Some(bounds) = initial_state.bounds {
        builder
            .position(f64::from(bounds.x), f64::from(bounds.y))
            .inner_size(f64::from(bounds.width), f64::from(bounds.height))
    } else {
        builder.inner_size(1450.0, 900.0)
    };

    let main_window = builder.build()?;
    let _ = main_window.set_zoom(runtime.current_zoom());
    titlebar::apply_to_window(&main_window, runtime.current_titlebar_theme());

    let tracker_events = Arc::clone(&state_tracker);
    let runtime_events = Arc::clone(&runtime);
    let main_ref = main_window.clone();
    let app_for_close = app.handle().clone();
    main_window.on_window_event(move |event| match event {
        WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
            tracker_events.schedule_save(&main_ref);
        }
        WindowEvent::CloseRequested { .. } => {
            tracker_events.flush_now(&main_ref);
            runtime_events.file_editor.mark_quitting();
            if let Some(editor) = app_for_close.get_webview_window(FILE_EDITOR_LABEL) {
                let _ = editor.close();
            }
        }
        _ => {}
    });

    let exit_tracker = Arc::clone(&state_tracker);
    let exit_runtime = Arc::clone(&runtime);
    app.run(move |app_handle, event| {
        let _keep_guard = &instance_guard;
        if let RunEvent::Exit = event {
            exit_runtime.updater.cancel_active();
            exit_runtime.file_editor.mark_quitting();
            if let Some(editor) = app_handle.get_webview_window(FILE_EDITOR_LABEL) {
                let _ = editor.close();
            }
            exit_tracker.shutdown();
            backend.shutdown();
        }
    });
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        show_error(error.as_ref());
        std::process::exit(1);
    }
}
