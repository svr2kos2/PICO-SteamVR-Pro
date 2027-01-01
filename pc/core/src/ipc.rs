//! One newline-terminated JSON command per connection. Only subscriptions
//! keep sending replies until the client disconnects. The pipe is a local
//! control surface only. Never route media through the UI.
mod owner;

use crate::{audio::Audio, endpoints, stream::Controller};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    ptr,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::windows::named_pipe::{NamedPipeServer, ServerOptions},
    time::timeout,
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SDDL_REVISION_1,
        },
        GetTokenInformation, SECURITY_ATTRIBUTES, SECURITY_MAX_SID_SIZE, TOKEN_QUERY, TOKEN_USER,
        TokenUser,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

pub const NAME: &str = r"\\.\pipe\PSVRP.Pro.Core.v1";
const LIMIT: u64 = 8192;

#[repr(C)]
struct UserInfo {
    header: TOKEN_USER,
    storage: [u8; SECURITY_MAX_SID_SIZE as usize],
}

/// DACL for the actual token user, including when the owner is Administrators.
fn local_acl() -> io::Result<Vec<u16>> {
    // SAFETY: token handle is owned until the SID has been copied into SDDL.
    // The aligned buffer has space for the maximum Windows user SID.
    unsafe {
        let mut raw = ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = OwnedHandle::from_raw_handle(raw);
        let mut info = UserInfo {
            header: TOKEN_USER::default(),
            storage: [0; SECURITY_MAX_SID_SIZE as usize],
        };
        let mut len = 0;
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            ptr::from_mut(&mut info).cast(),
            size_of::<UserInfo>() as u32,
            &mut len,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut sid = ptr::null_mut();
        if ConvertSidToStringSidW(info.header.User.Sid, &mut sid) == 0 {
            return Err(io::Error::last_os_error());
        }
        let id = windows::core::PWSTR(sid).to_string();
        LocalFree(sid.cast());
        Ok(format!("D:P(A;;GA;;;{})", id.map_err(io::Error::other)?)
            .encode_utf16()
            .chain(Some(0))
            .collect())
    }
}

fn instance(name: &str, acl: &[u16], first: bool) -> io::Result<NamedPipeServer> {
    // SAFETY: acl is NUL-terminated by local_acl. The security descriptor and
    // attributes are live until CreateNamedPipe returns, then may be freed.
    unsafe {
        let mut sd = ptr::null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            acl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            ptr::null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        let server = ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(name, ptr::from_mut(&mut sa).cast());
        LocalFree(sd);
        server
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    PanelOwner {
        nonce: String,
        action: owner::Action,
    },
    Status,
    WatchStream,
    WatchInputs,
    StartStream,
    StopStream,
    SetLab(crate::stream::lab::Settings),
    SetVideo(crate::settings::Video),
    SetDial(crate::settings::Dial),
    SetFace(crate::face::Settings),
    FacePreview,
    ConfigureHeadset {},
    RebindHeadset {},
    SetHomeCapture {
        enabled: bool,
    },
    SetPassthrough {
        enabled: bool,
        arms: bool,
        protect_overlay: bool,
        // Keep newer preferences intact when a legacy panel sends a partial update.
        projection_correction: Option<bool>,
        vrchat_osc: Option<bool>,
    },
    HeadsetControl {
        action: u8,
    },
    SetInputSharing {
        enabled: bool,
    },
    SetAutoWirelessAdb {
        enabled: bool,
    },
    EnableWirelessAdb {},
    SetListenInterface {
        id: String,
    },
    SetPrivateSteamvr {
        enabled: bool,
    },
    SetIndexFusion {
        enabled: bool,
    },
    SetFusionPreset {
        preset: String,
    },
    SetAlignment {
        enabled: bool,
    },
    AlignmentDetails {
        target: String,
    },
    ManualCalibration {
        change: crate::alignment::ManualChange,
    },
    AlignmentAction {
        action: crate::alignment::Action,
        target: Option<String>,
        name: Option<String>,
    },
    ImportGesture {
        path: std::path::PathBuf,
    },
    RemoveGesture {
        id: String,
    },
    EnableGesture {
        id: String,
        enabled: bool,
    },
    BindGesture {
        id: String,
        output: String,
        targets: Vec<String>,
    },
    ResetGestures,
    SetOpenxrRotation {
        enabled: bool,
    },
    SetAudio(Audio),
}

fn dispatch(
    req: Request,
    audio: &mut Audio,
    path: &Path,
    stream: &mut Controller,
    panel: Option<&mut owner::Panel>,
) -> Value {
    if let Request::PanelOwner { nonce, action } = req {
        return match panel
            .ok_or("此核心不支持控制面板交接。")
            .and_then(|owner| owner.command(&nonce, action))
        {
            Ok(()) => json!({"ok":true}),
            Err(error) => json!({"ok":false,"error":error}),
        };
    }
    // Don't enumerate audio endpoints on each frame of an open preview.
    if matches!(req, Request::FacePreview) {
        return json!({"ok":true,"status":stream.face().preview()});
    }
    let inventory = endpoints::scan().unwrap_or_else(|e| {
        eprintln!("audio endpoint query: {e}");
        Default::default()
    });
    let mut alignment = None;
    let result = match req {
        Request::Status => Ok(()),
        Request::SetAudio(next) => audio
            .update(next, &inventory.devices, &inventory.outputs, path)
            .map(|()| stream.audio().configure(audio.clone()))
            .map_err(|e| e.to_string()),
        Request::StartStream => stream.start().map_err(|e| e.to_string()),
        Request::SetLab(next) => stream.set_lab(next),
        Request::SetVideo(next) => stream.save_video(next),
        Request::SetDial(next) => stream.save_dial(next),
        Request::SetFace(next) => stream.save_face(next),
        Request::PanelOwner { .. }
        | Request::FacePreview
        | Request::WatchStream
        | Request::WatchInputs => unreachable!(),
        Request::ConfigureHeadset {} => stream.configure_headset(),
        Request::RebindHeadset {} => stream.rebind_headset(),
        Request::SetHomeCapture { enabled } => stream.set_home_capture(enabled),
        Request::SetPassthrough {
            enabled,
            arms,
            protect_overlay,
            projection_correction,
            vrchat_osc,
        } => stream.set_passthrough(crate::settings::Passthrough {
            enabled,
            arms,
            protect_overlay,
            projection_correction: projection_correction
                .unwrap_or_else(|| stream.passthrough().projection_correction),
            vrchat_osc: vrchat_osc.unwrap_or_else(|| stream.passthrough().vrchat_osc),
        }),
        Request::HeadsetControl { action } => stream.headset_control(action),
        Request::SetInputSharing { enabled } => stream.save_sharing(enabled),
        Request::SetAutoWirelessAdb { enabled } => stream.set_auto_wireless_adb(enabled),
        Request::EnableWirelessAdb {} => stream.enable_wireless_adb(),
        Request::SetListenInterface { id } => stream.save_listen_interface(id),
        Request::SetPrivateSteamvr { enabled } => stream.save_private_steamvr(enabled),
        Request::SetIndexFusion { enabled } => stream.save_index_fusion(enabled),
        Request::SetFusionPreset { preset } => stream.save_fusion_preset(preset),
        Request::SetAlignment { enabled } => stream.save_alignment(enabled),
        Request::ManualCalibration { change } => stream.manual_calibration(change),
        Request::AlignmentDetails { target } => stream
            .alignment_snapshot(&target)
            .map(|a| alignment = Some(a)),
        Request::AlignmentAction {
            action,
            target,
            name,
        } => stream.alignment_action(action, target.as_deref(), name.as_deref()),
        Request::ImportGesture { path } => stream.gestures.import(&path),
        Request::RemoveGesture { id } => stream.gestures.remove(&id),
        Request::EnableGesture { id, enabled } => stream.gestures.enable(&id, enabled),
        Request::BindGesture {
            id,
            output,
            targets,
        } => stream.gestures.bind(&id, output, targets),
        Request::ResetGestures => stream.gestures.reset(),
        Request::SetOpenxrRotation { enabled: true } => Ok(()),
        Request::SetOpenxrRotation { enabled: false } => {
            Err("AADT 串流需要 OpenXR 旋转重投影。".to_string())
        }
        Request::StopStream => {
            stream.stop();
            Ok(())
        }
    };
    if let Err(reason) = result {
        return json!({"ok":false,"error":reason});
    }
    let (active, network) = stream.panel_status();
    let sound = stream.audio().status();
    json!({"ok":true,"status":{
        "phase":active.phase,"peer":active.peer,"devices":inventory.devices,"outputs":inventory.outputs,
        "network":network,"stream":active,"lab":stream.lab(),"video":stream.video(),"dial":stream.dial(),
        "capture":stream.capture(),"passthrough":stream.passthrough(),
        "face":stream.face().status(),
        "headset_setup":stream.headset_setup(),
        "wireless_adb":stream.wireless_status(),
        "gestures":stream.gestures.status(),
        "openxr_rotation":stream.openxr_rotation(),
        "private_steamvr":stream.private_steamvr(),
        "index_fusion":stream.index_fusion(),
        "fusion_preset":stream.fusion_preset(),
        "fusion_presets":stream.fusion_presets(),
        "alignment":alignment.unwrap_or_else(||stream.alignment_status()),
        "share_inputs":stream.share_inputs(),"sharing_error":stream.sharing_error(),
        "downlink":audio.downlink,"uplink":audio.uplink,"device_id":audio.device_id,
        "output_id":audio.output_id,"mic_source":audio.mic_source,
        "active_audio":sound.active_audio,"audio_error":sound.audio_error,
        "downlink_active":sound.downlink_active,"uplink_active":sound.uplink_active
    }})
}

async fn watch<T: Clone + serde::Serialize>(
    mut pipe: NamedPipeServer,
    mut updates: tokio::sync::watch::Receiver<T>,
) -> io::Result<()> {
    loop {
        // Drop the watch guard before serialization or any await.
        let sample = updates.borrow_and_update().clone();
        let mut bytes = serde_json::to_vec(&sample)?;
        bytes.push(b'\n');
        timeout(Duration::from_secs(2), pipe.write_all(&bytes)).await??;
        tokio::select! {
            _ = pipe.read_u8() => return Ok(()),
            changed = updates.changed() => if changed.is_err() { return Ok(()); },
        }
    }
}

async fn respond(
    mut pipe: NamedPipeServer,
    audio: &mut Audio,
    path: &Path,
    stream: &mut Controller,
    panel: Option<&mut owner::Panel>,
) -> io::Result<()> {
    let mut line = Vec::new();
    BufReader::new((&mut pipe).take(LIMIT))
        .read_until(b'\n', &mut line)
        .await?;
    if !line.ends_with(b"\n") {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let reply = match serde_json::from_slice(&line) {
        Ok(Request::WatchStream) => {
            if let Some(updates) = stream.subscribe() {
                tokio::spawn(watch(pipe, updates));
            }
            return Ok(());
        }
        Ok(Request::WatchInputs) => {
            if let Some(updates) = stream.subscribe_inputs() {
                tokio::spawn(watch(pipe, updates));
            }
            return Ok(());
        }
        Ok(req) => dispatch(req, audio, path, stream, panel),
        Err(_) => json!({"ok":false,"error":"无法识别控制面板命令。"}),
    };
    let mut bytes = serde_json::to_vec(&reply)?;
    bytes.push(b'\n');
    pipe.write_all(&bytes).await?;
    pipe.flush().await?;
    // A client closes after the reply. Keep the instance alive long enough for
    // it to drain without making the next command wait on that client.
    tokio::spawn(async move {
        let _ = timeout(Duration::from_secs(1), pipe.read_u8()).await;
    });
    Ok(())
}

async fn listen(
    name: &str,
    path: &Path,
    managed: bool,
    mut panel: Option<owner::Panel>,
) -> io::Result<()> {
    let acl = local_acl()?;
    let mut pending = instance(name, &acl, true)?;
    let mut audio = Audio::load(path)?;
    let mut stream = Controller::new(path.with_file_name("video-v1.json"), managed, audio.clone());
    println!("READY {name}");
    let mut usb = tokio::time::interval(Duration::from_secs(3));
    usb.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut performance = tokio::time::interval(Duration::from_secs(1));
    performance.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut inputs = tokio::time::interval(Duration::from_millis(50));
    inputs.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            connected = pending.connect() => connected?,
            _ = inputs.tick(), if stream.watching_inputs() => {
                stream.publish_inputs();
                continue;
            }
            _ = performance.tick() => {
                stream.publish_performance();
                continue;
            }
            _ = usb.tick(), if stream.auto_wireless_adb() => {
                stream.poll_wireless_adb();
                continue;
            }
        }
        let pipe = std::mem::replace(&mut pending, instance(name, &acl, false)?);
        match timeout(
            Duration::from_secs(1),
            respond(pipe, &mut audio, path, &mut stream, panel.as_mut()),
        )
        .await
        {
            Ok(Ok(_)) => (),
            Ok(Err(e)) => eprintln!("panel disconnected: {e}"),
            Err(_) => eprintln!("panel request timed out"),
        }
        // Once accepted, stop even if the client disconnected before reading
        // the reply. Drop the stream and join its worker before the job handle.
        if panel.as_ref().is_some_and(|owner| owner.stopping) {
            return Ok(());
        }
    }
}

pub fn serve(state_dir: Option<PathBuf>, managed: bool) -> io::Result<()> {
    let dir = state_dir
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(|v| PathBuf::from(v).join("PSVRP-Pro")))
        .ok_or(io::ErrorKind::NotFound)?;
    let path = dir.join("audio-v1.json");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    if !managed {
        return runtime.block_on(listen(NAME, &path, false, None));
    }
    let pipe_name = format!("{NAME}.{}", std::process::id());
    match owner::grant(io::stdin())? {
        owner::Grant::Legacy(stop) => runtime.block_on(async {
            tokio::select! {
                biased;
                _ = stop => Ok(()),
                result = listen(&pipe_name, &path, true, None) => result,
            }
        }),
        owner::Grant::Named(panel) => {
            runtime.block_on(listen(&pipe_name, &path, true, Some(panel)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::windows::named_pipe::ClientOptions;

    pub(super) async fn exchange(name: &str, data: &[u8]) -> io::Result<Value> {
        let mut client = ClientOptions::new().open(name)?;
        client.write_all(data).await?;
        let mut line = Vec::new();
        BufReader::new(client).read_until(b'\n', &mut line).await?;
        Ok(serde_json::from_slice(&line)?)
    }
    #[tokio::test(flavor = "current_thread")]
    async fn repeated_requests_and_isolated_settings() -> io::Result<()> {
        let name = format!(r"\\.\pipe\PSVRP.Pro.Test.{}", std::process::id());
        let dir = std::env::temp_dir().join(format!("psvrp-ipc-{}", std::process::id()));
        let path = dir.join("audio-v1.json");
        assert!(!path.exists());
        let n = name.clone();
        let p = path.clone();
        let job = tokio::spawn(async move { listen(&n, &p, false, None).await });
        tokio::task::yield_now().await;
        assert!(instance(&name, &local_acl()?, true).is_err());
        let mut subscription = ClientOptions::new().open(&name)?;
        subscription
            .write_all(b"{\"op\":\"watch_stream\"}\n")
            .await?;
        let mut feed = BufReader::new(subscription);
        let mut initial = String::new();
        timeout(Duration::from_secs(2), feed.read_line(&mut initial)).await??;
        let initial: Value = serde_json::from_str(&initial)?;
        assert_eq!(initial["phase"], "idle");
        assert!(initial.get("devices").is_none());
        // Holding the subscription must not block commands or ownership changes.
        for action in ["attach", "detach", "stop"] {
            let command = json!({"op":"panel_owner","action":action,"nonce":"00".repeat(16)});
            let reply = exchange(&name, format!("{command}\n").as_bytes()).await?;
            assert_eq!(reply["ok"], false);
            assert!(reply["error"].is_string());
        }
        let r = exchange(&name, b"{\"op\":\"status\"}\n").await?;
        let base = r["status"]["lab"].clone();
        assert_eq!(base, json!({"flags":27,"gaze_steps":1}));
        for flags in [1, 4, 32, 48, 64, 0] {
            let gaze_steps = if flags == 0 { 0 } else { 1 };
            let cmd = json!({"op":"set_lab","flags":flags,"gaze_steps":gaze_steps});
            let reply = exchange(&name, format!("{cmd}\n").as_bytes()).await?;
            assert_eq!(reply["ok"], flags == 1 || flags == 0);
            if flags == 1 || flags == 0 {
                assert_eq!(
                    reply["status"]["lab"],
                    json!({"flags":flags,"gaze_steps":gaze_steps})
                );
                assert_eq!(reply["status"]["video"], r["status"]["video"]);
            }
        }
        let mut reset = base.clone();
        reset["op"] = "set_lab".into();
        let reply = exchange(&name, format!("{reset}\n").as_bytes()).await?;
        assert_eq!(reply["status"]["lab"], base);
        assert_eq!(
            r["status"]["dial"],
            json!({"enabled":true,"rotation":"passthrough","press":"off"})
        );
        assert_eq!(r["status"]["capture"], json!({"settings":0,"home":false}));
        assert_eq!(
            r["status"]["passthrough"],
            json!({"enabled":false,"arms":false,"protect_overlay":false,"projection_correction":false,"vrchat_osc":false})
        );
        assert_eq!(
            r["status"]["stream"].get("headset_input"),
            Some(&Value::Null)
        );
        assert_eq!(
            r["status"]["headset_setup"],
            json!({
                "busy":false,"rebind":false,"arm_sync_busy":false,"arm_sync_pending":false,"can_configure":false,
                "message":null,"error":null,"arm_sync_error":null,"arm_sync_needs_adb":false
            })
        );
        assert_eq!(r["status"]["stream"]["passthrough_supported"], false);
        assert_eq!(
            r["status"]["stream"].get("projection_mode"),
            Some(&Value::Null)
        );
        assert_eq!(r["status"]["uplink_active"], false);
        let face = &r["status"]["face"];
        assert_eq!(face["state"], "off");
        assert_eq!(face["settings"]["output"], "vrchat");
        assert!(face.get("blob").is_none());
        let mut request = face["settings"].clone();
        request["op"] = json!("set_face");
        request["output"] = json!("paused");
        request["enabled"] = json!(true);
        request["direct_gaze"] = json!(false);
        let change = |v: &Value| format!("{v}\n");
        let reply = exchange(&name, change(&request).as_bytes()).await?;
        assert_eq!(reply["ok"], true);
        assert_eq!(reply["status"]["face"]["state"], "disconnected");
        assert_eq!(reply["status"]["face"]["settings"]["direct_gaze"], false);
        assert_eq!(reply["status"]["uplink_active"], false);
        request["gain_up"] = json!(301);
        let invalid = exchange(&name, change(&request).as_bytes()).await?;
        assert_eq!(invalid["ok"], false);
        let preview = exchange(&name, b"{\"op\":\"face_preview\"}\n").await?;
        assert_eq!(preview["status"], json!({"blob":[], "pitch":0, "yaw":0}));
        let face_path = dir.join("face-v1.json");
        let saved: Value = serde_json::from_slice(&std::fs::read(&face_path)?)?;
        assert_eq!(saved, reply["status"]["face"]["settings"]);
        std::fs::remove_file(face_path)?;
        assert_eq!(r["status"]["downlink"], true);
        assert!(r["status"]["outputs"].is_array());
        assert!(r["status"]["output_id"].is_null());
        assert!(r["status"]["active_audio"].is_null());
        assert_eq!(r["status"]["mic_source"], "UNPROCESSED");
        assert_eq!(r["status"]["video"]["scale"], 200);
        assert_eq!(r["status"]["video"]["legend_plus"], true);
        assert_eq!(r["status"]["video"]["render_size"], 5184);
        assert_eq!(r["status"]["video"]["mbps"], 600);
        assert_eq!(r["status"]["video"]["codec"], "avc");
        assert_eq!(r["status"]["video"]["preset"], 1);
        assert_eq!(r["status"]["stream"]["hevc_supported"], false);
        assert_eq!(r["status"]["video"]["foveated"], true);
        assert_eq!(r["status"]["video"]["quad_views"], false);
        assert!(r["status"]["video"].get("narrow_focus").is_none());
        assert_eq!(r["status"]["phase"], "idle");
        assert!(r["status"]["stream"].get("code").is_none());
        assert_eq!(r["status"]["share_inputs"], false);
        assert_eq!(
            r["status"]["wireless_adb"],
            json!({"automatic":false,"busy":false,"message":null,"error":null})
        );
        assert_eq!(r["status"]["openxr_rotation"], true);
        assert_eq!(r["status"]["private_steamvr"], false);
        assert_eq!(r["status"]["network"]["selected"], Value::Null);
        assert!(r["status"]["network"]["adapters"].is_array());
        assert_eq!(r["status"]["index_fusion"], false);
        assert_eq!(r["status"]["fusion_preset"], "off");
        assert_eq!(
            r["status"]["stream"].get("fusion_preset"),
            Some(&Value::Null)
        );
        for preset in r["status"]["fusion_presets"].as_array().unwrap() {
            assert!(preset["name"].is_string());
            assert!(!matches!(
                preset["id"].as_str().unwrap(),
                "" | "auto" | "off"
            ));
        }
        assert_eq!(r["status"]["stream"]["index_fusion"], Value::Null);
        assert_eq!(
            r["status"]["stream"].get("private_steamvr"),
            Some(&Value::Null)
        );
        assert_eq!(r["status"]["stream"]["rotation_supported"], false);
        assert!(r["status"].get("peripheral_vrs").is_none());
        assert_eq!(r["status"]["stream"]["vrs_supported"], false);
        assert!(r["status"]["sharing_error"].is_null());
        let rotation =
            |enabled: bool| format!("{{\"op\":\"set_openxr_rotation\",\"enabled\":{enabled}}}\n");
        let sharing =
            |enabled: bool| format!("{{\"op\":\"set_input_sharing\",\"enabled\":{enabled}}}\n");
        let private =
            |enabled: bool| format!("{{\"op\":\"set_private_steamvr\",\"enabled\":{enabled}}}\n");
        let fusion =
            |enabled: bool| format!("{{\"op\":\"set_index_fusion\",\"enabled\":{enabled}}}\n");
        let preset = |id: &str| format!("{{\"op\":\"set_fusion_preset\",\"preset\":\"{id}\"}}\n");
        for invalid in [
            r#"{"op":"configure_headset"}"#,
            r#"{"op":"set_auto_wireless_adb"}"#,
            r#"{"op":"set_auto_wireless_adb","enabled":1}"#,
            r#"{"op":"enable_wireless_adb","address":"127.0.0.1:5555"}"#,
            r#"{"op":"enable_wireless_adb","port":5001}"#,
            r#"{"op":"rebind_headset"}"#,
            r#"{"op":"rebind_headset","auto":true}"#,
            r#"{"op":"set_headset_setup","auto":true}"#,
            r#"{"op":"set_home_capture","enabled":1}"#,
            r#"{"op":"set_passthrough","enabled":true}"#,
            r#"{"op":"set_passthrough","enabled":false}"#,
            r#"{"op":"set_passthrough","enabled":true,"arms":true,"protect_overlay":1}"#,
            r#"{"op":"set_passthrough","enabled":true,"arms":true,"protect_overlay":true,"projection_correction":1}"#,
            r#"{"op":"headset_control","action":32}"#,
            r#"{"op":"headset_control","action":33}"#,
            r#"{"op":"headset_control","action":34}"#,
            r#"{"op":"headset_control","action":-1}"#,
            r#"{"op":"set_dial","enabled":true,"rotation":"system_volume","press":"off"}"#,
            r#"{"op":"set_dial","enabled":true,"rotation":"volume","press":"game_key"}"#,
            r#"{"op":"set_dial","enabled":true,"rotation":"volume","press":"off","settings":19}"#,
            r#"{"op":"set_dial","enabled":true,"rotation":"volume"}"#,
            r#"{"op":"set_index_fusion","enabled":true,"left":"LHR-00000001"}"#,
            r#"{"op":"set_fusion_preset","preset":"auto","enabled":true}"#,
            r#"{"op":"set_fusion_preset","preset":true}"#,
            r#"{"op":"set_fusion_preset"}"#,
            r#"{"op":"set_fusion_preset","preset":"../unknown"}"#,
            r#"{"op":"set_listen_interface"}"#,
            r#"{"op":"set_listen_interface","id":"unknown"}"#,
            r#"{"op":"set_listen_interface","id":null}"#,
            r#"{"op":"set_private_steamvr"}"#,
            r#"{"op":"set_private_steamvr","enabled":1}"#,
            r#"{"op":"set_private_steamvr","enabled":true,"restart":true}"#,
        ] {
            assert_eq!(
                exchange(&name, format!("{invalid}\n").as_bytes()).await?["ok"],
                false
            );
        }
        for enabled in [false, true] {
            let retired = format!("{{\"op\":\"set_peripheral_vrs\",\"enabled\":{enabled}}}\n");
            assert_eq!(exchange(&name, retired.as_bytes()).await?["ok"], false);
        }
        assert!(!dir.join("settings-v1.json").exists());
        let enabled = exchange(&name, sharing(true).as_bytes()).await?;
        assert_eq!(enabled["status"]["share_inputs"], true);
        assert_eq!(enabled["status"]["phase"], "idle");
        assert!(enabled["status"]["sharing_error"].is_null());
        let saved = || Controller::new(dir.join("video-v1.json"), false, Audio::default());
        if let Some(adapter) = r["status"]["network"]["adapters"].get(0) {
            let cmd = json!({"op":"set_listen_interface","id":adapter["id"]});
            let reply = exchange(&name, format!("{cmd}\n").as_bytes()).await?;
            assert_eq!(reply["status"]["network"]["selected"]["id"], adapter["id"]);
            assert_eq!(json!(saved().network().selected)["id"], adapter["id"]);
            let cmd = json!({"op":"set_listen_interface","id":""});
            let reply = exchange(&name, format!("{cmd}\n").as_bytes()).await?;
            assert_eq!(reply["ok"], true);
            assert!(saved().network().selected.is_none());
        }
        assert!(saved().share_inputs());
        let dial = exchange(&name, b"{\"op\":\"set_dial\",\"enabled\":false,\"rotation\":\"brightness\",\"press\":\"passthrough_toggle\"}\n").await?;
        let expected = json!({"enabled":true,"rotation":"brightness","press":"passthrough_toggle"});
        assert_eq!(dial["status"]["dial"], expected);
        assert_eq!(json!(saved().dial()), expected);
        let press = exchange(&name, b"{\"op\":\"headset_control\",\"action\":18}\n").await?;
        assert_eq!(
            press["status"]["capture"],
            json!({"settings":18,"home":false})
        );
        let home = exchange(&name, b"{\"op\":\"set_home_capture\",\"enabled\":true}\n").await?;
        assert_eq!(
            home["status"]["capture"],
            json!({"settings":18,"home":true})
        );
        assert_eq!(json!(saved().capture()), home["status"]["capture"]);
        for (enabled, arms, correction, expected) in [
            (true, false, None, false),
            (false, true, Some(true), true),
            (true, true, None, true),
            (true, true, Some(false), false),
        ] {
            let mut pass = json!({"enabled":enabled,"arms":arms,"protect_overlay":true});
            let mut request = pass.clone();
            if let Some(value) = correction {
                request["projection_correction"] = json!(value);
                request["vrchat_osc"] = json!(value);
            }
            pass["projection_correction"] = json!(expected);
            pass["vrchat_osc"] = json!(expected);
            request["op"] = json!("set_passthrough");
            let response = exchange(&name, format!("{request}\n").as_bytes()).await?;
            assert_eq!(response["status"]["passthrough"], pass);
            assert_eq!(json!(saved().passthrough()), pass);
        }
        assert!(saved().share_inputs());
        let matched = exchange(&name, fusion(true).as_bytes()).await?;
        assert_eq!(matched["status"]["index_fusion"], true);
        assert_eq!(matched["status"]["fusion_preset"], "auto");
        assert_eq!(matched["status"]["alignment"]["enabled"], false);
        assert_eq!(matched["status"]["stream"]["index_fusion"], Value::Null);
        assert!(saved().index_fusion());
        let off = exchange(&name, preset("off").as_bytes()).await?;
        assert_eq!(off["status"]["index_fusion"], false);
        assert_eq!(off["status"]["fusion_preset"], "off");
        assert_eq!(saved().fusion_preset(), "off");
        let auto = exchange(&name, preset("auto").as_bytes()).await?;
        assert_eq!(auto["status"]["index_fusion"], true);
        assert_eq!(auto["status"]["fusion_preset"], "auto");
        assert_eq!(
            auto["status"]["fusion_presets"],
            r["status"]["fusion_presets"]
        );
        let selected = exchange(&name, private(true).as_bytes()).await?;
        assert_eq!(selected["status"]["index_fusion"], true);
        assert_eq!(exchange(&name, fusion(false).as_bytes()).await?["ok"], true);
        assert_eq!(exchange(&name, fusion(true).as_bytes()).await?["ok"], false);
        assert_eq!(
            exchange(&name, preset("auto").as_bytes()).await?["ok"],
            false
        );
        assert!(!saved().index_fusion());
        assert_eq!(saved().fusion_preset(), "off");
        assert_eq!(selected["ok"], true);
        assert_eq!(selected["status"]["private_steamvr"], true);
        assert_eq!(
            selected["status"]["stream"].get("private_steamvr"),
            Some(&Value::Null)
        );
        assert_eq!(selected["status"]["phase"], "idle");
        assert_eq!(selected["status"]["share_inputs"], true);
        assert_eq!(selected["status"]["video"], enabled["status"]["video"]);
        assert!(saved().private_steamvr());
        let denied = exchange(&name, rotation(false).as_bytes()).await?;
        assert_eq!(denied["ok"], false);
        let changed = exchange(&name, rotation(true).as_bytes()).await?;
        assert_eq!(changed["status"]["openxr_rotation"], true);
        assert_eq!(changed["status"]["share_inputs"], true);
        assert!(saved().openxr_rotation());
        assert!(saved().share_inputs());
        assert!(!dir.join("video-v1.json").exists());
        let change = |mbps: u16| {
            format!(
                r#"{{"op":"set_video","scale":200,"legend_plus":true,"foveated":true,"inner":100,"outer":40,"preset":1,"mbps":{mbps}}}"#
            ) + "\n"
        };
        assert_eq!(exchange(&name, change(19).as_bytes()).await?["ok"], false);
        let stale = change(250).replace("\"scale\"", "\"narrow_focus\":true,\"scale\"");
        assert_eq!(exchange(&name, stale.as_bytes()).await?["ok"], false);
        let video = exchange(&name, change(250).as_bytes()).await?;
        assert!(video["status"]["video"].get("narrow_focus").is_none());
        assert!(video["status"]["video"].get("eye_tracking").is_none());
        assert!(video["status"]["video"].get("quad_rules").is_none());
        assert!(video["status"]["video"].get("openvr_gaze").is_none());
        assert_eq!(video["status"]["share_inputs"], true);
        assert_eq!(video["status"]["openxr_rotation"], true);
        assert!(video["status"].get("peripheral_vrs").is_none());
        assert_eq!(video["status"]["video"]["scale"], 200);
        assert_eq!(video["status"]["video"]["inner"], 100);
        assert_eq!(video["status"]["video"]["outer"], 40);
        assert_eq!(video["status"]["video"]["render_size"], 5184);
        let mut tier = video["status"]["video"].clone();
        tier["op"] = "set_video".into();
        tier["render_size"] = 2592.into();
        // A mismatched density must not overwrite the previous save.
        let command = |value: &Value| format!("{value}\n");
        assert_eq!(
            exchange(&name, command(&tier).as_bytes()).await?["ok"],
            false
        );
        assert_eq!(saved().video().render_size, 5184);
        tier["outer"] = 60.into();
        tier["quad_views"] = true.into();
        let applied = exchange(&name, command(&tier).as_bytes()).await?;
        assert_eq!(applied["status"]["video"]["render_size"], 2592);
        assert_eq!(applied["status"]["video"]["quad_views"], true);
        assert!(saved().video().quad_views);
        assert_eq!(applied["status"]["video"]["mbps"], 250);
        assert_eq!(saved().video().render_size, 2592);
        // Live encoder choices are independent of the tier and total rate.
        tier["preset"] = 5.into();
        tier["codec"] = "hevc".into();
        let encoded = exchange(&name, command(&tier).as_bytes()).await?;
        assert_eq!(encoded["status"]["video"]["codec"], "hevc");
        assert_eq!(encoded["status"]["video"]["preset"], 5);
        assert_eq!(saved().video().codec, psvrp_protocol::Codec::Hevc);
        for (key, invalid) in [("codec", Value::from("vp9")), ("preset", Value::from(2))] {
            let mut unsupported = tier.clone();
            unsupported[key] = invalid;
            assert_eq!(
                exchange(&name, command(&unsupported).as_bytes()).await?["ok"],
                false
            );
            assert_eq!(saved().video().preset, 5);
            assert_eq!(saved().video().codec, psvrp_protocol::Codec::Hevc);
        }
        tier["render_size"] = 2600.into();
        assert_eq!(
            exchange(&name, command(&tier).as_bytes()).await?["ok"],
            false
        );
        assert_eq!(saved().video().render_size, 2592);
        assert_eq!(
            crate::settings::Video::load(&dir.join("video-v1.json"))?.mbps,
            250
        );
        assert!(!path.exists());
        let disabled = exchange(&name, sharing(false).as_bytes()).await?;
        assert_eq!(disabled["status"]["share_inputs"], false);
        assert_eq!(disabled["status"]["openxr_rotation"], true);
        assert_eq!(disabled["status"]["private_steamvr"], true);
        assert!(saved().private_steamvr());
        let user = exchange(&name, private(false).as_bytes()).await?;
        assert_eq!(user["status"]["private_steamvr"], false);
        assert!(!saved().private_steamvr());
        assert!(!saved().share_inputs());
        assert!(saved().openxr_rotation());
        assert_eq!(saved().video().mbps, 250);
        let prefs = dir.join("settings-v1.json");
        for legacy in [false, true] {
            let old = format!(
                r#"{{"share_inputs":true,"openxr_rotation":false,"peripheral_vrs":{legacy}}}"#
            );
            std::fs::write(&prefs, &old)?;
            let mut controller = saved();
            assert!(controller.share_inputs());
            assert!(!controller.private_steamvr());
            assert!(!controller.index_fusion());
            assert_eq!(std::fs::read_to_string(&prefs)?, old);
            controller.save_sharing(false).unwrap();
            let stored: Value = serde_json::from_slice(&std::fs::read(&prefs)?)?;
            assert_eq!(stored["share_inputs"], false);
            assert!(stored.get("peripheral_vrs").is_none());
        }
        std::fs::write(&prefs, br#"{"share_inputs":true}"#)?;
        assert!(saved().share_inputs());
        assert!(!saved().private_steamvr());
        assert!(saved().openxr_rotation());
        std::fs::write(&prefs, br#"{"share_inputs":true,"openxr_rotation":false}"#)?;
        assert!(saved().openxr_rotation());
        assert!(saved().share_inputs());
        std::fs::write(&prefs, b"{malformed")?;
        assert!(!saved().share_inputs());
        std::fs::remove_file(&prefs)?;
        std::fs::create_dir(&prefs)?;
        assert_eq!(
            exchange(&name, preset("auto").as_bytes()).await?["ok"],
            false
        );
        let unchanged = exchange(&name, b"{\"op\":\"status\"}\n").await?;
        assert_eq!(unchanged["status"]["fusion_preset"], "off");
        assert_eq!(unchanged["status"]["index_fusion"], false);
        assert_eq!(
            exchange(&name, private(true).as_bytes()).await?["ok"],
            false
        );
        assert_eq!(
            exchange(&name, b"{\"op\":\"status\"}\n").await?["status"]["private_steamvr"],
            false
        );
        let failed = exchange(&name, sharing(true).as_bytes()).await?;
        assert_eq!(failed["ok"], false);
        assert_eq!(
            exchange(&name, rotation(false).as_bytes()).await?["ok"],
            false
        );
        assert_eq!(
            exchange(&name, b"{\"op\":\"status\"}\n").await?["status"]["openxr_rotation"],
            true
        );
        assert_eq!(
            exchange(&name, b"{\"op\":\"status\"}\n").await?["status"]["share_inputs"],
            false
        );
        std::fs::remove_dir(&prefs)?;
        assert_eq!(exchange(&name, b"{\"op\":\"nope\"}\n").await?["ok"], false);
        let r = exchange(
            &name,
            b"{\"op\":\"set_audio\",\"downlink\":false,\"uplink\":false,\"device_id\":null,\"output_id\":null,\"mic_source\":\"VOICE_COMMUNICATION\"}\n",
        )
        .await?;
        assert_eq!(r["status"]["downlink"], false);
        assert_eq!(r["status"]["mic_source"], "VOICE_COMMUNICATION");
        assert!(r["status"]["audio_error"].is_null());
        assert!(!Audio::load(&path)?.downlink);
        job.abort();
        std::fs::remove_file(path)?;
        std::fs::remove_file(dir.join("video-v1.json"))?;
        std::fs::remove_dir(dir)
    }
}
