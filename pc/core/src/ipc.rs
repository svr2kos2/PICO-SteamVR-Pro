//! One newline-terminated JSON command per connection. The pipe is a local
//! control surface only. Never route media through the UI.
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
    Status,
    StartStream,
    StopStream,
    SetVideo(crate::settings::Video),
    SetInputSharing { enabled: bool },
    SetAudio(Audio),
}

fn dispatch(data: &[u8], audio: &mut Audio, path: &Path, stream: &mut Controller) -> Value {
    let Ok(req) = serde_json::from_slice::<Request>(data) else {
        return json!({"ok":false,"error":"无法识别控制面板命令。"});
    };
    let inventory = endpoints::scan().unwrap_or_else(|e| {
        eprintln!("audio endpoint query: {e}");
        Default::default()
    });
    let result = match req {
        Request::Status => Ok(()),
        Request::SetAudio(next) => audio
            .update(next, &inventory.devices, &inventory.outputs, path)
            .map(|()| stream.audio().configure(audio.clone()))
            .map_err(|e| e.to_string()),
        Request::StartStream => stream.start().map_err(|e| e.to_string()),
        Request::SetVideo(next) => stream.save_video(next),
        Request::SetInputSharing { enabled } => stream.save_sharing(enabled),
        Request::StopStream => {
            stream.stop();
            Ok(())
        }
    };
    if let Err(reason) = result {
        return json!({"ok":false,"error":reason});
    }
    let active = stream.status();
    let sound = stream.audio().status();
    json!({"ok":true,"status":{
        "phase":active.phase,"peer":active.peer,"devices":inventory.devices,"outputs":inventory.outputs,
        "stream":active,"video":stream.video(),
        "share_inputs":stream.share_inputs(),"sharing_error":stream.sharing_error(),
        "downlink":audio.downlink,"uplink":audio.uplink,"device_id":audio.device_id,
        "output_id":audio.output_id,"mic_source":audio.mic_source,
        "active_audio":sound.active_audio,"audio_error":sound.audio_error,
        "downlink_active":sound.downlink_active,"uplink_active":sound.uplink_active
    }})
}

async fn respond(
    mut pipe: NamedPipeServer,
    audio: &mut Audio,
    path: &Path,
    stream: &mut Controller,
) -> io::Result<()> {
    let mut line = Vec::new();
    BufReader::new((&mut pipe).take(LIMIT))
        .read_until(b'\n', &mut line)
        .await?;
    if !line.ends_with(b"\n") {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = serde_json::to_vec(&dispatch(&line, audio, path, stream))?;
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

async fn listen(name: &str, path: &Path, managed: bool) -> io::Result<()> {
    let acl = local_acl()?;
    let mut pending = instance(name, &acl, true)?;
    let mut audio = Audio::load(path)?;
    let mut stream = Controller::new(path.with_file_name("video-v1.json"), managed, audio.clone());
    println!("READY {name}");
    loop {
        pending.connect().await?;
        let pipe = std::mem::replace(&mut pending, instance(name, &acl, false)?);
        match timeout(
            Duration::from_secs(1),
            respond(pipe, &mut audio, path, &mut stream),
        )
        .await
        {
            Ok(Ok(_)) => (),
            Ok(Err(e)) => eprintln!("panel disconnected: {e}"),
            Err(_) => eprintln!("panel request timed out"),
        }
    }
}

/// A managed child must not start listening until its owner has attached the
/// Windows job. Closing the private input pipe requests an orderly shutdown.
fn owner_signal(
    mut input: impl io::Read + Send + 'static,
) -> io::Result<tokio::sync::oneshot::Receiver<()>> {
    let mut token = [0_u8; 1];
    input.read_exact(&mut token)?;
    if token != [1] {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid owner handshake",
        ));
    }
    let (stop, signal) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("core-owner".into())
        .spawn(move || {
            // There are no commands on this channel after the startup byte.
            // EOF, a broken writer or any further input ends this process.
            let _ = input.read(&mut token);
            let _ = stop.send(());
        })?;
    Ok(signal)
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
        return runtime.block_on(listen(NAME, &path, false));
    }
    let stop = owner_signal(io::stdin())?;
    let pipe_name = format!("{NAME}.{}", std::process::id());
    runtime.block_on(async {
        tokio::select! {
            biased;
            _ = stop => Ok(()),
            result = listen(&pipe_name, &path,true) => result,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::windows::named_pipe::ClientOptions;

    #[test]
    fn managed_core_requires_a_grant_and_stops_at_eof() {
        assert!(owner_signal(io::empty()).is_err());
        assert!(owner_signal(&[0_u8][..]).is_err());
        let stop = owner_signal(&[1_u8][..]).unwrap();
        stop.blocking_recv().unwrap();
    }
    async fn exchange(name: &str, data: &[u8]) -> io::Result<Value> {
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
        let job = tokio::spawn(async move { listen(&n, &p, false).await });
        tokio::task::yield_now().await;
        assert!(instance(&name, &local_acl()?, true).is_err());
        let r = exchange(&name, b"{\"op\":\"status\"}\n").await?;
        assert_eq!(r["status"]["uplink_active"], false);
        assert_eq!(r["status"]["downlink"], true);
        assert!(r["status"]["outputs"].is_array());
        assert!(r["status"]["output_id"].is_null());
        assert!(r["status"]["active_audio"].is_null());
        assert_eq!(r["status"]["mic_source"], "UNPROCESSED");
        assert_eq!(r["status"]["video"]["scale"], 100);
        assert_eq!(r["status"]["phase"], "idle");
        assert!(r["status"]["stream"].get("code").is_none());
        assert_eq!(r["status"]["share_inputs"], false);
        assert!(r["status"]["sharing_error"].is_null());
        let sharing =
            |enabled: bool| format!("{{\"op\":\"set_input_sharing\",\"enabled\":{enabled}}}\n");
        let enabled = exchange(&name, sharing(true).as_bytes()).await?;
        assert_eq!(enabled["status"]["share_inputs"], true);
        assert_eq!(enabled["status"]["phase"], "idle");
        assert!(enabled["status"]["sharing_error"].is_null());
        let saved = || Controller::new(dir.join("video-v1.json"), false, Audio::default());
        assert!(saved().share_inputs());
        assert!(!dir.join("video-v1.json").exists());
        let change = |scale: u16| {
            format!(
                r#"{{"op":"set_video","scale":{scale},"foveated":true,"inner":87,"outer":41,"preset":3,"mbps":120}}"#
            ) + "\n"
        };
        assert_eq!(exchange(&name, change(149).as_bytes()).await?["ok"], false);
        let video = exchange(&name, change(250).as_bytes()).await?;
        assert!(video["status"]["video"].get("eye_tracking").is_none());
        assert!(video["status"]["video"].get("quad_rules").is_none());
        assert!(video["status"]["video"].get("openvr_gaze").is_none());
        assert_eq!(video["status"]["share_inputs"], true);
        assert_eq!(video["status"]["video"]["scale"], 250);
        assert_eq!(video["status"]["video"]["inner"], 87);
        assert_eq!(video["status"]["video"]["outer"], 41);
        assert_eq!(
            crate::settings::Video::load(&dir.join("video-v1.json"))?.scale,
            250
        );
        assert!(!path.exists());
        let disabled = exchange(&name, sharing(false).as_bytes()).await?;
        assert_eq!(disabled["status"]["share_inputs"], false);
        assert!(!saved().share_inputs());
        assert_eq!(saved().video().scale, 250);
        let prefs = dir.join("settings-v1.json");
        std::fs::write(&prefs, b"{malformed")?;
        assert!(!saved().share_inputs());
        std::fs::remove_file(&prefs)?;
        std::fs::create_dir(&prefs)?;
        let failed = exchange(&name, sharing(true).as_bytes()).await?;
        assert_eq!(failed["ok"], false);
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
