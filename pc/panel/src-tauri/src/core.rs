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
    stream: Option<Stream>,
    video: Video,
    share_inputs: bool,
    sharing_error: Option<String>,
    #[serde(flatten)]
    audio: Audio,
    devices: Vec<Device>,
    outputs: Vec<Device>,
    active_audio: Option<Audio>,
    audio_error: Option<String>,
    downlink_active: bool,
    uplink_active: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct Stream {
    address: Option<String>,
    active_video: Option<Video>,
    hfov_deg: Option<f32>,
    gaze_active: bool,
    #[serde(default)]
    quad_mode: QuadModeStatus,
    error: Option<String>,
    frames: u64,
    dropped: u64,
    fps: f32,
    encode_us: u32,
    server_pid: Option<u32>,
}

#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum QuadModeStatus {
    #[default]
    Stereo,
    Fixed,
    Gaze,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Video {
    // Units are 0.5% to keep the existing settings and their dimensions.
    scale: u16,
    foveated: bool,
    #[serde(default)]
    quad_views: bool,
    outer: u8,
    inner: u8,
    preset: u8,
    mbps: u16,
}

impl Video {
    fn valid(&self) -> bool {
        (50..=400).contains(&self.scale)
            && (!self.quad_views || self.foveated)
            && self.scale.is_multiple_of(5)
            && (25..=67).contains(&self.outer)
            && (75..=100).contains(&self.inner)
            && matches!(self.preset, 1 | 3 | 5)
            && (10..=500).contains(&self.mbps)
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum MicSource {
    Unprocessed,
    VoiceCommunication,
    VoiceRecognition,
    Mic,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct Audio {
    downlink: bool,
    uplink: bool,
    device_id: Option<String>,
    output_id: Option<String>,
    mic_source: MicSource,
}

#[derive(Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Request {
    Status,
    StartStream,
    StopStream,
    SetAudio(Audio),
    SetVideo(Video),
    SetInputSharing { enabled: bool },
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

    fn verified_server(pipe: &NamedPipeClient, expected: Option<u32>) -> Option<bool> {
        let mut pid = 0;
        // SAFETY: the connected pipe outlives this query.
        if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) } == 0 {
            return None;
        }
        if expected.is_some_and(|target| target != pid) {
            return Some(false);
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

    pub async fn open(name: &str, expected: Option<u32>) -> Result<NamedPipeClient, &'static str> {
        // Only retry before a connection succeeds. A write must never
        // be repeated after an ambiguous timeout.
        let pipe = loop {
            match ClientOptions::new().open(name) {
                Ok(pipe) => break pipe,
                Err(e)
                    if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32)
                        || (expected.is_some() && e.kind() == std::io::ErrorKind::NotFound) =>
                {
                    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                }
                Err(_) => return Err("无法连接本机串流核心，请确认核心已启动。"),
            }
        };
        if verified_server(&pipe, expected) != Some(true) {
            return Err("无法确认当前用户和串流核心的进程身份。");
        }
        Ok(pipe)
    }
}

#[cfg(windows)]
async fn exchange(name: &str, expected: Option<u32>, request: Request) -> Result<Status, String> {
    let mut bytes = serde_json::to_vec(&request).map_err(|_| INVALID)?;
    bytes.push(b'\n');
    let mut pipe = pipe::open(name, expected).await?;
    pipe.write_all(&bytes).await.map_err(|_| "无法发送命令。")?;
    response(pipe).await
}

#[cfg(windows)]
async fn send(pid: u32, request: Request) -> Result<Status, String> {
    let name = format!("{}.{pid}", pipe::NAME);
    tokio::time::timeout(
        std::time::Duration::from_millis(1800),
        exchange(&name, Some(pid), request),
    )
    .await
    .map_err(|_| TIMEOUT)?
}

#[cfg(not(windows))]
async fn send(_: u32, _: Request) -> Result<Status, String> {
    Err("此版本仅支持 Windows。".into())
}

#[tauri::command]
pub async fn status(core: tauri::State<'_, crate::lifecycle::Core>) -> Result<Status, String> {
    send(core.pid(false)?, Request::Status).await
}

#[tauri::command]
pub async fn start_stream(
    core: tauri::State<'_, crate::lifecycle::Core>,
) -> Result<Status, String> {
    send(core.pid(false)?, Request::StartStream).await
}

#[tauri::command]
pub async fn stop_stream(core: tauri::State<'_, crate::lifecycle::Core>) -> Result<Status, String> {
    send(core.pid(false)?, Request::StopStream).await
}

#[tauri::command]
pub async fn restart_core(
    core: tauri::State<'_, crate::lifecycle::Core>,
) -> Result<Status, String> {
    send(core.pid(true)?, Request::Status).await
}

#[tauri::command]
pub async fn set_video(
    core: tauri::State<'_, crate::lifecycle::Core>,
    settings: Video,
) -> Result<Status, String> {
    if !settings.valid() {
        return Err("画面设置超出支持范围。".into());
    }
    send(core.pid(false)?, Request::SetVideo(settings)).await
}

#[tauri::command]
pub async fn set_input_sharing(
    core: tauri::State<'_, crate::lifecycle::Core>,
    enabled: bool,
) -> Result<Status, String> {
    send(core.pid(false)?, Request::SetInputSharing { enabled }).await
}

#[tauri::command]
pub async fn set_audio(
    core: tauri::State<'_, crate::lifecycle::Core>,
    settings: Audio,
) -> Result<Status, String> {
    if [&settings.device_id, &settings.output_id]
        .into_iter()
        .flatten()
        .any(|id| id.is_empty() || id.len() > 1024)
    {
        return Err("音频设备标识无效，请重新选择设备。".into());
    }
    send(core.pid(false)?, Request::SetAudio(settings)).await
}

#[cfg(all(test, windows, debug_assertions))]
pub(crate) fn assert_serving(pid: u32) {
    let value = tauri::async_runtime::block_on(send(pid, Request::Status)).unwrap();
    // The debug core may find a previously built driver and begin listening.
    assert!(matches!(value.phase.as_str(), "idle" | "listening"));
    assert!(value.video.valid());
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use tokio::{net::windows::named_pipe::ServerOptions, runtime::Builder};

    const SAMPLE: &str = concat!(
        r#"{"ok":true,"status":{"phase":"idle","peer":null,"stream":null,"share_inputs":false,"sharing_error":null,"downlink":true,"uplink":false,"device_id":null,"devices":[],"output_id":null,"outputs":[],"mic_source":"UNPROCESSED","audio_error":null,"active_audio":null,"downlink_active":false,"uplink_active":false,"video":{"scale":100,"foveated":false,"quad_views":false,"outer":33,"inner":100,"preset":1,"mbps":100}}}"#,
        "\n"
    );

    #[test]
    fn commands_have_the_same_shape_as_the_core() {
        let request = Request::SetAudio(Audio {
            downlink: false,
            uplink: true,
            device_id: Some("virtual-1".to_string()),
            output_id: Some("playback-1".to_string()),
            mic_source: MicSource::VoiceRecognition,
        });
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({
                "op":"set_audio", "downlink":false, "uplink":true, "device_id":"virtual-1",
                "output_id":"playback-1", "mic_source":"VOICE_RECOGNITION"
            })
        );
    }

    #[test]
    fn active_routes_do_not_overwrite_saved_audio() {
        let mut value = serde_json::from_str::<serde_json::Value>(SAMPLE).unwrap();
        let status = &mut value["status"];
        status["outputs"] = serde_json::json!([{"id":"speakers","name":"Speakers"}]);
        status["active_audio"] = serde_json::json!({
            "downlink":true, "uplink":true, "device_id":"virtual-1",
            "output_id":"speakers", "mic_source":"VOICE_COMMUNICATION"
        });
        status["downlink_active"] = true.into();
        status["audio_error"] = "头显未授权录音".into();
        for mode in [
            "UNPROCESSED",
            "VOICE_COMMUNICATION",
            "VOICE_RECOGNITION",
            "MIC",
        ] {
            status["mic_source"] = mode.into();
            let parsed: Status = serde_json::from_value(status.clone()).unwrap();
            assert_ne!(parsed.active_audio.as_ref().unwrap(), &parsed.audio);
            assert_eq!(&serde_json::to_value(parsed).unwrap(), status);
        }
        status["mic_source"] = "UNKNOWN".into();
        assert!(serde_json::from_value::<Status>(status.take()).is_err());
    }

    #[test]
    fn sharing_is_independent_of_video_settings() {
        for enabled in [true, false] {
            let request = Request::SetInputSharing { enabled };
            assert_eq!(
                serde_json::to_value(request).unwrap(),
                serde_json::json!({"op":"set_input_sharing","enabled":enabled})
            );
        }
        let mut raw = serde_json::from_str::<serde_json::Value>(SAMPLE).unwrap();
        let before: Status = serde_json::from_value(raw["status"].clone()).unwrap();
        assert!(!before.share_inputs);
        assert!(before.sharing_error.is_none());
        raw["status"]["share_inputs"] = true.into();
        raw["status"]["sharing_error"] = "无法发布共享数据".into();
        let after: Status = serde_json::from_value(raw["status"].take()).unwrap();
        assert!(after.share_inputs);
        assert_eq!(after.sharing_error.as_deref(), Some("无法发布共享数据"));
        assert_eq!(after.video, before.video);
    }

    #[test]
    fn accepts_intermediate_sampling_rates_and_supersampling() {
        let mut video = Video {
            scale: 400,
            foveated: true,
            quad_views: false,
            outer: 42,
            inner: 88,
            preset: 5,
            mbps: 500,
        };
        assert!(video.valid());
        for scale in (50..=400).step_by(5) {
            video.scale = scale;
            assert!(video.valid());
        }
        for (scale, inner, outer) in [
            (45, 75, 25),
            (103, 100, 67),
            (405, 100, 67),
            (200, 74, 33),
            (200, 101, 33),
            (200, 80, 24),
            (200, 80, 68),
        ] {
            video.scale = scale;
            video.inner = inner;
            video.outer = outer;
            assert!(!video.valid());
        }
    }

    #[test]
    fn quad_views_defaults_off_and_only_requires_foveated_encoding() {
        let mut video = serde_json::from_str::<Response>(SAMPLE)
            .unwrap()
            .status
            .unwrap()
            .video;
        assert!(!video.quad_views);
        assert!(video.valid());
        video.quad_views = true;
        assert!(!video.valid());
        video.foveated = true;
        assert!(video.valid());
        let request = serde_json::to_value(Request::SetVideo(video)).unwrap();
        assert_eq!(request["quad_views"], true);
    }

    #[test]
    fn video_commands_are_flat_and_independent_of_the_live_session() {
        let video = Video {
            scale: 125,
            foveated: false,
            quad_views: false,
            outer: 33,
            inner: 90,
            preset: 3,
            mbps: 160,
        };
        assert!(video.valid());
        let request = serde_json::to_value(Request::SetVideo(video)).unwrap();
        assert_eq!(
            request,
            serde_json::json!({
                "op":"set_video", "scale":125,
                "foveated":false, "quad_views":false,
                "outer":33, "inner":90, "preset":3, "mbps":160
            })
        );
        let mut saved: Status = serde_json::from_value(serde_json::json!({
            "phase":"streaming", "peer":"127.0.0.1", "devices":[], "outputs":[],
            "mic_source":"UNPROCESSED",
            "downlink":true, "uplink":false, "downlink_active":false, "uplink_active":false,
            "share_inputs":false, "sharing_error":null,
            "video":{"scale":125,"foveated":false,"outer":33,"inner":90,"preset":3,"mbps":160},
            "stream":{
                "frames":17,"dropped":1,"fps":90.0,"encode_us":1300,
                "active_video":{"scale":100,"foveated":true,"outer":50,"inner":100,"preset":1,"mbps":100},
                "hfov_deg":99.5, "gaze_active":false
            }
        })).unwrap();
        let stream = saved.stream.unwrap();
        assert_eq!(stream.hfov_deg, Some(99.5));
        assert!(!stream.gaze_active);
        assert_eq!(stream.quad_mode, QuadModeStatus::Stereo);
        for mode in ["stereo", "fixed", "gaze"] {
            let mut payload = serde_json::to_value(&stream).unwrap();
            payload["quad_mode"] = mode.into();
            let parsed: Stream = serde_json::from_value(payload).unwrap();
            assert_eq!(serde_json::to_value(parsed).unwrap()["quad_mode"], mode);
        }
        assert_ne!(stream.active_video.unwrap(), saved.video);
        assert!(saved.video.valid());
        saved.video.scale = 101;
        assert!(!saved.video.valid());
        saved.video.scale = 100;
        saved.video.mbps = 501;
        assert!(!saved.video.valid());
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
    fn refuses_a_different_process_even_under_the_same_account() {
        let name = format!(r"\\.\pipe\PSVRP.Panel.WrongOwner.{}", std::process::id());
        tauri::async_runtime::block_on(async {
            let _server = ServerOptions::new()
                .reject_remote_clients(true)
                .create(&name)
                .unwrap();
            assert!(
                pipe::open(&name, Some(std::process::id() + 1))
                    .await
                    .is_err()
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
                    exchange(&name, Some(std::process::id()), Request::Status),
                )
                .await
                .unwrap()
                .unwrap();
                assert!(result.audio.downlink);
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
    let snapshot = tauri::async_runtime::block_on(async {
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            exchange(pipe::NAME, None, Request::Status),
        )
        .await
    })
    .expect("core timeout")
    .expect("read core status");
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
