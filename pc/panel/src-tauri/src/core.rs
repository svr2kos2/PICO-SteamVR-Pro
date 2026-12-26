use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};

#[derive(Debug, Serialize, Deserialize)]
pub struct Device {
    id: String,
    name: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Status {
    phase: String,
    peer: Option<String>,
    downlink: bool,
    uplink: bool,
    device_id: Option<String>,
    devices: Vec<Device>,
    downlink_active: bool,
    uplink_active: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Audio {
    downlink: bool,
    uplink: bool,
    device_id: Option<String>,
}

#[derive(Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Request {
    Status,
    SetAudio(Audio),
}

#[derive(Deserialize)]
struct Response {
    ok: bool,
    status: Option<Status>,
    error: Option<String>,
}

const INVALID: &str = "核心返回的数据格式有误，请检查版本。";
const TIMEOUT: &str = "核心未及时响应，请重新连接。";
const LIMIT: u64 = 64 * 1024;

async fn response(reader: impl AsyncRead + Unpin) -> Result<Status, String> {
    let mut line = Vec::new();
    BufReader::new(reader.take(LIMIT))
        .read_until(b'\n', &mut line)
        .await
        .map_err(|_| "读取核心状态失败。")?;
    if !line.ends_with(b"\n") {
        return Err(INVALID.into());
    }
    let reply: Response = serde_json::from_slice(&line).map_err(|_| INVALID)?;
    if !reply.ok {
        return Err(reply.error.unwrap_or_else(|| "核心拒绝了此操作。".into()));
    }
    reply.status.ok_or_else(|| INVALID.into())
}

#[cfg(windows)]
mod pipe {
    use std::{
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        ptr::null_mut,
    };
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
    use windows_sys::Win32::{
        Foundation::{ERROR_PIPE_BUSY, HANDLE},
        Security::{
            EqualSid, GetTokenInformation, SECURITY_MAX_SID_SIZE, TOKEN_QUERY, TOKEN_USER,
            TokenUser,
        },
        System::{
            Pipes::GetNamedPipeServerProcessId,
            Threading::{
                GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
    };

    pub const NAME: &str = r"\\.\pipe\PSVRP.Pro.Core.v1";

    // TOKEN_USER contains a pointer into its own trailing allocation.
    // Keep each allocation at a fixed, aligned address through EqualSid.
    #[repr(C)]
    struct User {
        info: TOKEN_USER,
        sid: [u8; SECURITY_MAX_SID_SIZE as usize],
    }

    fn user(process: HANDLE) -> Option<Box<User>> {
        let mut token = null_mut();
        // SAFETY: process is an open query handle or the current process.
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
            return None;
        }
        // SAFETY: OpenProcessToken returned ownership to this caller.
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        let mut out = Box::new(User {
            info: TOKEN_USER::default(),
            sid: [0; SECURITY_MAX_SID_SIZE as usize],
        });
        let mut bytes = 0;
        // SAFETY: out remains allocated for the whole call and comparison.
        let ok = unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                std::ptr::from_mut(out.as_mut()).cast(),
                size_of::<User>() as u32,
                &mut bytes,
            )
        };
        (ok != 0).then_some(out)
    }

    fn same_user(pipe: &NamedPipeClient) -> Option<bool> {
        let mut pid = 0;
        // SAFETY: the connected pipe outlives this query.
        if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) } == 0 {
            return None;
        }
        // SAFETY: a valid process id was returned by the OS.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return None;
        }
        // SAFETY: the non-null handle belongs to this caller.
        let process = unsafe { OwnedHandle::from_raw_handle(handle) };
        let server = user(process.as_raw_handle())?;
        // SAFETY: the pseudo-handle is valid for this process.
        let client = user(unsafe { GetCurrentProcess() })?;
        // SAFETY: both SID pointers belong to live, initialized allocations.
        Some(unsafe { EqualSid(server.info.User.Sid, client.info.User.Sid) } != 0)
    }

    pub async fn open(name: &str) -> Result<NamedPipeClient, &'static str> {
        // Only retry before a connection succeeds. A write must never
        // be repeated after an ambiguous timeout.
        let pipe = loop {
            match ClientOptions::new().open(name) {
                Ok(pipe) => break pipe,
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                }
                Err(_) => return Err("无法连接本机串流核心，请确认核心已启动。"),
            }
        };
        if same_user(&pipe) != Some(true) {
            return Err("无法确认串流核心属于当前用户。");
        }
        Ok(pipe)
    }
}

#[cfg(windows)]
async fn exchange(name: &str, request: Request) -> Result<Status, String> {
    let mut bytes = serde_json::to_vec(&request).map_err(|_| INVALID)?;
    bytes.push(b'\n');
    let mut pipe = pipe::open(name).await?;
    pipe.write_all(&bytes).await.map_err(|_| "无法发送命令。")?;
    response(pipe).await
}

#[cfg(windows)]
async fn send(request: Request) -> Result<Status, String> {
    tokio::time::timeout(
        std::time::Duration::from_millis(1800),
        exchange(pipe::NAME, request),
    )
    .await
    .map_err(|_| TIMEOUT)?
}

#[cfg(not(windows))]
async fn send(_: Request) -> Result<Status, String> {
    Err("此版本仅支持 Windows。".into())
}

#[tauri::command]
pub async fn status() -> Result<Status, String> {
    send(Request::Status).await
}

#[tauri::command]
pub async fn set_audio(settings: Audio) -> Result<Status, String> {
    if settings.device_id.as_ref().is_some_and(|s| s.len() > 1024) {
        return Err("录音设备标识过长。".into());
    }
    send(Request::SetAudio(settings)).await
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use tokio::{net::windows::named_pipe::ServerOptions, runtime::Builder};

    const SAMPLE: &str = concat!(
        r#"{"ok":true,"status":{"phase":"idle","peer":null,"downlink":true,"uplink":false,"device_id":null,"devices":[],"downlink_active":false,"uplink_active":false}}"#,
        "\n"
    );

    #[test]
    fn commands_have_the_same_shape_as_the_core() {
        let request = Request::SetAudio(Audio {
            downlink: false,
            uplink: true,
            device_id: Some("virtual-1".to_string()),
        });
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"op": "set_audio", "downlink": false, "uplink": true, "device_id": "virtual-1"})
        );
    }

    #[test]
    fn rejects_unbounded_truncated_and_failed_responses() {
        tauri::async_runtime::block_on(async {
            for bytes in [
                SAMPLE.trim_end().as_bytes(),
                &[b'b'; LIMIT as usize + 1],
                b"{}\n",
                b"{\"ok\":true}\n",
            ] {
                assert_eq!(response(bytes).await.unwrap_err(), INVALID);
            }
            assert_eq!(
                response(&b"{\"ok\":false,\"error\":\"no device\"}\n"[..])
                    .await
                    .unwrap_err(),
                "no device"
            );
        });
    }

    #[test]
    fn uses_a_fresh_local_connection_for_each_status_poll() {
        let name = format!(r"\\.\pipe\PSVRP.Panel.Test.{}", std::process::id());
        let rt = Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let mut pipe = ServerOptions::new()
                .reject_remote_clients(true)
                .create(&name)
                .unwrap();
            let service = tokio::spawn(async move {
                for _ in 0..2 {
                    pipe.connect().await.unwrap();
                    let mut line = String::new();
                    let mut stream = BufReader::new(pipe);
                    stream.read_line(&mut line).await.unwrap();
                    assert_eq!(line, "{\"op\":\"status\"}\n");
                    stream.write_all(SAMPLE.as_bytes()).await.unwrap();
                    stream.flush().await.unwrap();
                    let mut closed = [0];
                    let _ = stream.read(&mut closed).await;
                    pipe = stream.into_inner();
                    pipe.disconnect().unwrap();
                }
            });
            for _ in 0..2 {
                let result = tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    exchange(&name, Request::Status),
                )
                .await
                .unwrap()
                .unwrap();
                assert!(result.downlink);
                assert!(!result.uplink_active);
                tokio::task::yield_now().await;
            }
            service.await.unwrap();
        });
    }
}

#[cfg(all(test, windows))]
#[test]
#[ignore = "requires a running psvrp-core in this Windows account"]
fn live_status() {
    let snapshot = tauri::async_runtime::block_on(status()).expect("read core status");
    assert!(matches!(
        snapshot.phase.as_str(),
        "idle" | "listening" | "connected" | "streaming"
    ));
    println!(
        "phase={}, downlink_active={}, uplink_active={}, devices={}",
        snapshot.phase,
        snapshot.downlink_active,
        snapshot.uplink_active,
        snapshot.devices.len()
    );
}
