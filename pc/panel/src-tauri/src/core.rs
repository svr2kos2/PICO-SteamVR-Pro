use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};

pub mod face;
pub mod feed;
pub mod gestures;
mod manual;
pub use manual::Change as ManualChange;

#[derive(Debug, Serialize, Deserialize)]
pub struct Device {
    id: String,
    name: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Adapter {
    id: String,
    name: String,
    addresses: Vec<std::net::Ipv4Addr>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Network {
    adapters: Vec<Adapter>,
    selected: Option<Device>,
    active: Option<Device>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Status {
    #[serde(skip_serializing_if = "Option::is_none")]
    network: Option<Network>,
    phase: String,
    peer: Option<String>,
    stream: Option<Stream>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lab: Option<Lab>,
    video: Video,
    #[serde(default)]
    private_steamvr: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    index_fusion: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fusion_preset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fusion_presets: Option<Vec<Device>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dial: Option<Dial>,
    #[serde(skip_serializing_if = "Option::is_none")]
    face: Option<face::Report>,
    #[serde(skip_serializing_if = "Option::is_none")]
    capture: Option<Capture>,
    #[serde(skip_serializing_if = "Option::is_none")]
    passthrough: Option<Passthrough>,
    #[serde(skip_serializing_if = "Option::is_none")]
    headset_setup: Option<HeadsetSetup>,
    #[serde(skip_serializing_if = "Option::is_none")]
    wireless_adb: Option<WirelessAdb>,
    share_inputs: bool,
    sharing_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gestures: Option<gestures::Gestures>,
    #[serde(skip_serializing_if = "Option::is_none")]
    alignment: Option<Alignment>,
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
struct WirelessAdb {
    automatic: bool,
    busy: bool,
    message: Option<String>,
    error: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Alignment {
    enabled: bool,
    #[serde(default)]
    external_active: bool,
    #[serde(default)]
    catalog_ready: bool,
    #[serde(default)]
    cached: bool,
    phase: String,
    message: String,
    devices: usize,
    #[serde(default)]
    targets: Vec<manual::Target>,
    #[serde(default)]
    can_manual: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    current: Option<manual::Current>,
    #[serde(skip_serializing_if = "Option::is_none")]
    manual: Option<manual::Calibration>,
    #[serde(default)]
    station_status_known: bool,
    station_universe: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    station_source: Option<String>,
    #[serde(default)]
    online_stations: usize,
    #[serde(default)]
    valid_stations: usize,
    #[serde(default)]
    stations: Vec<StationStatus>,
    saved: usize,
    applied: bool,
    can_add: bool,
    can_pause: bool,
    can_resume: bool,
    can_cancel: bool,
    anchors: Vec<Anchor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    details: Option<AnchorDetails>,
    position_error_mm: Option<f64>,
    angle_error_deg: Option<f64>,
}

#[derive(Debug, Serialize, Deserialize)]
struct AnchorDetails {
    target: String,
    anchor: String,
    format: Option<String>,
    revision: u64,
    universe: Option<String>,
    origin: Option<String>,
    anchor_from_lighthouse: Option<[f64; 12]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    center_m: Option<[f64; 3]>,
    stations: Vec<StationDetails>,
    #[serde(skip_serializing_if = "Option::is_none")]
    station_check: Option<StationCheck>,
}

#[derive(Debug, Serialize, Deserialize)]
struct StationCheck {
    summary: String,
    rows: Vec<StationCheckRow>,
}

#[derive(Debug, Serialize, Deserialize)]
struct StationCheckRow {
    serial: String,
    note: String,
    position_mm: Option<f64>,
    angle_deg: Option<f64>,
    exceeded: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct StationDetails {
    serial: String,
    database: Option<[f64; 12]>,
    reported: Option<[f64; 12]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    anchor_from_station: Option<[f64; 12]>,
}

#[derive(Debug, Serialize, Deserialize)]
struct StationStatus {
    #[serde(flatten)]
    pose: StationDetails,
    #[serde(skip_serializing_if = "Option::is_none")]
    standing: Option<[f64; 12]>,
    connected: Option<bool>,
    valid: Option<bool>,
    openhouse_uncertainty_mm: Option<f64>,
    database_variance: Option<f64>,
    origin: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct Anchor {
    target: String,
    anchor: String,
    name: String,
    saved: bool,
    visible: bool,
    selected: bool,
    stations: usize,
    live_stations: usize,
    can_update: bool,
    #[serde(default)]
    can_delete: bool,
    #[serde(default)]
    can_preview: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    station_summary: Option<String>,
    warning: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AlignmentAction {
    Add,
    Update,
    Rename,
    Forget,
    Delete,
    Preview,
    Pause,
    Resume,
    Cancel,
}

fn valid_anchor_target(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

impl AlignmentAction {
    fn request(self, target: Option<String>, name: Option<String>) -> Result<Request, String> {
        let targeted = matches!(
            self,
            Self::Rename | Self::Update | Self::Forget | Self::Delete | Self::Preview
        );
        if target.as_deref().is_some_and(|id| !valid_anchor_target(id))
            || targeted != target.is_some()
        {
            return Err("锚点标识有误，请刷新后重试。".into());
        }
        let name = match (name.as_deref(), &self) {
            (Some(s), Self::Rename)
                if (1..=64).contains(&s.trim().chars().count())
                    && !s.chars().any(char::is_control) =>
            {
                Some(s.trim().to_owned())
            }
            (None, Self::Rename) => return Err("请输入锚点名称。".into()),
            (None, _) => None,
            _ => return Err("锚点名称需要 1 至 64 个字符，不能包含控制字符。".into()),
        };
        Ok(Request::AlignmentAction {
            action: self,
            target,
            name,
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dial {
    enabled: bool,
    rotation: Rotation,
    press: DialPress,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Rotation {
    Passthrough,
    Volume,
    Brightness,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum DialPress {
    Off,
    PassthroughToggle,
}

#[derive(Debug, Serialize, Deserialize)]
struct Capture {
    settings: u8,
    home: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct Passthrough {
    enabled: bool,
    arms: bool,
    protect_overlay: bool,
    #[serde(default)]
    projection_correction: bool,
    #[serde(default)]
    vrchat_osc: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct HeadsetSetup {
    can_configure: bool,
    busy: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    rebind: Option<bool>,
    #[serde(default)]
    arm_sync_busy: bool,
    #[serde(default)]
    arm_sync_pending: bool,
    #[serde(default)]
    arm_sync_needs_adb: bool,
    error: Option<String>,
    #[serde(default)]
    arm_sync_error: Option<String>,
    message: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct HeadsetInput {
    live: bool,
    settings: u8,
    paused: bool,
    pending: bool,
    failed: bool,
    focused: bool,
    authorized: bool,
    bound: bool,
    navigation: bool,
    rotating: bool,
    intercept: u8,
    held: u8,
    events: u64,
    presses: u32,
    #[serde(default)]
    extended: bool,
    #[serde(default)]
    allow_input: bool,
    accessibility: Option<bool>,
    service_bound: Option<bool>,
    power_allowlisted: Option<bool>,
    can_open_by_app: Option<bool>,
    mask_enabled: Option<bool>,
    #[serde(default)]
    home: bool,
    passthrough: Option<bool>,
    #[serde(default)]
    arm_supported: bool,
    #[serde(default)]
    gaze_sampling: Option<bool>,
    xr_focused: Option<bool>,
    #[serde(default)]
    arm_active: bool,
    #[serde(default)]
    arm_unavailable: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct Stream {
    address: Option<String>,
    listen_port: Option<u16>,
    peer_port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    steamvr_running: Option<bool>,
    private_steamvr: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    index_fusion: Option<[String; 2]>,
    fusion_preset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fusion_sources: Option<[Option<u8>; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    headset_input: Option<HeadsetInput>,
    #[serde(default)]
    passthrough_supported: bool,
    projection_mode: Option<String>,
    encoder_active: Option<Encoder>,
    active_video: Option<Video>,
    #[serde(skip_serializing_if = "Option::is_none")]
    steamvr_scale: Option<f32>,
    hfov_deg: Option<f32>,
    last_hfov_deg: Option<f32>,
    gaze_active: bool,
    #[serde(default)]
    quad_mode: QuadMode,
    #[serde(default)]
    hands_enabled: bool,
    #[serde(default)]
    hands_active: [bool; 2],
    vrs_supported: bool,
    dynamic_supported: bool,
    hevc_supported: bool,
    #[serde(default)]
    av1_supported: bool,
    #[serde(default)]
    ten_bit_supported: bool,
    #[serde(default)]
    expanded_planar_supported: bool,
    video_error: Option<String>,
    error: Option<String>,
    frames: u64,
    dropped: u64,
    fps: f32,
    encode_us: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    telemetry: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    frame_event_active: Option<bool>,
    server_pid: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum QuadMode {
    #[default]
    Stereo,
    Fixed,
    Gaze,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Codec {
    Avc,
    Hevc,
    Av1,
    Hevc10,
    #[serde(rename = "av1_10")]
    Av1Ten,
    Hevc444,
    #[serde(rename = "hevc444_8")]
    HevcPlanar8,
    #[serde(rename = "av1_444_8")]
    Av1Planar8,
    #[serde(rename = "av1_444_10")]
    Av1Planar10,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Encoder {
    #[default]
    Auto,
    Nvenc,
    Amf,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Video {
    // All VID4 levels retain the legacy legend_plus selector.
    scale: u16,
    foveated: bool,
    quad_views: bool,
    #[serde(default = "default_steamvr_sync")]
    sync_steamvr_resolution: bool,
    #[serde(default)]
    encoder: Encoder,
    legend_plus: bool,
    outer: u8,
    inner: u8,
    codec: Codec,
    preset: u8,
    render_size: u16,
    mbps: u16,
}

fn default_steamvr_sync() -> bool {
    true
}

impl Video {
    fn valid(&self) -> bool {
        self.legend_plus
            && self.foveated
            && self.scale == 200
            && self.inner == 100
            && (!matches!(
                self.codec,
                Codec::Hevc444 | Codec::HevcPlanar8 | Codec::Av1Planar8 | Codec::Av1Planar10
            ) || self.render_size <= 3120)
            && matches!(
                (self.render_size, self.outer),
                (1728 | 1920 | 2208 | 2592, 60) | (3120 | 3480 | 4320 | 5184, 40)
            )
            && matches!(self.preset, 1 | 3 | 5)
            && (20..=1000).contains(&self.mbps)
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
    WatchStream,
    WatchInputs,
    StartStream,
    StopStream,
    SetAudio(Audio),
    SetLab(Lab),
    SetVideo(Video),
    SetInputSharing {
        enabled: bool,
    },
    SetAutoWirelessAdb {
        enabled: bool,
    },
    EnableWirelessAdb,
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
    SetDial(Dial),
    SetFace(face::Settings),
    FacePreview,
    HeadsetControl {
        action: u8,
    },
    ConfigureHeadset,
    RebindHeadset,
    SetHomeCapture {
        enabled: bool,
    },
    SetPassthrough(Passthrough),
    SetAlignment {
        enabled: bool,
    },
    AlignmentDetails {
        target: String,
    },
    ManualCalibration {
        change: ManualChange,
    },
    AlignmentAction {
        action: AlignmentAction,
        #[serde(skip_serializing_if = "Option::is_none")]
        target: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    ImportGesture {
        path: String,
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
    RemoveGesture {
        id: String,
    },
    ResetGestures,
}

#[derive(Deserialize)]
struct Response<T = Status> {
    ok: bool,
    status: Option<T>,
    error: Option<String>,
}

const INVALID: &str = "核心返回的数据格式有误，请检查版本。";
const TIMEOUT: &str = "核心未及时响应，请重新连接。";
// A snapshot can include module input/output declarations and the complete
// routing graph in addition to the Windows audio device lists.
const LIMIT: u64 = 512 * 1024;

trait Payload: serde::de::DeserializeOwned {
    fn valid(&self) -> bool;
}

impl Payload for Status {
    fn valid(&self) -> bool {
        let active = self.stream.as_ref().and_then(|s| s.active_video.as_ref());
        self.video.valid()
            && active.is_none_or(Video::valid)
            && self.stream.as_ref().is_none_or(|s| {
                s.quad_mode == QuadMode::Stereo || active.is_some_and(|v| v.quad_views)
            })
            && self.face.as_ref().is_none_or(|face| face.settings.valid())
    }
}

async fn response<T: Payload>(reader: impl AsyncRead + Unpin) -> Result<T, String> {
    let mut line = Vec::new();
    BufReader::new(reader.take(LIMIT))
        .read_until(b'\n', &mut line)
        .await
        .map_err(|_| "读取核心状态失败。")?;
    if !line.ends_with(b"\n") {
        return Err(INVALID.into());
    }
    let reply: Response<T> = serde_json::from_slice(&line).map_err(|_| INVALID)?;
    if !reply.ok {
        return Err(reply.error.unwrap_or_else(|| "核心拒绝了此操作。".into()));
    }
    let status = reply.status.ok_or_else(|| INVALID.to_string())?;
    if !status.valid() {
        return Err(INVALID.into());
    }
    Ok(status)
}

#[cfg(windows)]
pub(super) mod pipe {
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
async fn exchange<T: Payload>(
    name: &str,
    expected: Option<u32>,
    request: Request,
) -> Result<T, String> {
    let mut bytes = serde_json::to_vec(&request).map_err(|_| INVALID)?;
    bytes.push(b'\n');
    let mut pipe = pipe::open(name, expected).await?;
    pipe.write_all(&bytes).await.map_err(|_| "无法发送命令。")?;
    response(pipe).await
}

#[cfg(windows)]
async fn send<T: Payload>(pid: u32, request: Request) -> Result<T, String> {
    let name = format!("{}.{pid}", pipe::NAME);
    tokio::time::timeout(
        std::time::Duration::from_millis(1800),
        exchange(&name, Some(pid), request),
    )
    .await
    .map_err(|_| TIMEOUT)?
}

#[cfg(not(windows))]
async fn send<T: Payload>(_: u32, _: Request) -> Result<T, String> {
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
pub async fn restart_core(app: tauri::AppHandle) -> Result<Status, String> {
    use tauri::Manager;
    let pid = tauri::async_runtime::spawn_blocking(move || {
        let core = app.state::<crate::lifecycle::Core>();
        let pid = core.pid(true)?;
        let _ = app
            .state::<crate::TrayItems>()
            .detach
            .set_enabled(core.independent()?);
        Ok::<_, String>(pid)
    })
    .await
    .map_err(|e| e.to_string())??;
    send(pid, Request::Status).await
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Lab {
    flags: u32,
    gaze_steps: u8,
}

#[tauri::command]
pub async fn set_lab(
    core: tauri::State<'_, crate::lifecycle::Core>,
    settings: Lab,
) -> Result<Status, String> {
    send(core.pid(false)?, Request::SetLab(settings)).await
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
pub async fn set_auto_wireless_adb(
    core: tauri::State<'_, crate::lifecycle::Core>,
    enabled: bool,
) -> Result<Status, String> {
    send(core.pid(false)?, Request::SetAutoWirelessAdb { enabled }).await
}

#[tauri::command]
pub async fn enable_wireless_adb(
    core: tauri::State<'_, crate::lifecycle::Core>,
) -> Result<Status, String> {
    send(core.pid(false)?, Request::EnableWirelessAdb).await
}

#[tauri::command]
pub async fn set_listen_interface(
    core: tauri::State<'_, crate::lifecycle::Core>,
    id: String,
) -> Result<Status, String> {
    send(core.pid(false)?, Request::SetListenInterface { id }).await
}

#[tauri::command]
pub async fn set_private_steamvr(
    core: tauri::State<'_, crate::lifecycle::Core>,
    enabled: bool,
) -> Result<Status, String> {
    send(core.pid(false)?, Request::SetPrivateSteamvr { enabled }).await
}

#[tauri::command]
pub async fn set_index_fusion(
    core: tauri::State<'_, crate::lifecycle::Core>,
    enabled: bool,
) -> Result<Status, String> {
    send(core.pid(false)?, Request::SetIndexFusion { enabled }).await
}

#[tauri::command]
pub async fn set_fusion_preset(
    core: tauri::State<'_, crate::lifecycle::Core>,
    preset: String,
) -> Result<Status, String> {
    send(core.pid(false)?, Request::SetFusionPreset { preset }).await
}

#[tauri::command]
pub async fn set_dial(
    core: tauri::State<'_, crate::lifecycle::Core>,
    settings: Dial,
) -> Result<Status, String> {
    send(
        core.pid(false)?,
        Request::SetDial(Dial {
            enabled: true,
            ..settings
        }),
    )
    .await
}

#[tauri::command]
pub async fn headset_control(
    core: tauri::State<'_, crate::lifecycle::Core>,
    action: u8,
) -> Result<Status, String> {
    // Five preference bits, then the temporary pause/resume commands.
    if action > 33 {
        return Err("头显接管操作无效，请刷新状态。".into());
    }
    send(core.pid(false)?, Request::HeadsetControl { action }).await
}

#[tauri::command]
pub async fn configure_headset(
    core: tauri::State<'_, crate::lifecycle::Core>,
) -> Result<Status, String> {
    send(core.pid(false)?, Request::ConfigureHeadset).await
}

#[tauri::command]
pub async fn rebind_headset(
    core: tauri::State<'_, crate::lifecycle::Core>,
) -> Result<Status, String> {
    send(core.pid(false)?, Request::RebindHeadset).await
}

#[tauri::command]
pub async fn set_home_capture(
    core: tauri::State<'_, crate::lifecycle::Core>,
    enabled: bool,
) -> Result<Status, String> {
    send(core.pid(false)?, Request::SetHomeCapture { enabled }).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn set_passthrough(
    core: tauri::State<'_, crate::lifecycle::Core>,
    enabled: bool,
    arms: bool,
    protect_overlay: bool,
    projection_correction: bool,
    vrchat_osc: bool,
) -> Result<Status, String> {
    send(
        core.pid(false)?,
        Request::SetPassthrough(Passthrough {
            enabled,
            arms,
            protect_overlay,
            projection_correction,
            vrchat_osc,
        }),
    )
    .await
}

#[tauri::command]
pub async fn set_alignment(
    core: tauri::State<'_, crate::lifecycle::Core>,
    enabled: bool,
) -> Result<Status, String> {
    send(core.pid(false)?, Request::SetAlignment { enabled }).await
}

#[tauri::command]
pub async fn alignment_details(
    core: tauri::State<'_, crate::lifecycle::Core>,
    target: String,
) -> Result<Status, String> {
    if !valid_anchor_target(&target) {
        return Err("锚点标识有误，请刷新后重试。".into());
    }
    send(core.pid(false)?, Request::AlignmentDetails { target }).await
}

#[tauri::command]
pub async fn manual_calibration(
    core: tauri::State<'_, crate::lifecycle::Core>,
    change: ManualChange,
) -> Result<Status, String> {
    send(core.pid(false)?, Request::ManualCalibration { change }).await
}

#[tauri::command]
pub async fn alignment_action(
    core: tauri::State<'_, crate::lifecycle::Core>,
    action: AlignmentAction,
    target: Option<String>,
    name: Option<String>,
) -> Result<Status, String> {
    send(core.pid(false)?, action.request(target, name)?).await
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
    let value = tauri::async_runtime::block_on(send::<Status>(pid, Request::Status)).unwrap();
    // The debug core may find a previously built driver and begin listening.
    assert!(matches!(value.phase.as_str(), "idle" | "listening"));
    assert!(value.video.valid());
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use tokio::{net::windows::named_pipe::ServerOptions, runtime::Builder};

    const SAMPLE: &str = concat!(
        r#"{"ok":true,"status":{"phase":"idle","peer":null,"stream":null,"share_inputs":false,"sharing_error":null,"downlink":true,"uplink":false,"device_id":null,"devices":[],"output_id":null,"outputs":[],"mic_source":"UNPROCESSED","audio_error":null,"active_audio":null,"downlink_active":false,"uplink_active":false,"video":{"scale":200,"foveated":true,"quad_views":false,"legend_plus":true,"outer":40,"inner":100,"codec":"avc","preset":1,"render_size":5184,"mbps":600}}}"#,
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
    fn network_round_trip_keeps_saved_and_running_interfaces_separate() {
        use serde_json::json;
        let mut raw = serde_json::from_str::<serde_json::Value>(SAMPLE).unwrap();
        let status = &mut raw["status"];
        let old: Status = serde_json::from_value(status.clone()).unwrap();
        assert!(old.network.is_none());
        status["network"] = json!({
            "adapters":[{"id":"eth","name":"LAN","addresses":["10.0.0.1","10.0.0.2"]}],
            "selected":{"id":"eth","name":"LAN"}, "active":null
        });
        let parsed: Status = serde_json::from_value(status.clone()).unwrap();
        assert_eq!(
            serde_json::to_value(parsed).unwrap()["network"],
            status["network"]
        );
        for id in ["", "eth"] {
            let request = Request::SetListenInterface { id: id.into() };
            assert_eq!(
                serde_json::to_value(request).unwrap(),
                json!({"op":"set_listen_interface","id":id})
            );
        }
    }

    #[test]
    fn lab_settings_round_trip_for_defaults_and_manual_overrides() {
        use serde_json::json;
        let mut raw = serde_json::from_str::<serde_json::Value>(SAMPLE).unwrap();
        let old: Status = serde_json::from_value(raw["status"].clone()).unwrap();
        assert!(old.lab.is_none());
        for (flags, gaze_steps) in [(27, 1), (0, 0), (2, 2)] {
            raw["status"]["lab"] = json!({ "flags": flags, "gaze_steps": gaze_steps });
            let status: Status = serde_json::from_value(raw["status"].clone()).unwrap();
            assert_eq!(
                serde_json::to_value(Request::SetLab(status.lab.unwrap())).unwrap(),
                json!({ "op": "set_lab", "flags": flags, "gaze_steps": gaze_steps })
            );
        }
    }

    #[test]
    fn active_routes_do_not_overwrite_saved_audio() {
        let mut value = serde_json::from_str::<serde_json::Value>(SAMPLE).unwrap();
        let status = &mut value["status"];
        status["private_steamvr"] = false.into();
        status["video"]["encoder"] = "auto".into();
        status["video"]["sync_steamvr_resolution"] = true.into();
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
    fn wireless_adb_support_is_explicit_and_commands_have_no_device_parameters() {
        use serde_json::json;
        let mut raw = serde_json::from_str::<serde_json::Value>(SAMPLE).unwrap();
        let old: Status = serde_json::from_value(raw["status"].clone()).unwrap();
        assert!(old.wireless_adb.is_none());
        for enabled in [true, false] {
            assert_eq!(
                serde_json::to_value(Request::SetAutoWirelessAdb { enabled }).unwrap(),
                json!({"op":"set_auto_wireless_adb","enabled":enabled})
            );
            let state = json!({"automatic":enabled,"busy":false,"message":"ready","error":null});
            raw["status"]["wireless_adb"] = state.clone();
            let parsed: Status = serde_json::from_value(raw["status"].clone()).unwrap();
            assert_eq!(serde_json::to_value(parsed.wireless_adb).unwrap(), state);
        }
        assert_eq!(
            serde_json::to_value(Request::EnableWirelessAdb).unwrap(),
            json!({"op":"enable_wireless_adb"})
        );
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
    fn alignment_round_trip_and_actions() {
        use serde_json::json;
        let mut raw = serde_json::from_str::<serde_json::Value>(SAMPLE).unwrap();
        let status = &mut raw["status"];
        let legacy: Status = serde_json::from_value(status.clone()).unwrap();
        assert!(legacy.alignment.is_none());
        status["alignment"] = json!({
            "enabled":true, "catalog_ready":true, "cached":false, "phase":"conflict", "message":"当前可见的锚点相互冲突。",
            "devices":2, "saved":2, "applied":false, "can_add":false,
            "can_manual":true,"external_active":false,
            "current":{"source":"manual","transform":[1.,0.,0.,0.75,0.,1.,0.,0.,0.,0.,1.,0.],"external":false},
            "targets":[{"serial":"LHR-42","tracker":true,"role":"","valid":true}],
            "station_universe":"18446744073709551615","station_status_known":true,"online_stations":1,"valid_stations":1,
            "station_source":"openhouse",
            "stations":[
                {"serial":"LHB-1","connected":true,"valid":true,"origin":true,
                 "openhouse_uncertainty_mm":0.125,"database_variance":2.40486934e-5,
                 "database":[1.,0.,0.,0.,0.,1.,0.,0.,0.,0.,1.,0.],
                 "reported":[1.,0.,0.,0.,0.,1.,0.,0.,0.,0.,1.,0.],
                 "standing":[1.,0.,0.,2.,0.,1.,0.,0.,0.,0.,1.,0.]},
                {"serial":"LHB-2","connected":null,"valid":null,"origin":false,
                 "openhouse_uncertainty_mm":null,"database_variance":null,"database":null,"reported":null}
            ],
            "can_pause":false, "can_resume":true, "can_cancel":false,
            "position_error_mm":94.5,"angle_error_deg":2.5,
            "anchors":[
                {"anchor":"ac1356be","target":"df".repeat(16),"name":"客厅","saved":true,
                 "visible":true,"selected":false,"stations":3,"live_stations":2,
                 "station_summary":"只有 1 台共同基站，无法比对相对布局。",
                 "can_update":true,"can_delete":true,"can_preview":true,"warning":""},
                {"anchor":"ac1356be","target":"ed".repeat(16),"name":"客厅北","saved":true,
                 "visible":true,"selected":false,"stations":2,"live_stations":0,
                 "can_update":false,"can_delete":false,"can_preview":false,"warning":""}
            ]
        });
        let live: Status = serde_json::from_value(status.clone()).unwrap();
        assert_eq!(
            serde_json::to_value(live).unwrap()["alignment"],
            status["alignment"]
        );
        // Older cores don't report station availability or headset deletion.
        let mut previous = status["alignment"].clone();
        for key in [
            "external_active",
            "can_manual",
            "current",
            "targets",
            "online_stations",
            "valid_stations",
            "station_universe",
            "station_source",
            "station_status_known",
            "catalog_ready",
            "cached",
            "stations",
        ] {
            previous.as_object_mut().unwrap().remove(key);
        }
        let anchor = previous["anchors"][0].as_object_mut().unwrap();
        anchor.remove("can_delete");
        anchor.remove("can_preview");
        let old: Alignment = serde_json::from_value(previous).unwrap();
        assert!(!old.anchors[0].can_preview);
        assert!(old.current.is_none());
        assert!(!old.can_manual && old.targets.is_empty() && old.manual.is_none());
        assert!(!old.station_status_known && !old.anchors[0].can_delete && !old.catalog_ready);
        assert!(!old.cached && old.stations.is_empty() && old.station_universe.is_none());
        assert!(old.station_source.is_none() && old.anchors[1].station_summary.is_none());
        status["alignment"]["cached"] = json!(true);
        status["alignment"]["catalog_ready"] = json!(false);
        let cached: Status = serde_json::from_value(status.clone()).unwrap();
        assert!(cached.alignment.unwrap().cached);
        assert_eq!(
            serde_json::to_value(Request::SetAlignment { enabled: true }).unwrap(),
            json!({"op":"set_alignment","enabled":true})
        );
        for verb in [
            "add", "update", "rename", "forget", "delete", "preview", "pause", "resume", "cancel",
        ] {
            let action = serde_json::from_value::<AlignmentAction>(json!(verb)).unwrap();
            let target = matches!(verb, "update" | "rename" | "forget" | "delete" | "preview")
                .then(|| "df".repeat(16));
            let name = (verb == "rename").then(|| " 客厅南 ".to_string());
            let mut expected = json!({"op":"alignment_action","action":verb});
            if let Some(id) = &target {
                expected["target"] = json!(id);
            }
            if name.is_some() {
                expected["name"] = json!("客厅南");
            }
            let request = action.request(target, name).unwrap();
            assert_eq!(serde_json::to_value(request).unwrap(), expected);
        }
        for old in ["capture", "verify", "reset", "clear_all"] {
            assert!(serde_json::from_value::<AlignmentAction>(json!(old)).is_err());
        }
    }

    #[test]
    fn manual_commands_cannot_inject_sample_positions() {
        use serde_json::json;
        for change in [
            json!({"action":"offset","id":9,"offset_mm":[-5.5,1.0,0.0]}),
            json!({"action":"sample","id":9}),
            json!({"action":"apply","id":9}),
            json!({"action":"start","serial":"tracker"}),
        ] {
            let command = Request::ManualCalibration {
                change: serde_json::from_value(change.clone()).unwrap(),
            };
            assert_eq!(
                serde_json::to_value(command).unwrap(),
                json!({"op":"manual_calibration","change":change})
            );
        }
        for bad in [
            json!({"action":"import"}),
            json!({"action":"sample","id":9,"source_m":[0,0,0]}),
            json!({"action":"save","id":9,"target":null}),
            json!({"action":"start","serial":"tracker","saved":true}),
            json!({"action":"apply","id":9,"transform":vec![0;12]}),
            json!({"action":"sample"}),
            json!({"action":"offset","id":9,"offset_mm":[0,1]}),
        ] {
            assert!(serde_json::from_value::<ManualChange>(bad).is_err());
        }
    }

    #[test]
    fn anchor_details_preserve_ids_and_both_station_sources() {
        use serde_json::json;
        let target = "af".repeat(16);
        assert!(valid_anchor_target(&target));
        for invalid in ["a".repeat(31), "0".repeat(33), "z".repeat(32)] {
            assert!(!valid_anchor_target(&invalid));
        }
        assert_eq!(
            serde_json::to_value(Request::AlignmentDetails {
                target: target.clone()
            })
            .unwrap(),
            json!({"op":"alignment_details","target":target})
        );
        let matrix = [1., 0., 0., 1.25, 0., 1., 0., -2., 0., 0., 1., 0.5];
        let mut value = json!({
            "target":target, "anchor":"aec28acd-f404-412c-b882-05fa1158ca05",
            "format":"calibration_v1","revision":17,
            "universe":"18446744073709551615","origin":"LHB-1",
            "anchor_from_lighthouse":matrix,
            "stations":[
                {"serial":"LHB-1","database":matrix,"reported":matrix},
                {"serial":"LHB-2","database":null,"reported":matrix}
            ]
        });
        let details: AnchorDetails = serde_json::from_value(value.clone()).unwrap();
        assert!(details.station_check.is_none());
        assert_eq!(serde_json::to_value(details).unwrap(), value);
        value["station_check"] = json!({
            "summary":"已比对 2 台共同基站的相对布局。",
            "rows":[
                {"serial":"LHB-1","note":"相对 LHB-2 超限。","position_mm":40.1,"angle_deg":0.0,"exceeded":true},
                {"serial":"LHB-2","note":"相对 LHB-1 超限。","position_mm":40.1,"angle_deg":0.0,"exceeded":true},
                {"serial":"LHB-3","note":"仅当前房间有记录。","position_mm":null,"angle_deg":null,"exceeded":false}
            ]
        });
        let details: AnchorDetails = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(details).unwrap(), value);
        value["stations"][0]["database"] = json!([1., 2., 3.]);
        assert!(serde_json::from_value::<AnchorDetails>(value).is_err());
    }

    #[test]
    fn anchor_details_preserve_center_and_station_poses_in_anchor_space() {
        use serde_json::json;
        let mut value = json!({
            "target":"af".repeat(16),"anchor":"aec28acd-f404-412c-b882-05fa1158ca05",
            "format":"calibration_v2","revision":18,"universe":"37","origin":"LHB-1",
            "anchor_from_lighthouse":null,"center_m":[0.25,1.8,-0.65],
            "stations":[{
                "serial":"LHB-1","database":null,"reported":null,
                "anchor_from_station":[1.,0.,0.,-1.25,0.,1.,0.,2.,0.,0.,1.,0.5]
            }]
        });
        let details: AnchorDetails = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(details).unwrap(), value);
        value["center_m"] = json!([0., 1.]);
        assert!(serde_json::from_value::<AnchorDetails>(value.clone()).is_err());
        value["center_m"] = json!(null);
        assert!(serde_json::from_value::<AnchorDetails>(value.clone()).is_ok());
        value["stations"][0]["anchor_from_station"] = json!([1., 2., 3.]);
        assert!(serde_json::from_value::<AnchorDetails>(value).is_err());
    }

    #[test]
    fn unbound_anchor_details_distinguish_notes_from_unwritten_data() {
        use serde_json::json;
        for (format, revision) in [(None, 0), (Some("note_v1"), 1)] {
            let details: AnchorDetails = serde_json::from_value(json!({
                "target":"f".repeat(32), "anchor":"aec28acd-f404-412c-b882-05fa1158ca05",
                "format":format, "revision":revision, "universe":null, "origin":null,
                "anchor_from_lighthouse":null, "stations":[]
            }))
            .unwrap();
            assert_eq!(details.format.as_deref(), format);
            assert_eq!(details.revision, revision);
        }
    }

    #[test]
    fn anchor_commands_require_the_right_target_and_name() {
        use AlignmentAction::*;
        let target = || Some("ab".repeat(16));
        for action in [Forget, Delete, Update, Rename, Preview] {
            assert!(action.request(None, None).is_err());
        }
        assert!(Forget.request(Some(" ".into()), None).is_err());
        assert!(Delete.request(Some(" ".into()), None).is_err());
        assert!(Preview.request(Some(" ".into()), None).is_err());
        assert!(Preview.request(target(), Some("客厅".into())).is_err());
        assert!(Delete.request(target(), Some("客厅".into())).is_err());
        assert!(Cancel.request(target(), None).is_err());
        assert!(Update.request(target(), Some("客厅".into())).is_err());
        assert!(Rename.request(target(), None).is_err());
        for invalid in ["   ".to_string(), "a\nb".to_string(), "锚".repeat(65)] {
            assert!(Rename.request(target(), Some(invalid)).is_err());
        }
        assert!(Rename.request(target(), Some("📍".repeat(64))).is_ok());
    }

    #[test]
    fn steamvr_preference_is_independent_of_the_active_session() {
        let mut raw = serde_json::from_str::<serde_json::Value>(SAMPLE).unwrap();
        let status = &mut raw["status"];
        status["stream"] = serde_json::json!({
            "frames":0,"dropped":0,"fps":0.0,"encode_us":0,"gaze_active":false,
            "vrs_supported":false,"dynamic_supported":false,"hevc_supported":false
        });
        let legacy: Status = serde_json::from_value(status.clone()).unwrap();
        assert!(!legacy.private_steamvr);
        assert!(legacy.index_fusion.is_none());
        assert!(legacy.fusion_preset.is_none() && legacy.fusion_presets.is_none());
        assert_eq!(legacy.stream.as_ref().unwrap().steamvr_running, None);
        assert_eq!(legacy.stream.unwrap().private_steamvr, None);

        for enabled in [true, false] {
            assert_eq!(
                serde_json::to_value(Request::SetIndexFusion { enabled }).unwrap(),
                serde_json::json!({"op":"set_index_fusion","enabled":enabled})
            );
            status["index_fusion"] = enabled.into();
            status["stream"]["steamvr_running"] = enabled.into();
            status["stream"]["index_fusion"] = serde_json::json!(["matched", "ambiguous"]);
            status["stream"]["fusion_sources"] = serde_json::json!([4, null]);
            assert_eq!(
                serde_json::to_value(Request::SetPrivateSteamvr { enabled }).unwrap(),
                serde_json::json!({"op":"set_private_steamvr","enabled":enabled})
            );
            status["private_steamvr"] = enabled.into();
            for active in [None, Some(true), Some(false)] {
                status["stream"]["private_steamvr"] = serde_json::json!(active);
                let parsed: Status = serde_json::from_value(status.clone()).unwrap();
                assert_eq!(parsed.private_steamvr, enabled);
                assert_eq!(parsed.stream.as_ref().unwrap().private_steamvr, active);
                let result = serde_json::to_value(parsed).unwrap();
                assert_eq!(result["index_fusion"], enabled);
                assert_eq!(result["stream"]["steamvr_running"], enabled);
                assert_eq!(
                    result["stream"]["fusion_sources"],
                    serde_json::json!([4, null])
                );
                assert_eq!(
                    result["stream"]["index_fusion"],
                    status["stream"]["index_fusion"]
                );
                assert_eq!(result["private_steamvr"], enabled);
                assert_eq!(
                    result["stream"]["private_steamvr"],
                    serde_json::json!(active)
                );
            }
        }
    }

    #[test]
    fn fusion_presets_forward_the_local_catalog_and_keep_the_launch_selection() {
        use serde_json::json;
        let mut raw = serde_json::from_str::<serde_json::Value>(SAMPLE).unwrap();
        let status = &mut raw["status"];
        status["fusion_presets"] = json!([{"id":"test_wand","name":"本地手柄"}]);
        status["stream"] = json!({
            "frames":0,"dropped":0,"fps":0.0,"encode_us":0,"gaze_active":false,
            "vrs_supported":false,"dynamic_supported":false,"hevc_supported":false,
            "index_fusion":["preset","unavailable"]
        });
        for preset in ["off", "auto", "test_wand", "removed"] {
            let request = Request::SetFusionPreset {
                preset: preset.into(),
            };
            assert_eq!(
                serde_json::to_value(request).unwrap(),
                json!({"op":"set_fusion_preset","preset":preset})
            );
            status["index_fusion"] = json!(preset != "off");
            status["fusion_preset"] = json!(preset);
            for active in [None, Some("test_wand")] {
                status["stream"]["fusion_preset"] = json!(active);
                let parsed: Status = serde_json::from_value(status.clone()).unwrap();
                let value = serde_json::to_value(parsed).unwrap();
                assert_eq!(value["fusion_preset"], preset);
                assert_eq!(value["fusion_presets"], status["fusion_presets"]);
                assert_eq!(value["stream"]["fusion_preset"], json!(active));
                assert_eq!(
                    value["stream"]["index_fusion"],
                    status["stream"]["index_fusion"]
                );
            }
        }
    }

    #[test]
    fn dial_preferences_and_headset_confirmation_round_trip_independently() {
        use serde_json::json;
        let mut raw = serde_json::from_str::<serde_json::Value>(SAMPLE).unwrap();
        let status = &mut raw["status"];
        status["stream"] = json!({
            "frames":0,"dropped":0,"fps":0.0,"encode_us":0,"gaze_active":false,
            "vrs_supported":false,"dynamic_supported":false,"hevc_supported":false
        });
        let legacy: Status = serde_json::from_value(status.clone()).unwrap();
        assert!(legacy.dial.is_none() && legacy.headset_setup.is_none());
        assert!(legacy.passthrough.is_none() && legacy.capture.is_none());
        assert!(legacy.stream.unwrap().headset_input.is_none());
        status["stream"]["headset_input"] = json!({
            "live":true, "settings":19, "paused":false, "pending":true, "failed":false,
            "focused":true, "authorized":true, "bound":true, "navigation":true,
            "rotating":true, "intercept":3, "held":2, "events":987, "presses":6
        });
        let legacy: Status = serde_json::from_value(status.clone()).unwrap();
        let input = legacy.stream.unwrap().headset_input.unwrap();
        assert!(!input.extended && input.accessibility.is_none() && input.passthrough.is_none());
        assert!(input.power_allowlisted.is_none());
        status["stream"]["passthrough_supported"] = json!(true);
        status["capture"] = json!({"settings":5, "home":false});
        status["passthrough"] = json!({"enabled":true, "arms":false, "protect_overlay":true});
        let legacy: Status = serde_json::from_value(status.clone()).unwrap();
        let saved = legacy.passthrough.unwrap();
        assert!(
            saved.enabled && !saved.arms && saved.protect_overlay && !saved.projection_correction
        );
        assert!(!saved.vrchat_osc);
        status["passthrough"]["projection_correction"] = json!(true);
        status["passthrough"]["vrchat_osc"] = json!(true);
        status["headset_setup"] = json!({
            "busy":false, "arm_sync_busy":false, "arm_sync_pending":true, "can_configure":true,
            "error":null, "arm_sync_error":null, "message":"等待头显应用确认"
        });
        let legacy: HeadsetSetup = serde_json::from_value(status["headset_setup"].clone()).unwrap();
        assert!(!legacy.arm_sync_needs_adb);
        assert!(legacy.rebind.is_none());
        status["headset_setup"]["rebind"] = json!(true);
        status["headset_setup"]["arm_sync_pending"] = json!(false);
        status["headset_setup"]["arm_sync_needs_adb"] = json!(true);
        status["stream"]["headset_input"]
            .as_object_mut()
            .unwrap()
            .extend(
                json!({
                    "extended":true,"allow_input":true,"accessibility":true,"service_bound":false,
                    "can_open_by_app":false,"mask_enabled":true,"home":true,"passthrough":null,
                    "arm_supported":true,"arm_active":false,"arm_unavailable":false,"gaze_sampling":true,
                    "xr_focused":false
                })
                .as_object()
                .unwrap()
                .clone(),
            );
        for allowlisted in [None, Some(false), Some(true)] {
            let raw_input = &mut status["stream"]["headset_input"];
            raw_input["power_allowlisted"] = json!(allowlisted);
            let input: HeadsetInput = serde_json::from_value(raw_input.clone()).unwrap();
            assert_eq!(input.power_allowlisted, allowlisted);
        }
        for rotation in ["passthrough", "volume", "brightness"] {
            for press in ["off", "passthrough_toggle"] {
                status["dial"] = json!({"enabled":true, "rotation":rotation, "press":press});
                let parsed: Status = serde_json::from_value(status.clone()).unwrap();
                let result = serde_json::to_value(&parsed).unwrap();
                assert_eq!(result["dial"], status["dial"]);
                assert_eq!(result["capture"], status["capture"]);
                assert_eq!(result["passthrough"], status["passthrough"]);
                assert_eq!(result["headset_setup"], status["headset_setup"]);
                assert_eq!(result["stream"]["passthrough_supported"], true);
                assert_eq!(
                    result["stream"]["headset_input"],
                    status["stream"]["headset_input"]
                );
                assert_eq!(
                    serde_json::to_value(Request::SetDial(parsed.dial.unwrap())).unwrap(),
                    json!({"op":"set_dial", "enabled":true, "rotation":rotation, "press":press})
                );
            }
        }
        for action in 0..=33 {
            assert_eq!(
                serde_json::to_value(Request::HeadsetControl { action }).unwrap(),
                json!({"op":"headset_control","action":action})
            );
        }
        status["dial"]["rotation"] = json!("unknown");
        assert!(serde_json::from_value::<Dial>(status["dial"].clone()).is_err());
    }

    #[test]
    fn driver_projection_is_independent_of_headset_and_passthrough() {
        use serde_json::json;
        let mut raw = serde_json::from_str::<serde_json::Value>(SAMPLE).unwrap();
        let status = &mut raw["status"];
        status["stream"] = json!({
            "frames":0, "dropped":0, "fps":0.0, "encode_us":0, "gaze_active":false,
            "vrs_supported":false, "dynamic_supported":false, "hevc_supported":false
        });
        let legacy: Status = serde_json::from_value(status.clone()).unwrap();
        assert!(legacy.stream.unwrap().projection_mode.is_none());
        for saved in [false, true] {
            status["passthrough"] = json!({
                "enabled":false, "arms":false, "protect_overlay":true, "projection_correction":saved, "vrchat_osc":!saved
            });
            for mode in [
                None,
                Some("native"),
                Some("calibrated"),
                Some("unavailable"),
            ] {
                status["stream"]["projection_mode"] = json!(mode);
                let parsed: Status = serde_json::from_value(status.clone()).unwrap();
                let result = serde_json::to_value(&parsed).unwrap();
                assert_eq!(result["stream"]["projection_mode"], json!(mode));
                assert_eq!(result["passthrough"], status["passthrough"]);
            }
        }
    }

    #[test]
    fn headset_commands_separate_one_time_setup_and_independent_switches() {
        use serde_json::{json, to_value};
        assert_eq!(
            to_value(Request::ConfigureHeadset).unwrap(),
            json!({"op":"configure_headset"})
        );
        assert_eq!(
            to_value(Request::RebindHeadset).unwrap(),
            json!({"op":"rebind_headset"})
        );
        for enabled in [false, true] {
            assert_eq!(
                to_value(Request::SetHomeCapture { enabled }).unwrap(),
                json!({"op":"set_home_capture","enabled":enabled})
            );
            for arms in [false, true] {
                for protect_overlay in [false, true] {
                    for projection_correction in [false, true] {
                        assert_eq!(
                            to_value(Request::SetPassthrough(Passthrough {
                                enabled,
                                arms,
                                protect_overlay,
                                projection_correction,
                                vrchat_osc: !projection_correction,
                            }))
                            .unwrap(),
                            json!({
                                "op":"set_passthrough", "enabled":enabled, "arms":arms,
                                "protect_overlay":protect_overlay, "projection_correction":projection_correction, "vrchat_osc":!projection_correction
                            })
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn validates_aadt_levels_bitrates_and_encoder_options() {
        let status = serde_json::from_str::<Response>(SAMPLE)
            .unwrap()
            .status
            .unwrap();
        let mut video = status.video;
        for codec in [
            Codec::Avc,
            Codec::Hevc,
            Codec::Av1,
            Codec::Hevc10,
            Codec::Av1Ten,
        ] {
            for preset in [1, 3, 5] {
                assert!(
                    Video {
                        codec,
                        preset,
                        ..video
                    }
                    .valid()
                );
            }
        }
        for size in [1728, 1920, 2208, 2592, 3120, 3480, 4320, 5184] {
            for outer in [60, 40] {
                let level = Video {
                    render_size: size,
                    outer,
                    ..video
                };
                assert_eq!(level.valid(), outer == if size < 3000 { 60 } else { 40 });
            }
        }
        for rate in [20, 21, 600, 1000] {
            video.mbps = rate;
            assert!(video.valid());
        }
        for rate in [0, 19, 1001] {
            video.mbps = rate;
            assert!(!video.valid());
        }
        video.mbps = 600;
        video.quad_views = true;
        assert!(video.valid());
        let valid = serde_json::to_value(video).unwrap();
        for (field, value) in [
            ("legend_plus", false.into()),
            ("foveated", false.into()),
            ("scale", 100.into()),
            ("outer", 39.into()),
            ("render_size", 4096.into()),
            ("inner", 99.into()),
            ("preset", 2.into()),
            ("preset", 7.into()),
        ] {
            let mut edited = valid.clone();
            edited[field] = value;
            assert!(!serde_json::from_value::<Video>(edited).unwrap().valid());
        }
    }

    #[test]
    fn rejects_legacy_or_inconsistent_settings_before_display() {
        tauri::async_runtime::block_on(async {
            for stale in [
                SAMPLE.replace("\"codec\":\"avc\",", ""),
                SAMPLE.replace("\"codec\":\"avc\"", "\"codec\":\"vp9\""),
                SAMPLE.replace("\"render_size\":5184,", ""),
                SAMPLE.replace("\"render_size\":5184", "\"render_size\":1728"),
                SAMPLE.replace("\"legend_plus\":true,", ""),
                SAMPLE.replace("\"legend_plus\":true", "\"legend_plus\":false"),
                SAMPLE.replace(
                    "\"legend_plus\":true",
                    "\"legend_plus\":true,\"narrow_focus\":true",
                ),
            ] {
                assert_eq!(
                    response::<Status>(stale.as_bytes()).await.unwrap_err(),
                    INVALID
                );
            }
        });
    }

    #[test]
    fn video_commands_include_the_vid4_selector() {
        let mut video = serde_json::from_str::<Response>(SAMPLE)
            .unwrap()
            .status
            .unwrap()
            .video;
        assert_eq!(video.encoder, Encoder::Auto);
        assert!(video.sync_steamvr_resolution);
        video.sync_steamvr_resolution = false;
        video.encoder = Encoder::Amf;
        video.mbps = 750;
        video.codec = Codec::Hevc;
        video.preset = 5;
        video.render_size = 2592;
        video.outer = 60;
        video.quad_views = true;
        let request = serde_json::to_value(Request::SetVideo(video)).unwrap();
        assert_eq!(
            request,
            serde_json::json!({
                "op":"set_video", "scale":200, "foveated":true, "quad_views":true, "encoder":"amf",
                "sync_steamvr_resolution":false,
                "legend_plus":true, "outer":60, "inner":100, "codec":"hevc", "preset":5, "render_size":2592, "mbps":750
            })
        );
    }

    #[test]
    fn active_video_is_distinct_from_saved_settings_and_must_also_be_vid4() {
        tauri::async_runtime::block_on(async {
            let mut raw = serde_json::from_str::<serde_json::Value>(SAMPLE).unwrap();
            let status = &mut raw["status"];
            status["phase"] = "streaming".into();
            status["stream"] = serde_json::json!({
                "frames":17,"dropped":1,"fps":90.0,"encode_us":1300,
                "active_video":status["video"],"hfov_deg":99.5,"last_hfov_deg":99.5,"gaze_active":true,
                "hands_enabled":true,"hands_active":[true,false],
                "vrs_supported":true,"dynamic_supported":true,"hevc_supported":false
            });
            status["video"]["mbps"] = 700.into();
            status["video"]["codec"] = "hevc".into();
            status["video"]["preset"] = 3.into();
            status["video"]["render_size"] = 2208.into();
            status["video"]["outer"] = 60.into();
            let line = format!("{raw}\n");
            let saved = response::<Status>(line.as_bytes()).await.unwrap();
            let stream = saved.stream.unwrap();
            assert_eq!(stream.quad_mode, QuadMode::Stereo);
            assert_eq!(stream.hfov_deg, Some(99.5));
            assert_eq!(stream.last_hfov_deg, Some(99.5));
            assert!(stream.gaze_active);
            assert!(stream.hands_enabled);
            assert_eq!(stream.hands_active, [true, false]);
            assert!(stream.vrs_supported);
            assert!(stream.dynamic_supported && stream.video_error.is_none());
            assert!(!stream.hevc_supported);
            let active = stream.active_video.unwrap();
            assert_eq!((active.codec, active.preset), (Codec::Avc, 1));
            assert_eq!((saved.video.codec, saved.video.preset), (Codec::Hevc, 3));
            assert_eq!((active.mbps, active.render_size), (600, 5184));
            assert_eq!((saved.video.mbps, saved.video.render_size), (700, 2208));
            raw["status"]["stream"]["dynamic_supported"] = false.into();
            raw["status"]["stream"]["video_error"] = "码率调整失败".into();
            let line = format!("{raw}\n");
            let stream = response::<Status>(line.as_bytes())
                .await
                .unwrap()
                .stream
                .unwrap();
            assert!(!stream.dynamic_supported);
            assert_eq!(stream.video_error.as_deref(), Some("码率调整失败"));
            assert!(stream.error.is_none());
            raw["status"]["stream"]["active_video"]["outer"] = 60.into();
            let line = format!("{raw}\n");
            assert_eq!(
                response::<Status>(line.as_bytes()).await.unwrap_err(),
                INVALID
            );
            raw["status"]["stream"]["active_video"]["outer"] = 40.into();
            raw["status"]["stream"]["quad_mode"] = "gaze".into();
            assert!(
                response::<Status>(format!("{raw}\n").as_bytes())
                    .await
                    .is_err()
            );
            raw["status"]["stream"]["active_video"]["quad_views"] = true.into();
            for (mode, expected) in [
                ("gaze", QuadMode::Gaze),
                ("fixed", QuadMode::Fixed),
                ("stereo", QuadMode::Stereo),
            ] {
                raw["status"]["stream"]["quad_mode"] = mode.into();
                let snapshot = response::<Status>(format!("{raw}\n").as_bytes())
                    .await
                    .unwrap();
                assert!(!snapshot.video.quad_views);
                assert_eq!(snapshot.stream.unwrap().quad_mode, expected);
            }
            raw["status"]["stream"]["quad_mode"] = "other".into();
            let line = format!("{raw}\n");
            assert_eq!(
                response::<Status>(line.as_bytes()).await.unwrap_err(),
                INVALID
            );
        });
    }

    #[test]
    fn rejects_unbounded_truncated_and_failed_responses() {
        tauri::async_runtime::block_on(async {
            let oversized = vec![b'b'; LIMIT as usize + 1];
            for bytes in [
                SAMPLE.trim_end().as_bytes(),
                oversized.as_slice(),
                b"{}\n",
                b"{\"ok\":true}\n",
            ] {
                assert_eq!(response::<Status>(bytes).await.unwrap_err(), INVALID);
            }
            assert_eq!(
                response::<Status>(&b"{\"ok\":false,\"error\":\"no device\"}\n"[..])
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
                    exchange::<Status>(&name, Some(std::process::id()), Request::Status),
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
            exchange::<Status>(pipe::NAME, None, Request::Status),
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
