#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod core;
#[cfg(windows)]
mod dashboard;
mod language;
mod lifecycle;
#[cfg(windows)]
mod update;

// The desktop and Dashboard may use different WebView storage partitions.
#[tauri::command]
fn first_notice(app: tauri::AppHandle, topic: String) -> Result<bool, String> {
    if !matches!(topic.as_str(), "stream" | "passthrough") {
        return Err("unknown notice".into());
    }
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    match std::fs::File::create_new(dir.join(format!("seen-{topic}"))) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}

use language::{system_language, tray_labels};

use tauri::{
    AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder,
    menu::{MenuBuilder, MenuItem},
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
        .decorations(false)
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

struct TrayItems {
    detach: MenuItem<tauri::Wry>,
    show: MenuItem<tauri::Wry>,
    quit: MenuItem<tauri::Wry>,
}

#[tauri::command]
fn tray_language(app: AppHandle, language: String, automatic: bool) -> Result<(), String> {
    let items = app.state::<TrayItems>();
    let [show, detach, quit] = tray_labels(&language);
    items.show.set_text(show).map_err(|e| e.to_string())?;
    items.detach.set_text(detach).map_err(|e| e.to_string())?;
    items.quit.set_text(quit).map_err(|e| e.to_string())?;
    // A --tray launch has no WebView to read the saved panel preference.
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let file = dir.join("tray-language");
    let value = if automatic { "" } else { &language };
    if std::fs::read_to_string(&file).unwrap_or_default() != value {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        std::fs::write(file, value).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn core_independent(core: tauri::State<'_, lifecycle::Core>) -> Result<bool, String> {
    core.independent()
}

#[tauri::command]
async fn set_core_independent(app: AppHandle, enabled: bool) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let value = app.state::<lifecycle::Core>().change(enabled)?;
        if let Err(e) = app.state::<TrayItems>().detach.set_enabled(value) {
            eprintln!("无法刷新托盘菜单。{e}");
        }
        Ok(value)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn detach(app: &AppHandle) {
    if app
        .try_state::<lifecycle::Core>()
        .is_some_and(|core| core.detach())
    {
        app.exit(0);
    }
}

fn main() -> tauri::Result<()> {
    #[cfg(windows)]
    update::wait_for_previous();
    let app = tauri::Builder::default()
        // Register before setup so secondary invocations never spawn a child.
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if args.iter().skip(1).any(|arg| arg == "--quit") {
                app.exit(0);
            } else if args.iter().skip(1).any(|arg| arg == "--panel-only-quit") {
                detach(app);
            } else if !args.iter().skip(1).any(|arg| arg == "--tray") {
                reopen(app);
            }
        }))
        .invoke_handler(tauri::generate_handler![
            tray_language,
            first_notice,
            #[cfg(windows)]
            update::check_update,
            #[cfg(windows)]
            update::install_update,
            #[cfg(windows)]
            update::open_release,
            #[cfg(windows)]
            dashboard::dashboard_keyboard,
            #[cfg(windows)]
            dashboard::open_steamvr_bindings,
            core::feed::watch_stream,
            core::feed::unwatch_stream,
            core::feed::watch_inputs,
            core::feed::unwatch_inputs,
            core_independent,
            set_core_independent,
            core::status,
            core::start_stream,
            core::stop_stream,
            core::set_lab,
            core::set_video,
            core::set_audio,
            core::set_input_sharing,
            core::set_auto_wireless_adb,
            core::enable_wireless_adb,
            core::set_listen_interface,
            core::set_private_steamvr,
            core::set_fusion_preset,
            core::set_dial,
            core::face::set_face,
            core::face::face_preview,
            core::set_headset_brightness,
            core::headset_control,
            core::configure_headset,
            core::rebind_headset,
            core::set_home_capture,
            core::set_passthrough,
            core::set_alignment,
            core::alignment_details,
            core::manual_calibration,
            core::alignment_action,
            core::gestures::import_gesture,
            core::gestures::enable_gesture,
            core::gestures::configure_gesture,
            core::gestures::bind_gesture,
            core::gestures::remove_gesture,
            core::gestures::reset_gestures,
            core::restart_core
        ])
        .manage(core::feed::Feeds::default())
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Destroyed) {
                window
                    .state::<core::feed::Feeds>()
                    .get(window.label())
                    .stop();
            }
        })
        .setup(|app| {
            if std::env::args_os().skip(1).any(|arg| arg == "--quit") {
                if let Err(e) = lifecycle::Core::quit_background() {
                    eprintln!("无法结束后台核心。{e}");
                    app.handle().exit(1);
                    return Ok(());
                }
                app.handle().exit(0);
                return Ok(());
            }
            if std::env::args_os()
                .skip(1)
                .any(|arg| arg == "--panel-only-quit")
            {
                app.handle().exit(0);
                return Ok(());
            }
            let core = lifecycle::Core::start()?;
            let saved = std::fs::read_to_string(app.path().app_config_dir()?.join("tray-language"))
                .unwrap_or_default();
            let language = if saved.is_empty() {
                system_language()
            } else {
                saved.as_str()
            };
            let [open, detach_label, exit] = tray_labels(language);
            let show = MenuItem::with_id(app, "show", open, true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", exit, true, None::<&str>)?;
            let panel_only = MenuItem::with_id(
                app,
                "detach",
                detach_label,
                core.independent().unwrap_or(false),
                None::<&str>,
            )?;
            app.manage(core);
            #[cfg(windows)]
            dashboard::start(app.handle());
            let menu = MenuBuilder::new(app)
                .item(&show)
                .separator()
                .item(&panel_only)
                .item(&quit)
                .build()?;
            app.manage(TrayItems {
                detach: panel_only,
                show,
                quit,
            });
            let icon = app.default_window_icon().expect("panel icon").clone();
            TrayIconBuilder::new()
                .icon(icon)
                .tooltip("PICO SteamVR Pro")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => reopen(app),
                    "detach" => detach(app),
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
