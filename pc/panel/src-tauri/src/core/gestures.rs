//! The WebView can open a picker, but has no command to supply a file path.
//! Only the core validates, stores and executes selected modules.
use super::{Request, Status, send};
use crate::lifecycle::Core;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Gestures {
    modules: Vec<Module>,
    destinations: Vec<Destination>,
    error: Option<String>,
    restart_required: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct Destination {
    id: String,
    name: String,
    kinds: Vec<Kind>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Module {
    id: String,
    name: String,
    builtin: bool,
    enabled: bool,
    error: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    settings: Vec<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ui: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    values: std::collections::BTreeMap<String, serde_json::Value>,
    inputs: Vec<Port>,
    outputs: Vec<Output>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Port {
    id: String,
    name: String,
    kind: Kind,
}

#[derive(Debug, Serialize, Deserialize)]
struct Output {
    #[serde(flatten)]
    port: Port,
    targets: Vec<String>,
    active: bool,
    value: f32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Button,
    Trigger,
    Joystick,
    Trackpad,
    Pose,
}

fn valid_id(id: &str) -> bool {
    (1..=48).contains(&id.len())
        && id.bytes().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'.' | b'-')
        })
}

fn checked_id(id: String) -> Result<String, String> {
    if valid_id(&id) {
        Ok(id)
    } else {
        Err("模块或输出标识无效，请刷新状态。".into())
    }
}

fn routing_request(id: String, output: String, targets: Vec<String>) -> Result<Request, String> {
    if targets.len() > 12 {
        return Err("每个输出最多选择 12 个目标。".into());
    }
    for (i, target) in targets.iter().enumerate() {
        // Names, actual port existence and type compatibility are owned by the core.
        let valid = if let Some(port) = target.strip_prefix("module:") {
            port.split_once(':')
                .is_some_and(|(module, input)| module != id && valid_id(module) && valid_id(input))
        } else {
            valid_id(target)
        };
        if !valid || targets[..i].contains(target) {
            return Err("输出目标无效或重复，请重新选择。".into());
        }
    }
    Ok(Request::BindGesture {
        id: checked_id(id)?,
        output: checked_id(output)?,
        targets,
    })
}

#[cfg(windows)]
fn import_request(path: String) -> Result<Request, String> {
    let file = std::path::Path::new(&path);
    if !file.is_absolute()
        || !file
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wasm"))
    {
        return Err("请选择 .wasm 手势模块。".into());
    }
    let request = Request::ImportGesture { path };
    // Include the JSON escapes and the newline required by the core's pipe.
    if serde_json::to_vec(&request)
        .map_err(|_| super::INVALID)?
        .len()
        >= 8192
    {
        return Err("文件路径过长，请将模块移到较短的路径后重试。".into());
    }
    Ok(request)
}

#[cfg(windows)]
fn pick_module(owner: usize, language: &str) -> Result<Option<String>, String> {
    use windows_sys::Win32::UI::Controls::Dialogs::{
        CommDlgExtendedError, GetOpenFileNameW, OFN_DONTADDTORECENT, OFN_EXPLORER,
        OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    let (label, title) = crate::language::picker_labels(language);
    let filter = format!("{label} (*.wasm)\0*.wasm\0\0")
        .encode_utf16()
        .collect::<Vec<_>>();
    let title = format!("{title}\0").encode_utf16().collect::<Vec<_>>();
    let mut path = vec![0u16; 32768];
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner as _,
        lpstrTitle: title.as_ptr(),
        lpstrFilter: filter.as_ptr(),
        nFilterIndex: 1,
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        Flags: OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_DONTADDTORECENT
            | OFN_HIDEREADONLY
            | OFN_EXPLORER,
        ..Default::default()
    };
    // SAFETY: all strings and the writable output buffer live through the
    // synchronous call. The dialog owner is the invoking panel's window.
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        // SAFETY: called on the same thread immediately after the dialog.
        return match unsafe { CommDlgExtendedError() } {
            0 => Ok(None),
            code => Err(format!("无法打开模块选择窗口（0x{code:X}）。")),
        };
    }
    let len = path.iter().position(|c| *c == 0).unwrap_or(path.len());
    String::from_utf16(&path[..len])
        .map(Some)
        .map_err(|_| "文件路径包含无效字符。".into())
}

#[tauri::command]
pub async fn import_gesture(
    core: tauri::State<'_, Core>,
    window: tauri::WebviewWindow,
    language: Option<String>,
) -> Result<Option<Status>, String> {
    #[cfg(windows)]
    {
        let owner = window.hwnd().map_err(|_| "无法获取控制面板窗口。")?.0 as usize;
        let path = tauri::async_runtime::spawn_blocking(move || {
            pick_module(owner, language.as_deref().unwrap_or("en"))
        })
        .await
        .map_err(|_| "无法选择手势模块。")??;
        match path {
            Some(path) => send(core.pid(false)?, import_request(path)?)
                .await
                .map(Some),
            None => Ok(None),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (core, window, language);
        Err("此版本仅支持 Windows。".into())
    }
}

#[tauri::command]
pub async fn enable_gesture(
    core: tauri::State<'_, Core>,
    id: String,
    enabled: bool,
) -> Result<Status, String> {
    send(
        core.pid(false)?,
        Request::EnableGesture {
            id: checked_id(id)?,
            enabled,
        },
    )
    .await
}

#[tauri::command]
pub async fn configure_gesture(
    core: tauri::State<'_, Core>,
    id: String,
    values: std::collections::BTreeMap<String, serde_json::Value>,
) -> Result<Status, String> {
    send(
        core.pid(false)?,
        Request::ConfigureGesture {
            id: checked_id(id)?,
            values,
        },
    )
    .await
}

#[tauri::command]
pub async fn bind_gesture(
    core: tauri::State<'_, Core>,
    id: String,
    output: String,
    targets: Vec<String>,
) -> Result<Status, String> {
    send(core.pid(false)?, routing_request(id, output, targets)?).await
}

#[tauri::command]
pub async fn remove_gesture(core: tauri::State<'_, Core>, id: String) -> Result<Status, String> {
    send(
        core.pid(false)?,
        Request::RemoveGesture {
            id: checked_id(id)?,
        },
    )
    .await
}

#[tauri::command]
pub async fn reset_gestures(core: tauri::State<'_, Core>) -> Result<Status, String> {
    send(core.pid(false)?, Request::ResetGestures).await
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use serde_json::{json, to_value};

    #[test]
    fn panel_only_sends_the_selected_wasm_path_to_the_core() {
        let selected = r"D:\测试 手势\follow.wasm";
        assert_eq!(
            to_value(import_request(selected.into()).unwrap()).unwrap(),
            json!({"op":"import_gesture", "path":selected})
        );
        for path in [
            "relative.wasm",
            "C:relative.wasm",
            r"D:\module.wasm.dll",
            "",
        ] {
            assert!(import_request(path.into()).is_err());
        }
        assert!(import_request(format!(r"D:\{}.wasm", "界".repeat(3000))).is_err());
    }

    #[test]
    fn gesture_commands_match_core_ipc() {
        let id = "demo.pinch";
        for (request, expected) in [
            (
                Request::EnableGesture {
                    id: id.into(),
                    enabled: true,
                },
                json!({"op":"enable_gesture", "id":id, "enabled":true}),
            ),
            (
                routing_request(
                    id.into(),
                    "hold".into(),
                    vec!["steamvr.left".into(), "module:demo.control:flag".into()],
                )
                .unwrap(),
                json!({"op":"bind_gesture", "id":id, "output":"hold", "targets":["steamvr.left","module:demo.control:flag"]}),
            ),
            (
                Request::RemoveGesture { id: id.into() },
                json!({"op":"remove_gesture", "id":id}),
            ),
            (Request::ResetGestures, json!({"op":"reset_gestures"})),
        ] {
            assert_eq!(to_value(request).unwrap(), expected);
        }
        assert!(checked_id("left.pinch_12-down".into()).is_ok());
        for invalid in [String::new(), "a".repeat(49), "X".into(), "a/b".into()] {
            assert!(checked_id(invalid).is_err());
        }
    }

    #[test]
    fn routes_can_be_cleared_but_not_duplicated_or_self_connected() {
        let route = |targets| routing_request("demo".into(), "hold".into(), targets);
        assert_eq!(
            to_value(route(vec![]).unwrap()).unwrap()["targets"],
            json!([])
        );
        assert!(route(vec!["steamvr.left".into(), "steamvr.left".into()]).is_err());
        assert!(route(vec!["module:demo:hold".into()]).is_err());
        assert!(route(vec!["module:demo2:port:extra".into()]).is_err());
        assert!(route((0..13).map(|i| format!("module:other:in{i}")).collect()).is_err());
    }

    #[test]
    fn status_roundtrips_module_outputs_and_runtime_errors() {
        let snapshot = json!({
            "modules": [{
                "id":"demo", "name":"手势模块", "builtin":false, "enabled":true, "error":null,
                "inputs":[{"id":"pose","name":"手部位姿","kind":"pose"}],
                "outputs":[{"id":"up","name":"上滑","kind":"button","targets":["steamvr.hmd"],"active":true,"value":1.0}]
            }],
            "destinations":[{"id":"steamvr.hmd","name":"SteamVR · 头显","kinds":["button","trigger","joystick","trackpad","pose"]}],
            "restart_required":true,
            "error":"模块导入失败"
        });
        let parsed: Gestures = serde_json::from_value(snapshot.clone()).unwrap();
        assert_eq!(to_value(parsed).unwrap(), snapshot);
    }
}
