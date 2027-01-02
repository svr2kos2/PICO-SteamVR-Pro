//! The tray owns the hidden WebView. Only the disposable helper joins OpenVR,
//! using the exact registry of the core's validated vrserver session.
use crate::{core::feed, lifecycle::Core};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use std::{
    io::{self, BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Mutex, mpsc},
    time::Duration,
};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
use windows::core::HSTRING;

#[derive(Default)]
struct Keyboard(Mutex<Option<String>>);

#[tauri::command]
pub fn dashboard_keyboard(window: tauri::Window, value: String) {
    if window.label() == "dashboard" && value.len() <= 256 && !value.contains('\0') {
        *window.state::<Keyboard>().0.lock().unwrap() = Some(value);
    }
}

pub fn start(app: &AppHandle) {
    app.manage(Keyboard::default());
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let pid = app.state::<Core>().pid(false);
            if let Ok(pid) = pid
                && let Ok((server, nonce)) = feed::dashboard_session(pid).await
            {
                let app = app.clone();
                let _ = tauri::async_runtime::spawn_blocking(move || {
                    if let Err(e) =
                        helper(pid, Some((server, nonce))).and_then(|cmd| bridge(&app, cmd))
                    {
                        eprintln!("SteamVR dashboard: {e}");
                    }
                })
                .await;
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    });
}

#[tauri::command]
pub async fn open_steamvr_bindings(core: tauri::State<'_, Core>) -> Result<(), ()> {
    let pid = core.pid(false).map_err(|_| ())?;
    let session = feed::current_dashboard_session(pid).await?;
    tauri::async_runtime::spawn_blocking(move || {
        let status = helper(pid, session)
            .and_then(|mut cmd| {
                cmd.arg("--open-bindings")
                    .creation_flags(0x08000000)
                    .status()
            })
            .map_err(|e| eprintln!("SteamVR bindings: {e}"))?;
        status.success().then_some(()).ok_or(())
    })
    .await
    .map_err(|_| ())?
}

fn helper(pid: u32, session: Option<(u32, u128)>) -> io::Result<Command> {
    let exe = std::env::current_exe()?
        .with_file_name("psvrp_lighthouse")
        .join("psvrp-dashboard.exe");
    let mut command = Command::new(exe);
    // SteamVR launched independently uses the user's default OpenVR registry.
    let Some((server, nonce)) = session else {
        return Ok(command);
    };
    let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(io::ErrorKind::NotFound)?)
        .join(r"PSVRP-Pro\steamvr")
        .join(format!("run-{pid}-{nonce}"));
    let registry = dir.join("openvrpaths.vrpath");
    let paths: serde_json::Value = serde_json::from_slice(&std::fs::read(&registry)?)?;
    let path = |key: &str| paths[key][0].as_str().ok_or(io::ErrorKind::InvalidData);
    command
        .arg(server.to_string())
        .env("VR_PATHREG_OVERRIDE", registry)
        .env("VR_CONFIG_PATH", path("config")?)
        .env("VR_LOG_PATH", dir.join("logs"))
        .env("VR_OVERRIDE", path("runtime")?);
    Ok(command)
}

fn bridge(app: &AppHandle, mut command: Command) -> io::Result<()> {
    let mut child = command
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let input = child.stdin.take().unwrap();
    let output = BufReader::new(child.stdout.take().unwrap());
    let result = serve(app, input, output);
    if result.is_err() {
        let _ = child.kill();
    }
    if let Some(view) = app.get_webview_window("dashboard") {
        let _ = view.destroy();
    }
    app.state::<Keyboard>().0.lock().unwrap().take();
    let status = child.wait()?;
    result?;
    if !status.success() {
        return Err(io::Error::other(format!("overlay helper: {status}")));
    }
    Ok(())
}

// All protocol calls target our own hidden view. No debugging port, screen
// capture, OS cursor movement or foreground window is needed.
fn call(view: &WebviewWindow, method: &'static str, params: String) -> io::Result<String> {
    let (tx, rx) = mpsc::channel();
    view.with_webview(move |webview| {
        let callback =
            CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |status, json| {
                let _ = tx.send(status.map(|_| json));
                Ok(())
            }));
        // SAFETY: Tauri invokes us on the owning STA. WebView2 retains the
        // callback, and the strings live until the synchronous call returns.
        unsafe {
            if let Ok(page) = webview.controller().CoreWebView2() {
                let _ = page.CallDevToolsProtocolMethod(
                    &HSTRING::from(method),
                    &HSTRING::from(params),
                    &callback,
                );
            }
        }
    })
    .map_err(io::Error::other)?;
    rx.recv_timeout(Duration::from_secs(3))
        .map_err(io::Error::other)?
        .map_err(io::Error::other)
}

fn create(app: &AppHandle) -> io::Result<WebviewWindow> {
    let builder = WebviewWindowBuilder::new(app, "dashboard", WebviewUrl::default())
        .title("PSVRP Dashboard")
        .visible(false)
        .focused(false)
        .skip_taskbar(true)
        .decorations(false)
        .inner_size(1024., 700.)
        .initialization_script("window.__PSVRP_DASHBOARD__ = true;");
    #[cfg(test)]
    let builder = builder.data_directory(
        std::env::temp_dir().join(format!("psvrp-dashboard-test-{}", std::process::id())),
    );
    let view = builder.build().map_err(io::Error::other)?;
    // Keep logical input coordinates independent of the desktop DPI.
    call(
        &view,
        "Emulation.setDeviceMetricsOverride",
        r#"{"width":1024,"height":700,"deviceScaleFactor":1.25,"mobile":false}"#.into(),
    )?;
    Ok(view)
}

fn capture(view: &WebviewWindow) -> io::Result<Vec<u8>> {
    #[derive(Deserialize)]
    struct Shot<'a> {
        data: &'a str,
    }
    let json = call(
        view,
        "Page.captureScreenshot",
        r#"{"format":"png","optimizeForSpeed":true}"#.into(),
    )?;
    let shot: Shot = serde_json::from_str(&json)?;
    STANDARD.decode(shot.data).map_err(io::Error::other)
}

fn packet(output: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    output.write_all(&(bytes.len() as u32).to_le_bytes())?;
    output.write_all(bytes)
}

fn serve(app: &AppHandle, mut output: impl Write, input: impl BufRead) -> io::Result<()> {
    let icon = app.default_window_icon().ok_or(io::ErrorKind::NotFound)?;
    packet(&mut output, icon.rgba())?;
    output.flush()?;
    let mut view: Option<WebviewWindow> = None;
    let keyboard = app.state::<Keyboard>();
    for line in input.lines() {
        let line = line?;
        match line.as_str() {
            "show" | "hide" => {
                // Preserve navigation and unsaved edits when switching tabs.
                // Suspend polls, live feeds and rendering until it is selected again.
                if let Some(window) = &view {
                    let shown = line == "show";
                    let _ = window.eval(format!(
                        "window.dispatchEvent(new CustomEvent('dashboard-visible',{{detail:{shown}}}))"
                    ));
                } else if line == "show" {
                    view = Some(create(app)?);
                }
                if line == "hide" {
                    keyboard.0.lock().unwrap().take();
                }
            }
            "frame" => {
                let image = view
                    .as_ref()
                    .and_then(|v| capture(v).ok())
                    .unwrap_or_default();
                packet(&mut output, &image)?;
                let text = keyboard.0.lock().unwrap().take().map(|s| s + "\0");
                packet(&mut output, text.as_deref().unwrap_or("").as_bytes())?;
                output.flush()?;
            }
            _ => {
                if let Some(v) = &view {
                    if let Some(encoded) = line.strip_prefix("text ") {
                        let bytes = STANDARD.decode(encoded).map_err(io::Error::other)?;
                        let text = String::from_utf8(bytes).map_err(io::Error::other)?;
                        let text = serde_json::to_string(&text)?;
                        let _ = v.eval(format!("window.dispatchEvent(new CustomEvent('dashboard-text',{{detail:{text}}}))"));
                    } else if line.starts_with('{') {
                        let _ = call(v, "Input.dispatchMouseEvent", line);
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "build frontend and dashboard_test first, run with --features tauri/custom-protocol"]
fn hidden_dashboard() {
    let (tx, rx) = mpsc::channel();
    let app = tauri::Builder::default()
        .any_thread()
        .manage(Keyboard::default())
        .setup(move |app| {
            let app = app.handle().clone();
            std::thread::spawn(move || {
                let test = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../target/native/driver-build/Release/dashboard_test.exe");
                let result = bridge(&app, Command::new(test));
                tx.send(result).unwrap();
                app.exit(0);
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .unwrap();
    app.run_return(|_, _| {});
    rx.recv().unwrap().unwrap();
}
