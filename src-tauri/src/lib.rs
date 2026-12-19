use tauri::Manager;

pub mod commands;
pub mod game;
pub mod models;
pub mod pricing;
pub mod state;
pub mod storage;
pub mod trade;
pub mod vision;

pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let overlay = app
                .get_webview_window("overlay")
                .ok_or("missing overlay window")?;
            overlay.set_ignore_cursor_events(true)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            // The hidden overlay shouldn't keep the process alive by itself.
            if window.label() == "main" && matches!(event, tauri::WindowEvent::Destroyed) {
                window.app_handle().exit(0);
            }
        })
        .run(tauri::generate_context!())
        .expect("failed to run Ange Shop Overlay");
}
