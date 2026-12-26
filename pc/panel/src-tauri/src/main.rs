#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod core;

use tauri::{
    AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder,
    menu::MenuBuilder,
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

fn open_panel(app: &AppHandle) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window("panel") {
        window.unminimize()?;
        window.show()?;
        return window.set_focus();
    }
    WebviewWindowBuilder::new(app, "panel", WebviewUrl::default())
        .title("PICO SteamVR Pro")
        .inner_size(1024.0, 700.0)
        .min_inner_size(640.0, 480.0)
        .center()
        .build()?;
    Ok(())
}

fn reopen(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(error) = open_panel(&app) {
            eprintln!("无法打开控制面板：{error}");
        }
    });
}

fn main() -> tauri::Result<()> {
    let app = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![core::status, core::set_audio])
        .setup(|app| {
            let menu = MenuBuilder::new(app)
                .text("show", "打开控制面板")
                .separator()
                .text("quit", "退出面板与托盘")
                .build()?;
            let icon = app.default_window_icon().expect("panel icon").clone();
            TrayIconBuilder::new()
                .icon(icon)
                .tooltip("PICO SteamVR Pro")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => reopen(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        reopen(tray.app_handle());
                    }
                })
                .build(app)?;
            if !std::env::args_os().any(|arg| arg == "--tray") {
                open_panel(app.handle())?;
            }
            Ok(())
        })
        .build(tauri::generate_context!())?;

    // Closing the last window frees its WebView. Only an explicit quit
    // closes the tray process. Neither route controls the streaming core.
    app.run(|_, event| {
        if let RunEvent::ExitRequested {
            code: None, api, ..
        } = event
        {
            api.prevent_exit();
        }
    });
    Ok(())
}
