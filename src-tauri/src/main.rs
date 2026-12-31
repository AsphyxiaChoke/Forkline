#![windows_subsystem = "windows"]

use forkline_repo_reader::Desktop;
use serde_json::Value;
use std::sync::Arc;
use tauri::{RunEvent, WebviewUrl, WebviewWindowBuilder};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, MessageBoxW, SetForegroundWindow, ShowWindow, MB_ICONERROR, SW_RESTORE,
};

const ORIGIN: &str = "http://tauri.localhost";
const WINDOW_CLASS: &str = "Forkline.Preview.Main";

fn activate_preview() -> bool {
    let class: Vec<u16> = WINDOW_CLASS.encode_utf16().chain([0]).collect();
    // 只激活本预览版主窗口，不依据标题或端口猜测目标。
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

// 窗口只提交业务请求；Git 参数、进程和文件操作均留在 Rust 内。
#[tauri::command]
async fn repository_request(
    window: tauri::WebviewWindow,
    desktop: tauri::State<'_, Arc<Desktop>>,
    request: Value,
) -> Result<Value, String> {
    if window.label() != "main" || window.url().map_err(|e| e.to_string())?.origin().ascii_serialization() != ORIGIN {
        return Err("请求来源不合法".into());
    }
    let backend = Arc::clone(&desktop);
    tauri::async_runtime::spawn_blocking(move || backend.request(request))
        .await.map_err(|err| err.to_string())
}

fn show_error(error: &dyn std::error::Error) {
    let title = windows_sys::w!("Forkline 预览版");
    let message: Vec<u16> = format!("无法启动 Forkline 预览版：{error}\0").encode_utf16().collect();
    // 文本在对话框关闭前一直有效，启动失败时还没有可用的父窗口。
    unsafe { MessageBoxW(std::ptr::null_mut(), message.as_ptr(), title, MB_ICONERROR) };
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    if activate_preview() {
        return Ok(());
    }
    let backend = Arc::new(Desktop::new()?);
    let app = tauri::Builder::default()
        .manage(Arc::clone(&backend))
        .invoke_handler(tauri::generate_handler![repository_request])
        .build(tauri::generate_context!())?;
    let bridge = include_str!("../desktop.js")
        .replace("/* 响应本地化 */", include_str!("../../server/response-locale.js"))
        .replace("/* 桌面样式 */", include_str!("../preview.css"));
    WebviewWindowBuilder::new(&app, "main", WebviewUrl::App("index.html".into()))
        .initialization_script(&bridge)
        .window_classname(WINDOW_CLASS)
        .title("Forkline 预览版")
        .inner_size(1450.0, 900.0)
        .min_inner_size(800.0, 640.0)
        .zoom_hotkeys_enabled(true)
        .on_navigation(|next| next.origin().ascii_serialization() == ORIGIN)
        .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
        .build()?
        .set_zoom(0.9)?;

    app.run(move |_, event| {
        if let RunEvent::Exit = event {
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
