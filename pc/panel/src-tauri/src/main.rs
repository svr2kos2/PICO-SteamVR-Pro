#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod core;
mod lifecycle;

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
        // Register before setup so secondary invocations never spawn a child.
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if args.iter().skip(1).any(|arg| arg == "--quit") {
                app.exit(0);
            } else if !args.iter().skip(1).any(|arg| arg == "--tray") {
                reopen(app);
            }
        }))
        .invoke_handler(tauri::generate_handler![
            core::status,
            core::start_stream,
            core::stop_stream,
            core::set_video,
            core::set_audio,
            core::set_input_sharing,
            core::set_private_steamvr,
            core::set_index_fusion,
            core::set_fusion_preset,
            core::set_dial,
            core::face::set_face,
            core::face::face_preview,
            core::headset_control,
            core::configure_headset,
            core::set_home_capture,
            core::set_passthrough,
            core::set_alignment,
            core::alignment_details,
            core::manual_calibration,
            core::alignment_action,
            core::gestures::import_gesture,
            core::gestures::enable_gesture,
            core::gestures::bind_gesture,
            core::gestures::remove_gesture,
            core::gestures::reset_gestures,
            core::restart_core
        ])
        .setup(|app| {
            if std::env::args_os().skip(1).any(|arg| arg == "--quit") {
                app.handle().exit(0);
                return Ok(());
            }
            app.manage(lifecycle::Core::start());
            let menu = MenuBuilder::new(app)
                .text("show", "打开控制面板")
                .separator()
                .text("quit", "退出 PSVRP")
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

    app.run(|app, event| match event {
        // Destroying a WebView must never take down the tray or its core.
        RunEvent::ExitRequested {
            code: None, api, ..
        } => api.prevent_exit(),
        RunEvent::Exit => {
            if let Some(core) = app.try_state::<lifecycle::Core>() {
                core.shutdown();
            }
        }
        _ => {}
    });
    Ok(())
}
