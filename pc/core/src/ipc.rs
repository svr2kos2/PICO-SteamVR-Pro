//! One newline-terminated JSON command per connection. The pipe is a local
//! control surface only. Never route media through the UI.
use crate::{audio::Audio, endpoints};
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
    SetAudio(Audio),
}

fn dispatch(data: &[u8], audio: &mut Audio, path: &Path) -> Value {
    let Ok(req) = serde_json::from_slice::<Request>(data) else {
        return json!({"ok":false,"error":"无法识别控制面板命令。"});
    };
    let devices = endpoints::scan().unwrap_or_else(|e| {
        eprintln!("audio endpoint query: {e}");
        Vec::new()
    });
    if let Request::SetAudio(next) = req
        && let Err(reason) = audio.update(next, &devices, path)
    {
        return json!({"ok":false,"error":reason});
    }
    // This process exposes preferences only until the authenticated headset
    // transport exists. A synthetic probe is deliberately not a live session.
    json!({"ok":true,"status":{
        "phase":"idle","peer":null,"devices":devices,
        "downlink":audio.downlink,"uplink":audio.uplink,"device_id":audio.device_id,
        "downlink_active":false,"uplink_active":false
    }})
}

async fn respond(mut pipe: NamedPipeServer, audio: &mut Audio, path: &Path) -> io::Result<()> {
    let mut line = Vec::new();
    BufReader::new((&mut pipe).take(LIMIT))
        .read_until(b'\n', &mut line)
        .await?;
    if !line.ends_with(b"\n") {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = serde_json::to_vec(&dispatch(&line, audio, path))?;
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

async fn listen(name: &str, path: &Path) -> io::Result<()> {
    let acl = local_acl()?;
    let mut pending = instance(name, &acl, true)?;
    let mut audio = Audio::load(path)?;
    println!("READY {name}");
    loop {
        pending.connect().await?;
        let pipe = std::mem::replace(&mut pending, instance(name, &acl, false)?);
        match timeout(Duration::from_secs(1), respond(pipe, &mut audio, path)).await {
            Ok(Ok(_)) => (),
            Ok(Err(e)) => eprintln!("panel disconnected: {e}"),
            Err(_) => eprintln!("panel request timed out"),
        }
    }
}

pub fn serve(state_dir: Option<PathBuf>) -> io::Result<()> {
    let dir = state_dir
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(|v| PathBuf::from(v).join("PSVRP-Pro")))
        .ok_or(io::ErrorKind::NotFound)?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(listen(NAME, &dir.join("audio-v1.json")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::windows::named_pipe::ClientOptions;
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
        let path = std::env::temp_dir().join(format!("psvrp-ipc-{}.json", std::process::id()));
        assert!(!path.exists());
        let n = name.clone();
        let p = path.clone();
        let job = tokio::spawn(async move { listen(&n, &p).await });
        tokio::task::yield_now().await;
        assert!(instance(&name, &local_acl()?, true).is_err());
        let r = exchange(&name, b"{\"op\":\"status\"}\n").await?;
        assert_eq!(r["status"]["uplink_active"], false);
        assert_eq!(r["status"]["downlink"], true);
        assert!(!path.exists());
        assert_eq!(exchange(&name, b"{\"op\":\"nope\"}\n").await?["ok"], false);
        let r = exchange(
            &name,
            b"{\"op\":\"set_audio\",\"downlink\":false,\"uplink\":false,\"device_id\":null}\n",
        )
        .await?;
        assert_eq!(r["status"]["downlink"], false);
        assert!(!Audio::load(&path)?.downlink);
        job.abort();
        std::fs::remove_file(path)
    }
}
