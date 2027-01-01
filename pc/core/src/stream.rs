//! A trusted-LAN listener owned by the desktop core. The panel can stop the
//! listener without exiting the application. Only validated tracking starts VR.
mod dial;
mod floor;
pub mod lab;
mod network;
mod passthrough_osc;
mod setup;
pub mod telemetry;
mod wireless;

use crate::{
    alignment,
    audio::Audio,
    audio_live, face,
    gestures::{Controls, Environment, HandWorker, Library, Pipeline},
    session::{Outcome, Output, Session},
    settings::{self, Capture, Dial, Passthrough, Preferences, Video},
    steamvr::{FusionPreset, FusionState, Runtime},
};
use psvrp_channel::{Host, MAPPING_NAME, input::Writer as Inputs};
use psvrp_protocol::{AadtProfile, Codec, Gaze, Hands, Optics, Pose};
use ring::rand::{SecureRandom, SystemRandom};
use serde::Serialize;
#[cfg(test)]
use std::net::{Ipv4Addr, TcpListener};
use std::{
    io::{self, Read, Write},
    net::{IpAddr, Shutdown, TcpStream, UdpSocket},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{
            AtomicBool,
            Ordering::{Acquire, Relaxed, Release},
        },
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Media::{timeBeginPeriod, timeEndPeriod},
    System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
};

const PORT: u16 = 9944;
const STARTUP: Duration = Duration::from_secs(60);
const XR_READY: Duration = Duration::from_secs(90);
const CHANGE_TIMEOUT: Duration = Duration::from_secs(8);
const HELLO_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_PENDING: usize = 8;

#[derive(Clone, Copy, Default, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum QuadMode {
    #[default]
    Stereo,
    Fixed,
    Gaze,
}

#[derive(Clone, Default, Serialize)]
pub struct Status {
    pub phase: &'static str,
    pub peer: Option<IpAddr>,
    address: Option<IpAddr>,
    listen_port: Option<u16>,
    peer_port: Option<u16>,
    error: Option<String>,
    frame_event_active: bool,
    frames: u64,
    dropped: u64,
    fps: f32,
    encode_us: u32,
    pub telemetry: Option<telemetry::Telemetry>,
    #[serde(skip)]
    telemetry_at: Option<Instant>,
    server_pid: Option<u32>,
    #[serde(skip)]
    session_nonce: Option<u128>,
    #[serde(skip_serializing_if = "Option::is_none")]
    steamvr_running: Option<bool>,
    private_steamvr: Option<bool>,
    index_fusion: Option<[FusionState; 2]>,
    fusion_preset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fusion_sources: Option<[Option<u8>; 2]>,
    #[serde(skip)]
    controller_buttons: [Option<u16>; 2],
    #[serde(skip)]
    passthrough_pct: u8,
    #[serde(skip)]
    arm_only: bool,
    active_video: Option<Video>,
    steamvr_scale: Option<f32>,
    dynamic_supported: bool,
    hevc_supported: bool,
    av1_supported: bool,
    ten_bit_supported: bool,
    expanded_planar_supported: bool,
    video_error: Option<String>,
    hfov_deg: Option<f32>,
    last_hfov_deg: Option<f32>,
    projection_mode: Option<&'static str>,
    encoder_active: Option<settings::Encoder>,
    gaze_active: bool,
    hands_enabled: bool,
    hands_active: [bool; 2],
    headset_input: Option<dial::Status>,
    passthrough_supported: bool,
    #[serde(skip)]
    hand_at: [Option<Instant>; 2],
    rotation_supported: bool,
    vrs_supported: bool,
    quad_mode: QuadMode,
    #[serde(skip)]
    gaze_at: Option<Instant>,
}

impl Status {
    fn refresh_tracking(&mut self) {
        self.gaze_active = self
            .gaze_at
            .is_some_and(|t| t.elapsed() <= Duration::from_millis(90));
        self.hands_active = self
            .hand_at
            .map(|at| at.is_some_and(|t| t.elapsed() <= Duration::from_millis(150)));
    }

    fn active_telemetry(&self) -> Option<telemetry::Telemetry> {
        self.telemetry.filter(|_| {
            self.phase == "streaming"
                && self
                    .telemetry_at
                    .is_some_and(|t| t.elapsed() <= Duration::from_secs(2))
        })
    }

    fn observe_projection(&mut self, mode: u32) {
        self.projection_mode = match mode {
            1 => Some("native"),
            2 => Some("calibrated"),
            3 => Some("unavailable"),
            _ => None,
        };
    }

    fn refresh_steamvr(&mut self, probe: impl FnOnce() -> io::Result<bool>) {
        // An active or sleeping session owns its own SteamVR process tree.
        self.steamvr_running = if self.phase == "listening" {
            probe().ok()
        } else {
            None
        };
    }

    fn observe_fusion(&mut self, sources: [u8; 2]) {
        // The preference may already have changed for the next launch.
        // Source 0 is a real diagnostic for a matched but inactive side.
        self.fusion_sources = self
            .index_fusion
            .filter(|_| self.phase == "streaming")
            .map(|states| {
                std::array::from_fn(|i| {
                    matches!(
                        states[i],
                        FusionState::Matched
                            | FusionState::Learned
                            | FusionState::StockProfile
                            | FusionState::Preset
                    )
                    .then_some(sources[i])
                })
            })
            .filter(|sides| sides.iter().any(Option::is_some));
    }
}

/// A bounded, latest-value feed. Never serialize or write to a pipe on a
/// tracking or video thread. The full settings snapshot stays on demand.
#[derive(Clone, Copy, Serialize)]
pub struct StreamUpdate {
    #[serde(skip_serializing_if = "Option::is_none")]
    dashboard: Option<(u32, u128)>,
    phase: &'static str,
    peer: Option<IpAddr>,
    fps: f32,
    encode_us: u32,
    frames: u64,
    dropped: u64,
    telemetry: Option<telemetry::Telemetry>,
}

impl From<&Status> for StreamUpdate {
    fn from(s: &Status) -> Self {
        Self {
            dashboard: s.server_pid.zip(s.session_nonce),
            phase: if s.phase.is_empty() { "idle" } else { s.phase },
            peer: s.peer,
            fps: s.fps,
            encode_us: s.encode_us,
            frames: s.frames,
            dropped: s.dropped,
            telemetry: s.active_telemetry(),
        }
    }
}

impl Default for StreamUpdate {
    fn default() -> Self {
        Self::from(&Status::default())
    }
}

// Keep the last headset measurement independent of the user's video settings.
// Only the connection worker writes it, including when the panel is closed.
#[derive(Default)]
struct LastFov {
    path: Option<PathBuf>,
    degrees: Mutex<Option<f32>>,
}

impl LastFov {
    fn load(path: PathBuf) -> Self {
        let degrees = std::fs::read(&path)
            .ok()
            .and_then(|data| serde_json::from_slice::<f32>(&data).ok())
            .filter(|&f| f > 0. && f < 180.);
        Self {
            path: Some(path),
            degrees: Mutex::new(degrees),
        }
    }

    fn remember(&self, degrees: f32) {
        if !(degrees > 0. && degrees < 180.) {
            return;
        }
        if self.degrees.lock().unwrap().replace(degrees) == Some(degrees) {
            return;
        }
        if let Some(path) = &self.path
            && let Err(err) = settings::persist(&degrees, path)
        {
            eprintln!("Cannot save last horizontal field of view: {err}");
        }
    }
}

#[derive(Default)]
struct Shared {
    last_fov: Arc<LastFov>,
    inventory: Arc<network::Inventory>,
    active_interface: Option<network::Interface>,
    alignment: Arc<alignment::Control>,
    pipeline: Arc<Mutex<Pipeline>>,
    stop: AtomicBool,
    audio: Arc<audio_live::Control>,
    face: Arc<face::Control>,
    snapshot: Mutex<Status>,
    updates: tokio::sync::watch::Sender<StreamUpdate>,
    preferences: Mutex<Preferences>,
    preference_file: Mutex<PathBuf>,
    headset: Mutex<Option<dial::Link>>,
    setup: Arc<setup::Control>,
    lab: Mutex<lab::Settings>,
    video: Mutex<Video>,
    video_changed: AtomicBool,
    projection_changed: AtomicBool,
    inputs: Mutex<Option<Inputs>>,
}
impl Shared {
    fn lab(&self) -> lab::Settings {
        *self.lab.lock().unwrap()
    }

    fn inputs(&self) -> std::sync::MutexGuard<'_, Option<Inputs>> {
        self.inputs.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set_sharing(&self, enabled: bool) {
        let mut writer = self.inputs();
        if !enabled {
            // Drop clears even views already held by readers. Serialize with
            // publish so no sample can race a successful disable response.
            *writer = None;
        } else if writer.is_none() {
            match Inputs::create() {
                Ok(inputs) => *writer = Some(inputs),
                Err(err) => eprintln!("PSVRP input sharing unavailable: {err}"),
            }
        }
    }

    fn update(&self, f: impl FnOnce(&mut Status)) {
        let mut s = self.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        let before = (s.phase, s.peer, s.server_pid);
        f(&mut s);
        if before != (s.phase, s.peer, s.server_pid) {
            self.publish(&s);
        }
    }
    fn publish(&self, status: &Status) {
        let mut update = StreamUpdate::from(status);
        if self.stopped() && !matches!(update.phase, "idle" | "error") {
            update.phase = "stopping";
        }
        self.updates.send_replace(update);
    }
    fn stopped(&self) -> bool {
        self.stop.load(Relaxed)
    }
    fn preferences(&self) -> std::sync::MutexGuard<'_, Preferences> {
        self.preferences.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn save_preferences(&self, update: impl FnOnce(&mut Preferences)) -> Result<(), String> {
        // Serialize the first APK migration with panel edits. Video readers
        // keep seeing the old snapshot until the atomic rename completes.
        let path = self.preference_file.lock().unwrap();
        let mut next = self.preferences().clone();
        update(&mut next);
        settings::persist(&next, &path).map_err(|_| "无法保存设置，请检查配置目录。".to_owned())?;
        *self.preferences() = next;
        Ok(())
    }
    fn headset(&self) -> std::sync::MutexGuard<'_, Option<dial::Link>> {
        self.headset.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn connect_headset(&self, supported: bool, initial: Option<dial::Link>) {
        let mut link = self.headset();
        self.setup.disconnect();
        *link = supported.then(|| {
            let mut next = initial.unwrap_or_default();
            let prefs = self.preferences();
            next.remap(prefs.dial);
            next.configure(prefs.capture);
            next
        });
        let inherited = link.as_mut().and_then(dial::Link::inherit);
        // Only a fully admitted socket can reach here. Trigger an immediate
        // non-blocking arm-flag sync if ADB is already connected.
        if let Some(target) = self.setup_target(link.as_ref()) {
            let _ = self.setup.sync_arms(target, false);
        }
        drop(link);
        self.inherit_capture(inherited);
    }
    fn inherit_capture(&self, capture: Option<Capture>) {
        if let Some(capture) = capture
            && let Err(e) = self.save_preferences(|p| {
                p.capture.get_or_insert(capture);
            })
        {
            eprintln!("Cannot save initial headset controls: {e}");
        }
    }
    fn receive_headset(&self, sample: dial::Sample) -> io::Result<()> {
        let inherited = {
            let mut link = self.headset();
            let link = link.as_mut().ok_or(io::ErrorKind::InvalidData)?;
            link.receive(sample, Instant::now())?;
            // Queue under the same lock as preference reconciliation. An
            // older heartbeat must not supersede a later switch or disconnect.
            if let Some(target) = self.setup_target(Some(link)) {
                self.setup.poll_arms(target);
            }
            link.inherit()
        };
        self.inherit_capture(inherited);
        Ok(())
    }
    fn setup_target(&self, link: Option<&dial::Link>) -> Option<setup::Target> {
        if self.stopped() {
            return None;
        }
        let pass = self.preferences().passthrough;
        link?.target(pass.enabled.then_some(pass.arms), Instant::now())
    }
    fn environment(&self) -> Environment {
        let pass = self.preferences().passthrough;
        self.headset()
            .as_ref()
            .map(|link| link.environment(pass, Instant::now()))
            .unwrap_or_else(|| Environment::new(pass, false, false))
    }
    fn video(&self) -> Video {
        *self.video.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn take_projection_change(&self) -> Option<bool> {
        // The stream worker is the sole consumer. Clear before reading so a
        // racing edit either enters this snapshot or schedules another poll.
        if !self.projection_changed.load(Acquire) {
            return None;
        }
        self.projection_changed.store(false, Relaxed);
        Some(self.preferences().passthrough.projection_correction)
    }

    fn listening(&self, failure: Option<&io::Error>) {
        // The next poll reports whether SteamVR is still blocking startup.
        // Never keep a stale PID or hide unrelated launch/stream failures.
        let error = failure.and_then(|e| {
            if e.get_ref()
                .is_some_and(|cause| cause.is::<crate::steamvr::SteamVrConflict>())
            {
                eprintln!("{e}");
                None
            } else {
                Some(e.to_string())
            }
        });
        self.update(|s| {
            *s = Status {
                phase: "listening",
                listen_port: s.listen_port,
                error,
                ..Status::default()
            }
        });
    }

    fn connected(
        &self,
        peer: IpAddr,
        peer_port: Option<u16>,
        video: Video,
        optics: Optics,
        caps: Capabilities,
        retained_mode: Option<bool>,
    ) -> Preferences {
        let hfov = horizontal_fov(optics);
        self.last_fov.remember(hfov);
        // Keep the SteamVR profile that determined the anchor offer, even
        // when the user edits next launch's preference during XR startup.
        let mut prefs = self.preferences().clone();
        if let Some(mode) = retained_mode.or(caps.offered_private) {
            prefs.private_steamvr = mode;
        }
        self.update(|s| {
            if retained_mode.is_some()
                && let Some(preset) = s.fusion_preset.take()
            {
                prefs.select_fusion(preset);
            }
            *s = Status {
                phase: "connected",
                listen_port: s.listen_port,
                peer: Some(peer),
                peer_port,
                rotation_supported: true,
                passthrough_supported: caps.controls,
                vrs_supported: caps.vrs,
                dynamic_supported: caps.dynamic,
                hevc_supported: caps.hevc,
                av1_supported: caps.av1,
                ten_bit_supported: caps.ten_bit,
                expanded_planar_supported: caps.expanded_planar,
                hfov_deg: Some(hfov),
                private_steamvr: Some(prefs.private_steamvr),
                index_fusion: retained_mode.and(s.index_fusion),
                fusion_preset: Some(prefs.fusion_preset().to_owned()),
                active_video: Some(video),
                ..Status::default()
            };
        });
        prefs
    }

    fn reconnecting(&self, video: Video) {
        self.update(|s| {
            s.phase = "reconnecting";
            s.peer_port = None;
            s.frame_event_active = false;
            s.fusion_sources = None;
            s.projection_mode = None;
            s.active_video = Some(video);
            s.quad_mode = QuadMode::Stereo;
            s.fps = 0.;
        });
    }
}

#[derive(Default, Clone, PartialEq, Serialize)]
pub struct InputUpdate {
    peer: Option<IpAddr>,
    fusion_sources: Option<[Option<u8>; 2]>,
    controller_buttons: [Option<u16>; 2],
    headset_buttons: Option<u8>,
    dial_turn: Option<i8>,
    passthrough_pct: Option<u8>,
    arm_only: bool,
    arm_active: Option<bool>,
    arm_unavailable: Option<bool>,
    passthrough_shown: Option<bool>,
    gaze_sampling: Option<bool>,
    xr_focused: Option<bool>,
    hands_active: [bool; 2],
    gaze_active: bool,
    gestures: Vec<(String, u16, u16)>,
    face: Option<face::Status>,
}

pub struct Controller {
    input_updates: tokio::sync::watch::Sender<InputUpdate>,
    pub gestures: Library,
    wireless: wireless::Control,
    fusion_presets: Vec<FusionPreset>,
    worker: Option<JoinHandle<()>>,
    shared: Arc<Shared>,
    path: PathBuf,
}

impl Controller {
    pub fn new(path: PathBuf, managed: bool, audio: Audio) -> Self {
        let mut this = Self {
            input_updates: Default::default(),
            gestures: Library::load(path.with_file_name("gestures-v1.json")),
            wireless: wireless::Control::default(),
            fusion_presets: crate::steamvr::fusion_presets()
                .into_iter()
                .filter(|p| !matches!(p.id.as_str(), "" | "off" | "auto"))
                .collect(),
            worker: None,
            shared: Arc::new(Shared {
                inventory: Arc::new(network::Inventory::load(
                    path.with_file_name("last-address-v1.json"),
                )),
                last_fov: Arc::new(LastFov::load(path.with_file_name("last-hfov-v1.json"))),
                face: Arc::new(face::Control::load(&path.with_file_name("face-v1.json"))),
                setup: Arc::new(setup::Control::default()),
                alignment: Arc::new(alignment::Control::new(
                    path.with_file_name("anchor-preview-v1.json"),
                )),
                preferences: Mutex::new(Preferences::load(
                    &path.with_file_name("settings-v1.json"),
                )),
                preference_file: Mutex::new(path.with_file_name("settings-v1.json")),
                ..Shared::default()
            }),
            path,
        };
        this.audio().configure(audio);
        let saved = Video::load(&this.path);
        if let Ok(v) = saved {
            *this.shared.video.lock().unwrap() = v;
        }
        if managed && let Err(error) = this.start() {
            this.shared.update(|s| s.error = Some(error.to_string()));
        } else if saved.is_err() {
            this.shared
                .update(|s| s.error = Some("画面设置读取失败，本次使用默认值。".into()));
        }
        this
    }

    pub fn audio(&self) -> &audio_live::Control {
        &self.shared.audio
    }
    pub fn face(&self) -> &face::Control {
        &self.shared.face
    }
    pub fn save_face(&self, next: face::Settings) -> Result<(), String> {
        self.face()
            .save(&self.path.with_file_name("face-v1.json"), next)
    }
    pub fn video(&self) -> Video {
        self.shared.video()
    }
    pub fn share_inputs(&self) -> bool {
        self.shared.preferences().share_inputs
    }
    pub fn dial(&self) -> Dial {
        self.shared.preferences().dial
    }
    pub fn save_dial(&mut self, mut next: Dial) -> Result<(), String> {
        next.enabled = true;
        self.save_preferences(|prefs| prefs.dial = next)?;
        if let Some(link) = self.shared.headset().as_mut() {
            link.remap(next);
        }
        Ok(())
    }
    pub fn capture(&self) -> Capture {
        self.shared.preferences().capture.unwrap_or_default()
    }
    fn edit_capture(&mut self, edit: impl FnOnce(&mut Capture)) -> Result<(), String> {
        self.save_preferences(|p| edit(p.capture.get_or_insert_default()))?;
        if let Some(link) = self.shared.headset().as_mut() {
            link.configure(Some(self.capture()));
        }
        Ok(())
    }
    pub fn headset_control(&mut self, action: u8) -> Result<(), String> {
        if action < 32 {
            return self.edit_capture(|c| c.settings = action);
        }
        if !self.running() {
            return Err("请先连接头显。".into());
        }
        self.shared
            .headset()
            .as_mut()
            .ok_or("请连接支持旋钮的头显客户端。")?
            .request(action, Instant::now())
    }
    pub fn headset_setup(&self) -> setup::Status {
        let link = self.shared.headset();
        self.shared
            .setup
            .status(self.shared.setup_target(link.as_ref()))
    }
    pub fn configure_headset(&self) -> Result<(), String> {
        let link = self.shared.headset();
        let target = self
            .shared
            .setup_target(link.as_ref())
            .ok_or("请连接支持无障碍检测的头显客户端。")?;
        self.shared.setup.configure_accessibility(target)
    }
    pub fn rebind_headset(&self) -> Result<(), String> {
        let link = self.shared.headset();
        let target = self
            .shared
            .setup_target(link.as_ref())
            .ok_or("请让头显串流回到前台，确认正在使用新版输入组件。")?;
        self.shared.setup.rebind(target)
    }
    pub fn set_home_capture(&mut self, enabled: bool) -> Result<(), String> {
        self.edit_capture(|c| c.home = enabled)
    }
    pub fn passthrough(&self) -> Passthrough {
        self.shared.preferences().passthrough
    }
    pub fn set_passthrough(&mut self, next: Passthrough) -> Result<(), String> {
        let previous = self.shared.preferences().passthrough;
        self.save_preferences(|p| p.passthrough = next)?;
        if next.projection_correction != previous.projection_correction {
            self.shared.projection_changed.store(true, Release);
        }
        if next.enabled != previous.enabled || (next.enabled && next.arms != previous.arms) {
            let link = self.shared.headset();
            if let Some(target) = self.shared.setup_target(link.as_ref()) {
                let _ = self.shared.setup.sync_arms(target, true);
            }
        }
        Ok(())
    }
    pub fn save_listen_interface(&mut self, id: String) -> Result<(), String> {
        let selected = network::selection(&self.shared.inventory, id)?;
        self.save_preferences(|prefs| prefs.listen_interface = selected)
    }
    pub fn panel_status(&self) -> (Status, network::Report) {
        let mut status = self.status();
        let network = self.network();
        if matches!(status.phase, "listening" | "reconnecting") {
            status.address = network.primary().map(Into::into);
        }
        (status, network)
    }
    pub fn network(&self) -> network::Report {
        network::Report {
            adapters: self.shared.inventory.list(false),
            selected: self.shared.preferences().listen_interface.clone(),
            active: self
                .shared
                .active_interface
                .clone()
                .filter(|_| self.running()),
        }
    }
    pub fn private_steamvr(&self) -> bool {
        self.shared.preferences().private_steamvr
    }
    pub fn index_fusion(&self) -> bool {
        self.shared.preferences().index_fusion
    }
    pub fn fusion_preset(&self) -> String {
        self.shared.preferences().fusion_preset().to_owned()
    }
    pub fn fusion_presets(&self) -> &[FusionPreset] {
        &self.fusion_presets
    }
    pub fn alignment_status(&self) -> alignment::Status {
        self.shared
            .alignment
            .status(self.shared.preferences().alignment)
    }
    pub fn alignment_snapshot(&self, target: &str) -> Result<alignment::Status, String> {
        self.shared
            .alignment
            .snapshot(self.shared.preferences().alignment, Some(target))
    }
    pub fn alignment_action(
        &self,
        action: alignment::Action,
        target: Option<&str>,
        name: Option<&str>,
    ) -> Result<(), String> {
        if action == alignment::Action::Preview && self.status().phase != "streaming" {
            return Err("预览锚点需要头显正在串流。".into());
        }
        if self.shared.preferences().alignment && self.running() {
            self.shared.alignment.action(action, target, name)
        } else {
            Err("空间对齐未启用。".into())
        }
    }
    pub fn manual_calibration(&self, change: alignment::ManualChange) -> Result<(), String> {
        if self.shared.preferences().alignment && self.status().phase == "streaming" {
            self.shared.alignment.manual_calibration(change)
        } else {
            Err("请连接头显并开启空间对齐。".into())
        }
    }
    pub fn save_alignment(&mut self, enabled: bool) -> Result<(), String> {
        // A pending change to the SteamVR profile only affects the next launch.
        if enabled
            && self
                .status()
                .private_steamvr
                .unwrap_or_else(|| self.private_steamvr())
        {
            return Err("请先关闭私有 SteamVR 实例。".into());
        }
        self.shared.alignment.check_switch()?;
        self.save_preferences(|prefs| prefs.alignment = enabled)?;
        self.shared.alignment.switch(enabled);
        Ok(())
    }
    pub fn openxr_rotation(&self) -> bool {
        // VID4 always sends FRM9 bit 3. Ignore previously saved rotation choices.
        true
    }
    fn running(&self) -> bool {
        !self.shared.stopped() && self.worker.as_ref().is_some_and(|w| !w.is_finished())
    }
    pub fn sharing_error(&self) -> Option<&'static str> {
        (self.share_inputs() && self.running() && self.shared.inputs().is_none())
            .then_some("无法创建共享内存，请检查是否有其他实例占用，再重新开启共享。")
    }
    fn save_preferences(&mut self, update: impl FnOnce(&mut Preferences)) -> Result<(), String> {
        self.shared.save_preferences(update)
    }
    pub fn save_private_steamvr(&mut self, enabled: bool) -> Result<(), String> {
        self.save_preferences(|prefs| prefs.private_steamvr = enabled)
    }
    pub fn save_index_fusion(&mut self, enabled: bool) -> Result<(), String> {
        self.save_fusion_preset(if enabled { "auto" } else { "off" }.to_owned())
    }
    pub fn save_fusion_preset(&mut self, preset: String) -> Result<(), String> {
        if preset != "off" && self.private_steamvr() {
            return Err("请先关闭私有 SteamVR 实例。".into());
        }
        if !matches!(preset.as_str(), "off" | "auto")
            && !self.fusion_presets.iter().any(|p| p.id == preset)
        {
            return Err("未找到所选手柄预设，请检查 SteamVR 资源。".into());
        }
        self.save_preferences(|prefs| prefs.select_fusion(preset))
    }
    pub fn save_sharing(&mut self, enabled: bool) -> Result<(), String> {
        self.save_preferences(|prefs| prefs.share_inputs = enabled)?;
        self.shared.set_sharing(enabled && self.running());
        Ok(())
    }
    pub fn lab(&self) -> lab::Settings {
        self.shared.lab()
    }
    pub fn set_lab(&self, next: lab::Settings) -> Result<(), String> {
        next.validate()?;
        *self.shared.lab.lock().unwrap() = next;
        Ok(())
    }
    pub fn save_video(&self, video: Video) -> Result<(), String> {
        video.layout().map_err(|e| e.to_string())?;
        settings::persist(&video, &self.path)
            .map_err(|_| "无法保存画面设置，请检查配置目录。".to_string())?;
        *self.shared.video.lock().unwrap_or_else(|e| e.into_inner()) = video;
        self.shared.video_changed.store(true, Release);
        Ok(())
    }

    pub fn subscribe(&self) -> Option<tokio::sync::watch::Receiver<StreamUpdate>> {
        if self.shared.updates.receiver_count() >= 4 {
            return None;
        }
        let subscriber = self.shared.updates.subscribe();
        // The timer skips samples while no panel is open.
        if self.shared.updates.receiver_count() == 1 {
            self.publish_performance();
        }
        Some(subscriber)
    }

    pub fn publish_performance(&self) {
        if self.shared.updates.receiver_count() == 0 || self.shared.stopped() {
            return;
        }
        let s = self
            .shared
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if s.phase == "streaming" {
            self.shared.publish(&s);
        }
    }

    pub fn subscribe_inputs(&self) -> Option<tokio::sync::watch::Receiver<InputUpdate>> {
        if self.input_updates.receiver_count() >= 4 {
            return None;
        }
        let rx = self.input_updates.subscribe();
        self.publish_inputs();
        Some(rx)
    }

    pub fn watching_inputs(&self) -> bool {
        self.input_updates.receiver_count() > 0
    }

    pub fn publish_inputs(&self) {
        let mut next = InputUpdate::default();
        let streaming = {
            let mut s = self
                .shared
                .snapshot
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if s.phase == "streaming" && !self.shared.stopped() {
                s.refresh_tracking();
                next.peer = s.peer;
                next.fusion_sources = s.fusion_sources;
                next.controller_buttons = s.controller_buttons;
                next.passthrough_pct = s.passthrough_supported.then_some(s.passthrough_pct);
                next.arm_only = s.arm_only;
                next.gaze_active = s.gaze_active;
                next.hands_active = s.hands_active;
                true
            } else {
                false
            }
        };
        if streaming {
            if let Some(link) = self.shared.headset().as_ref() {
                let now = Instant::now();
                next.headset_buttons = link.button_state(now);
                next.dial_turn = link.turn_direction(now);
                link.update_overview(now, &mut next);
            }
            next.gestures = self.gestures.activity();
            next.face = Some(self.face().status());
        }
        self.input_updates.send_if_modified(|previous| {
            if *previous == next {
                return false;
            }
            *previous = next;
            true
        });
    }

    pub fn status(&self) -> Status {
        let mut current = self
            .shared
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        current.refresh_tracking();
        if self.worker.as_ref().is_none_or(JoinHandle::is_finished) {
            if !matches!(current.phase, "" | "idle" | "error") {
                current.error = Some("串流服务意外结束，请重新启动。".into());
            }
            current.phase = if current.error.is_some() && self.worker.is_some() {
                "error"
            } else {
                "idle"
            };
            current.peer = None;
            current.listen_port = None;
            current.peer_port = None;
            current.private_steamvr = None;
            current.index_fusion = None;
            current.fusion_preset = None;
            current.active_video = None;
            current.encoder_active = None;
            current.video_error = None;
            current.dynamic_supported = false;
            current.hevc_supported = false;
            current.av1_supported = false;
            current.ten_bit_supported = false;
            current.expanded_planar_supported = false;
            current.gaze_active = false;
            current.rotation_supported = false;
            current.vrs_supported = false;
            current.quad_mode = QuadMode::Stereo;
        } else if self.shared.stopped() && !matches!(current.phase, "idle" | "error") {
            current.phase = "stopping";
            current.dynamic_supported = false;
            current.hevc_supported = false;
            current.av1_supported = false;
            current.ten_bit_supported = false;
            current.expanded_planar_supported = false;
            current.gaze_active = false;
            current.rotation_supported = false;
            current.vrs_supported = false;
        }
        current.last_hfov_deg = *self.shared.last_fov.degrees.lock().unwrap();
        if !matches!(current.phase, "connected" | "streaming") {
            current.steamvr_scale = None;
            current.hfov_deg = None;
            current.passthrough_supported = false;
            current.projection_mode = None;
            current.hands_enabled = false;
            current.hands_active = [false; 2];
        } else {
            current.headset_input = self
                .shared
                .headset()
                .as_mut()
                .map(|link| link.status(Instant::now()));
        }
        if current.phase != "streaming" {
            current.fusion_sources = None;
        }
        current.telemetry = current.active_telemetry();
        current.refresh_steamvr(crate::steamvr::is_running);
        current
    }

    pub fn start(&mut self) -> io::Result<()> {
        if self.worker.as_ref().is_some_and(|w| !w.is_finished()) {
            return Err(io::Error::other("串流服务已启动或正在停止。"));
        }
        let driver = driver_dir()?;
        crate::steamvr::cleanup_layer(&driver);
        let active_interface = self.shared.preferences().listen_interface.clone();
        let sockets = network::Listeners::start(&self.shared.inventory, active_interface.as_ref())?;
        let shared = Arc::new(Shared {
            last_fov: Arc::clone(&self.shared.last_fov),
            active_interface,
            inventory: Arc::clone(&self.shared.inventory),
            updates: self.shared.updates.clone(),
            setup: Arc::clone(&self.shared.setup),
            alignment: Arc::clone(&self.shared.alignment),
            pipeline: Arc::clone(&self.gestures.pipeline),
            audio: Arc::clone(&self.shared.audio),
            face: Arc::clone(&self.shared.face),
            preferences: Mutex::new(self.shared.preferences().clone()),
            preference_file: Mutex::new(self.path.with_file_name("settings-v1.json")),
            lab: Mutex::new(self.lab()),
            video: Mutex::new(self.video()),
            ..Default::default()
        });
        shared.set_sharing(self.share_inputs());
        let state = Arc::clone(&shared);
        // Publish only after spawn succeeds, before the worker can connect.
        let mut initial = state.snapshot.lock().unwrap();
        initial.phase = "listening";
        initial.listen_port = Some(PORT);
        let worker = thread::Builder::new()
            .name("steamvr-stream".into())
            .spawn(move || {
                let result = serve(&shared, &driver, sockets);
                shared.set_sharing(false);
                shared.update(|s| {
                    let error = result
                        .err()
                        .filter(|_| !shared.stopped())
                        .map(|e| e.to_string());
                    *s = Status {
                        phase: if error.is_some() { "error" } else { "idle" },
                        error,
                        ..Status::default()
                    };
                });
            })?;
        state.publish(&initial);
        drop(initial);
        self.shared = state;
        self.worker = Some(worker);
        Ok(())
    }
    pub fn stop(&self) {
        if !self.shared.stop.swap(true, Relaxed)
            && self.worker.as_ref().is_some_and(|w| !w.is_finished())
        {
            let s = self
                .shared
                .snapshot
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            self.shared.publish(&s);
        }
        self.shared.audio.cancel();
        self.shared.face.disconnect();
        self.shared.set_sharing(false);
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        self.wireless = wireless::Control::default();
        self.stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn driver_dir() -> io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let root = exe.parent().ok_or(io::ErrorKind::NotFound)?;
    let name = "psvrp_pro";
    let mut driver = root.join(name);
    if cfg!(debug_assertions) && !driver.is_dir() {
        driver = root.join("../native").join(name);
    }
    if !driver.join("bin/win64/driver_psvrp_pro.dll").is_file()
        || !driver.join("driver.vrdrivermanifest").is_file()
    {
        return Err(io::Error::other(
            "缺少 psvrp_pro 头显驱动，请重新构建桌面程序。",
        ));
    }
    Ok(driver)
}

fn lan(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V4(v) if v.is_private() || v.is_loopback() || v.is_link_local())
}

fn discovery(socket: &UdpSocket) {
    let mut buf = [0; 64];
    if let Ok((n, src)) = socket.recv_from(&mut buf)
        && lan(src.ip())
        && &buf[..n] == b"PSVRP_DISCOVER_1"
    {
        let _ = socket.send_to(b"PSVRP_HOST_1", src);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Tracking {
    pose: Pose,
    gaze: Gaze,
}
impl Tracking {
    fn read(input: &mut impl Read) -> io::Result<Self> {
        let pose = Pose::read(input)?;
        let mut gaze = Gaze::read(input)?;
        // Relative times are from the same headset's monotonic clock. Reject
        // delayed samples even if a fresh POS1 keeps arriving during a blink.
        if gaze.sample_ns.abs_diff(pose.sample_ns) > 150_000_000 {
            gaze = Gaze::MISSING;
        }
        Ok(Self { pose, gaze })
    }
    fn publish(self, host: &mut Host, id: u64) -> io::Result<()> {
        host.publish_gaze(self.gaze.sample_ns, self.gaze.rotation);
        host.publish_pose(id, self.pose.values)
            .map_err(io::Error::other)
    }
}

enum HeadsetPacket {
    Timing(telemetry::Sample),
    Floor(floor::Floor),
    Face(Option<face::Frame>),
    Dial(dial::Sample),
    SpatialAck(bool),
    Catalog(alignment::Inventory),
    Ack(alignment::Ack),
    Anchor(alignment::Report),
    Sample(Tracking),
    Hands(Box<Hands>),
    Ready(u32),
}

impl HeadsetPacket {
    fn read(input: &mut impl Read) -> io::Result<Self> {
        let mut packet = [0; 80];
        input.read_exact(&mut packet[..4])?;
        match &packet[..4] {
            b"XTM1" => telemetry::Sample::read(input).map(Self::Timing),
            b"XFL1" => floor::Floor::read(input).map(Self::Floor),
            b"XFC2" => face::Frame::read(input).map(Self::Face),
            b"XAT1" => {
                let mut ack = [0; 4];
                input.read_exact(&mut ack)?;
                match u32::from_be_bytes(ack) {
                    0 => Ok(Self::SpatialAck(false)),
                    1 => Ok(Self::SpatialAck(true)),
                    _ => Err(io::ErrorKind::InvalidData.into()),
                }
            }
            b"XHI1" | b"XHI2" => dial::Sample::read(input, packet[3] == b'2').map(Self::Dial),
            b"XAL1" => alignment::Inventory::read(input).map(Self::Catalog),
            b"XAK1" => alignment::Ack::read(input).map(Self::Ack),
            b"XRA2" => alignment::Report::read(input).map(Self::Anchor),
            b"XRA3" => alignment::Report::read_all(input).map(Self::Anchor),
            b"HND1" => Hands::read(&mut packet[..4].chain(input))
                .map(Box::new)
                .map(Self::Hands),
            b"RDY1" => {
                let mut render = [0; 4];
                input.read_exact(&mut render)?;
                Ok(Self::Ready(u32::from_be_bytes(render)))
            }
            b"POS1" => {
                input.read_exact(&mut packet[4..])?;
                Ok(Self::Sample(Tracking::read(&mut packet.as_slice())?))
            }
            _ => Err(io::ErrorKind::InvalidData.into()),
        }
    }
}

#[derive(Default)]
struct Incoming {
    samples: [Option<Tracking>; 2],
    // A TCP read may split right after EYE1. Keep a copy of the matching
    // pose for HND1 even if the video pump already consumed that POS1.
    hands: Option<(Tracking, Box<Hands>)>,
    ready: Option<u32>,
}

fn match_hands(pending: &mut Option<Tracking>, hands: &Hands) -> Option<Tracking> {
    pending.take().filter(|s| {
        s.pose.id == hands.pose_id && s.pose.sample_ns.abs_diff(hands.sample_ns) <= 150_000_000
    })
}

enum LayoutSwitch {
    Queueing,
    Awaiting(Instant),
}

#[derive(Debug)]
enum Step {
    Version,
    ResumeId,
    Projection(Video),
    Tracking(Video, Optics),
    Headset(Video, Optics, Tracking),
}

// Only the current in-memory runtime and its pending joins hold these bytes.
// The audio handshake always creates its own independent channel credentials.
#[derive(Clone, Copy, PartialEq, Eq)]
struct ResumeId([u8; 16]);

impl ResumeId {
    fn fresh() -> io::Result<Self> {
        let mut bytes = [0; 16];
        SystemRandom::new()
            .fill(&mut bytes)
            .map_err(|_| io::Error::other("cannot allocate resume ID"))?;
        if bytes == [0; 16] {
            return Err(io::Error::other("empty resume ID"));
        }
        Ok(Self(bytes))
    }
}

#[derive(Clone, Copy)]
struct Peer {
    ip: IpAddr,
    resume: Option<ResumeId>,
}

enum Greeting {
    Legacy,
    Manual(ResumeId),
    Automatic(ResumeId),
}

struct Negotiated {
    peer: Peer,
    video: Video,
    optics: Optics,
    first: Tracking,
}

#[derive(Clone, Copy, Default)]
struct Capabilities {
    telemetry: bool,
    floor: bool,
    // None for legacy peers. Some(false) still permits a live capture request.
    face: Option<bool>,
    anchors: bool,
    multi: bool,
    offered_private: Option<bool>,
    spatial: alignment::Policy,
    anchor_preview: bool,
    hevc: bool,
    av1: bool,
    ten_bit: bool,
    expanded_planar: bool,
    vrs: bool,
    dynamic: bool,
    hands: bool,
    controls: bool,
    dial: bool,
    extended: bool,
}

impl Capabilities {
    fn compatible_video(self, mut desired: Video) -> Video {
        if !self.expanded_planar && desired.codec != Codec::Hevc444 {
            desired.codec = desired.codec.without_packing();
        }
        if !self.ten_bit || desired.encoder == settings::Encoder::Amf {
            desired.codec = match desired.codec.without_packing() {
                Codec::Av1Ten => Codec::Av1,
                Codec::Hevc10 => Codec::Hevc,
                other => other,
            };
        }
        if desired.codec == Codec::Av1 && (!self.av1 || desired.encoder == settings::Encoder::Amf) {
            desired.codec = Codec::Hevc;
        }
        if !self.hevc {
            desired.codec = Codec::Avc;
        }
        desired
    }

    fn live_target(self, active: Video, desired: Video) -> Video {
        if self.dynamic {
            // The driver's texture sets and the implicit layer belong to
            // vrserver. Keep them unchanged across live edits and standby.
            self.compatible_video(Video {
                quad_views: active.quad_views,
                encoder: active.encoder,
                ..desired
            })
        } else {
            // Changing the encoder preset or bitrate never needs a new decoder.
            Video {
                mbps: desired.mbps,
                preset: desired.preset,
                ..active
            }
        }
    }
}

/// A client may have to wait for the user to approve gaze tracking. Pending
/// sockets must not monopolize the listener, prevent discovery or delay stop.
struct Pending {
    socket: TcpStream,
    audio: Option<audio_live::Offer>,
    headset: Option<dial::Link>,
    caps: Capabilities,
    ip: IpAddr,
    greeting: Greeting,
    step: Step,
    deadline: Instant,
    data: [u8; 92],
    used: usize,
}
impl Pending {
    fn new(socket: TcpStream, ip: IpAddr) -> io::Result<Self> {
        socket.set_nodelay(true)?;
        socket.set_nonblocking(true)?;
        Ok(Self {
            socket,
            audio: None,
            headset: None,
            caps: Capabilities::default(),
            ip,
            greeting: Greeting::Legacy,
            step: Step::Version,
            deadline: Instant::now() + HELLO_TIMEOUT,
            data: [0; 92],
            used: 0,
        })
    }

    // A headset may still be waiting on eye permission or XR focus. A clean
    // cancellation is distinguishable from a socket lost during wake-up.
    fn cancel(mut self) {
        if !matches!(self.step, Step::Version) || !matches!(self.greeting, Greeting::Legacy) {
            self.end();
        }
    }

    fn end(&mut self) {
        let _ = self.socket.write_all(b"END1");
        let _ = self.socket.shutdown(Shutdown::Write);
    }

    // Admission never mutates the retained peer. A candidate becomes the
    // owner only after its projection and first tracking sample validate.
    fn admitted_peer(&mut self, retained: Option<Peer>) -> io::Result<Peer> {
        let (allowed, resume) = match self.greeting {
            Greeting::Automatic(id) => (retained.and_then(|p| p.resume) == Some(id), Some(id)),
            Greeting::Manual(id) => (retained.is_none_or(|p| p.ip == self.ip), Some(id)),
            Greeting::Legacy => (retained.is_none_or(|p| p.ip == self.ip), None),
        };
        if !allowed {
            self.end();
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(Peer {
            ip: self.ip,
            resume,
        })
    }

    fn advance(
        &mut self,
        video: Video,
        previous: Option<(Peer, Optics)>,
        audio: &audio_live::Control,
        alignment: Option<bool>,
        face_enabled: bool,
    ) -> io::Result<Option<Negotiated>> {
        if Instant::now() >= self.deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        loop {
            let length = match self.step {
                Step::Version => 4,
                Step::ResumeId => 16,
                Step::Projection(_) => 92,
                Step::Tracking(_, _) => 80, // POS1 followed by EYE1, even when gaze is missing.
                Step::Headset(..) => 72,
            };
            match self.socket.read(&mut self.data[self.used..length]) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.used += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(e) => return Err(e),
            }
            if self.used != length {
                continue;
            }
            self.used = 0;
            let peer = previous.map(|(p, _)| p);
            match self.step {
                Step::ResumeId => {
                    let mut id = [0; 16];
                    id.copy_from_slice(&self.data[..16]);
                    self.data[..16].fill(0);
                    self.greeting = Greeting::Automatic(ResumeId(id));
                    self.admitted_peer(peer)?;
                    self.socket.write_all(b"OKR1")?;
                    self.step = Step::Version;
                }
                Step::Version => {
                    // One optional prefix only. NEW1 and plain PSPx retain
                    // the original same-IP rule when SteamVR is standing by.
                    if matches!(self.greeting, Greeting::Legacy) && &self.data[..4] == b"RSM1" {
                        self.step = Step::ResumeId;
                        continue;
                    }
                    self.admitted_peer(peer)?;
                    if matches!(self.greeting, Greeting::Legacy) && &self.data[..4] == b"NEW1" {
                        let id = ResumeId::fresh()?;
                        let mut reply = [0; 20];
                        reply[..4].copy_from_slice(b"RSM1");
                        reply[4..].copy_from_slice(&id.0);
                        self.socket.write_all(&reply)?;
                        self.greeting = Greeting::Manual(id);
                        continue;
                    }
                    let input = &self.data[..length];
                    if !matches!(
                        input,
                        b"PSP4"
                            | b"PSP5"
                            | b"PSP6"
                            | b"PSP7"
                            | b"PSP8"
                            | b"PSP9"
                            | b"PSPA"
                            | b"PSPB"
                            | b"PSPC"
                            | b"PSPD"
                            | b"PSPE"
                            | b"PSPF"
                            | b"PSPG"
                            | b"PSPH"
                            | b"PSPI"
                            | b"PSPJ"
                            | b"PSPK"
                            | b"PSPL"
                            | b"PSPM"
                            | b"PSPN"
                            | b"PSPO"
                            | b"PSPP"
                            | b"PSPQ"
                            | b"PSPR"
                            | b"PSPS"
                            | b"PSPT"
                            | b"PSPU"
                            | b"PSPV"
                            | b"PSPW"
                            | b"PSPX"
                            | b"PSPY"
                            | b"PSPZ"
                            | b"PSQ1"
                            | b"PSQ9"
                            | b"PSR1"
                            | b"PSR9"
                            | b"PSS1"
                            | b"PSS9"
                    ) {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "unsupported VID4 handshake",
                        ));
                    }
                    self.caps.hevc = matches!(
                        input,
                        b"PSP5"
                            | b"PSP7"
                            | b"PSP9"
                            | b"PSPB"
                            | b"PSPD"
                            | b"PSPF"
                            | b"PSPH"
                            | b"PSPJ"
                            | b"PSPL"
                            | b"PSPN"
                            | b"PSPP"
                            | b"PSPR"
                            | b"PSPT"
                            | b"PSPV"
                            | b"PSPX"
                            | b"PSPZ"
                            | b"PSQ1"
                            | b"PSQ9"
                            | b"PSR1"
                            | b"PSR9"
                            | b"PSS1"
                            | b"PSS9"
                    );
                    self.caps.expanded_planar = matches!(input, b"PSS1" | b"PSS9");
                    self.caps.ten_bit =
                        self.caps.expanded_planar || matches!(input, b"PSR1" | b"PSR9");
                    self.caps.av1 = self.caps.ten_bit || matches!(input, b"PSQ1" | b"PSQ9");
                    self.caps.telemetry = self.caps.av1 || matches!(input, b"PSPY" | b"PSPZ");
                    self.caps.floor = matches!(
                        input,
                        b"PSPW" | b"PSPX" | b"PSPY" | b"PSPZ" | b"PSQ1" | b"PSR1" | b"PSS1"
                    );
                    self.caps.face = (self.caps.floor || matches!(input, b"PSPU" | b"PSPV"))
                        .then_some(face_enabled);
                    let switchable = self.caps.face.is_some()
                        || matches!(input, b"PSPQ" | b"PSPR" | b"PSPS" | b"PSPT");
                    let preview =
                        switchable || matches!(input, b"PSPM" | b"PSPN" | b"PSPO" | b"PSPP");
                    self.caps.extended = self.caps.face.is_some()
                        || matches!(
                            input,
                            b"PSPK" | b"PSPL" | b"PSPO" | b"PSPP" | b"PSPS" | b"PSPT"
                        );
                    self.caps.dial = self.caps.extended || matches!(input, b"PSPI" | b"PSPJ");
                    let catalog = preview || self.caps.dial || matches!(input, b"PSPG" | b"PSPH");
                    let negotiated = catalog || matches!(input, b"PSPE" | b"PSPF");
                    self.caps.offered_private = catalog.then_some(alignment.is_none());
                    self.caps.spatial = match alignment {
                        Some(on) if switchable => alignment::Policy::Live(on),
                        Some(true) if catalog => alignment::Policy::Fixed,
                        _ => alignment::Policy::Unavailable,
                    };
                    // Preview suspends this socket. The headset needs a resume
                    // ID for this connection to return to the running game.
                    self.caps.anchor_preview = preview
                        && self.caps.spatial.available()
                        && !matches!(self.greeting, Greeting::Legacy);
                    self.caps.multi =
                        self.caps.spatial.available() || matches!(input, b"PSPC" | b"PSPD");
                    self.caps.anchors = self.caps.multi || matches!(input, b"PSPA" | b"PSPB");
                    self.caps.controls = negotiated
                        || self.caps.anchors
                        || matches!(input, b"PSP8" | b"PSP9" | b"PSQ9" | b"PSR9" | b"PSS9");
                    self.caps.hands = self.caps.controls || matches!(input, b"PSP6" | b"PSP7");
                    // A reconnect must match the encoder still running in the
                    // driver. Keep its codec even across standby.
                    if previous.is_some() && video.codec != self.caps.compatible_video(video).codec
                    {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "Headset does not support the active video codec",
                        ));
                    }
                    let video = self.caps.compatible_video(video);
                    video.layout()?.write_offer(&mut self.socket, true)?;
                    self.audio = Some(audio.offer(&mut self.socket)?);
                    if negotiated {
                        let mut policy = *b"XAS1\0\0\0\0";
                        policy[7] = self.caps.spatial.offer();
                        self.socket.write_all(&policy)?;
                    }
                    if let Some(on) = self.caps.face {
                        self.socket.write_all(&face::request(on))?;
                    }
                    self.step = Step::Projection(video);
                    self.deadline = Instant::now() + XR_READY;
                }
                Step::Projection(v) => {
                    // Reuse the applied projection for this SteamVR session,
                    // but always negotiate VRS again for the new renderer.
                    let (requested, vrs_supported, dynamic, hands) =
                        Optics::read_legend_request(&mut &self.data[..length])?;
                    if hands && !self.caps.hands {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    self.caps.hands = hands;
                    self.caps.vrs = vrs_supported;
                    self.caps.dynamic = dynamic;
                    let applied = previous.map_or(requested, |(_, optics)| optics);
                    applied.write(&mut self.socket)?;
                    self.step = Step::Tracking(v, applied);
                    self.deadline = Instant::now() + Duration::from_secs(5);
                }
                Step::Tracking(v, optics) | Step::Headset(v, optics, _) => {
                    let first = if let Step::Headset(_, _, first) = self.step {
                        if &self.data[..4] != b"XHI2" {
                            return Err(io::ErrorKind::InvalidData.into());
                        }
                        let sample = dial::Sample::read(&mut &self.data[4..length], true)?;
                        let mut link = dial::Link::default();
                        link.receive(sample, Instant::now())?;
                        self.headset = Some(link);
                        first
                    } else {
                        let first = Tracking::read(&mut &self.data[..length])?;
                        if self.caps.extended {
                            self.step = Step::Headset(v, optics, first);
                            continue;
                        }
                        first
                    };
                    let peer = self.admitted_peer(peer)?;
                    self.socket.set_nonblocking(false)?;
                    // A decoder/swapchain rebuild may briefly pause POS1.
                    self.socket.set_read_timeout(Some(if self.caps.dynamic {
                        CHANGE_TIMEOUT
                    } else {
                        Duration::from_secs(2)
                    }))?;
                    self.socket
                        .set_write_timeout(Some(Duration::from_secs(2)))?;
                    return Ok(Some(Negotiated {
                        peer,
                        video: v,
                        optics,
                        first,
                    }));
                }
            }
        }
    }
}

struct Live {
    runtime: Runtime,
    // Keep read-only base station diagnostics until SteamVR itself exits.
    station_session: Option<alignment::Session>,
    private_steamvr: bool,
    host: Host,
    optics: Optics,
    video: Video,
    changing: Option<Video>,
    peer: Peer,
    pose_base: u64,
    hands: Option<HandWorker>,
    controls: Arc<Mutex<Controls>>,
}

impl Drop for Live {
    fn drop(&mut self) {
        self.station_session.take();
        self.runtime.shutdown(&self.host);
    }
}

impl Live {
    fn launch(
        driver: &Path,
        negotiated: &Negotiated,
        pipeline: Option<Arc<Mutex<Pipeline>>>,
        prefs: Preferences,
    ) -> io::Result<Self> {
        let Negotiated {
            peer,
            video,
            optics,
            first,
        } = *negotiated;
        let mut host = Host::create(MAPPING_NAME, video.config()?)?;
        host.set_encoder(video.encoder as u32);
        host.set_projection_correction(prefs.passthrough.projection_correction);
        host.set_optics(optics.0).map_err(io::Error::other)?;
        first.publish(&mut host, first.pose.id)?;
        let hands = pipeline.and_then(|pipeline| {
            HandWorker::start(pipeline)
                .inspect_err(|err| eprintln!("Hand tracking unavailable: {err}"))
                .ok()
        });
        let runtime = Runtime::launch(
            driver,
            video.quad_views,
            hands.as_ref().map(|h| h.sources.as_slice()),
            prefs.private_steamvr,
            prefs.index_fusion,
            prefs.fusion_preset(),
        )?;
        Ok(Self {
            runtime,
            station_session: None,
            private_steamvr: prefs.private_steamvr,
            host,
            optics,
            video,
            changing: None,
            peer,
            pose_base: 0,
            // A dial can still control CTL1 if the hand worker is unavailable.
            controls: hands
                .as_ref()
                .map(|h| h.controls.clone())
                .unwrap_or_default(),
            hands,
        })
    }

    // A request belongs to the driver mapping. It can outlive the socket
    // that initiated it, in which case the next offer must use its result.
    fn poll_change(&mut self, shared: &Shared) -> bool {
        // The PC projection can change during encoder reconfiguration or
        // while waiting for the headset to wake. No CTL1 support is required.
        if let Some(calibrated) = shared.take_projection_change() {
            self.host.set_projection_correction(calibrated);
        }
        let Some(result) = self.host.video_reply() else {
            return false;
        };
        let next = self.changing.take().expect("one PVR1 request in flight");
        if let Err(code) = result {
            shared.update(|s| {
                s.video_error = Some(format!(
                    "驱动未能应用画面设置（0x{code:08X}），已保留当前画面。"
                ));
            });
            return false;
        }
        let reset_decoders =
            self.video.render_size != next.render_size || self.video.codec != next.codec;
        self.video = next;
        self.runtime.sync_resolution(&next);
        if !reset_decoders {
            shared.update(|s| s.active_video = Some(next));
        }
        reset_decoders
    }

    fn request_change(&mut self, shared: &Shared, caps: Capabilities) {
        if self.changing.is_some() || !shared.video_changed.swap(false, Acquire) {
            return;
        }
        let desired = shared.video();
        // SteamVR preferences are independent of encoder and decoder capabilities.
        if self.video.sync_steamvr_resolution != desired.sync_steamvr_resolution {
            self.video.sync_steamvr_resolution = desired.sync_steamvr_resolution;
            self.runtime.sync_resolution(&self.video);
            shared.update(|s| {
                if let Some(active) = &mut s.active_video {
                    active.sync_steamvr_resolution = desired.sync_steamvr_resolution;
                }
            });
        }
        let next = caps.live_target(self.video, desired);
        shared.update(|s| s.video_error = None);
        if next == self.video {
            return;
        }
        if self
            .host
            .request_video(next.render_size, next.mbps, next.preset, next.codec)
            .is_ok()
        {
            self.changing = Some(next);
        } else {
            shared
                .update(|s| s.video_error = Some("当前驱动不支持实时调整，请更新桌面版。".into()));
        }
    }
}

fn horizontal_fov(optics: Optics) -> f32 {
    optics
        .0
        .iter()
        .map(|v| (v[1].atan() - v[0].atan()).to_degrees())
        .sum::<f32>()
        / 2.
}

fn serve(shared: &Shared, driver: &Path, mut sockets: network::Listeners) -> io::Result<()> {
    let mut live: Option<Live> = None;
    let mut pending: Vec<Pending> = vec![];
    let mut resume_caps = Capabilities::default();
    while !shared.stopped() {
        if let Some(run) = &mut live {
            // A sleeping HMD has no lease. Live owns vrserver until an
            // explicit stop, runtime exit or a fatal driver failure.
            if run.runtime.check().is_err() {
                live = None;
                pending.drain(..).for_each(Pending::cancel);
                shared.listening(None);
            } else {
                if run.poll_change(shared) {
                    shared.update(|s| s.active_video = Some(run.video));
                }
                // Allow a user to return to AVC or a lower resolution if the
                // headset could not start both decoders. Never change a layout
                // after handing out an offer on a pending connection.
                if pending.is_empty() && run.host.applied_optics().is_some() {
                    run.request_change(shared, resume_caps);
                }
                let _ = run.host.try_frame();
            }
        }
        if let Some(choice) = &shared.active_interface
            && sockets.refresh(&shared.inventory, choice)?
        {
            pending.drain(..).for_each(Pending::cancel);
        }
        if let Some(socket) = &sockets.udp {
            discovery(socket);
        }
        match sockets.accept() {
            Ok((socket, addr)) => {
                if lan(addr.ip())
                    && pending.len() < MAX_PENDING
                    && let Ok(p) = Pending::new(socket, addr.ip())
                {
                    pending.push(p);
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::ConnectionAborted
                        | io::ErrorKind::ConnectionReset
                        | io::ErrorKind::Interrupted
                        | io::ErrorKind::NetworkDown
                        | io::ErrorKind::NetworkUnreachable
                        | io::ErrorKind::TimedOut
                ) => {}
            Err(e) => return Err(e),
        }
        if live.as_ref().is_some_and(|l| l.changing.is_some()) {
            // A driver reconfiguration delays offers, never the deadline.
            pending.retain(|p| Instant::now() < p.deadline);
            thread::sleep(Duration::from_millis(4));
            continue;
        }
        let mut ready = None;
        let mut i = 0;
        while i < pending.len() {
            let video = live.as_ref().map_or_else(|| shared.video(), |l| l.video);
            let prefs = shared.preferences();
            match pending[i].advance(
                video,
                live.as_ref().map(|l| (l.peer, l.optics)),
                &shared.audio,
                (!live
                    .as_ref()
                    .map_or(prefs.private_steamvr, |run| run.private_steamvr))
                .then_some(prefs.alignment),
                shared.face.enabled(),
            ) {
                Ok(Some(values)) => {
                    ready = Some((pending.swap_remove(i), values));
                    break;
                }
                Ok(None) => i += 1,
                Err(_) => {
                    pending.swap_remove(i);
                }
            }
        }
        let Some((client, negotiated)) = ready else {
            thread::sleep(Duration::from_millis(if pending.is_empty() {
                20
            } else {
                4
            }));
            continue;
        };
        pending.drain(..).for_each(Pending::cancel);
        if shared.stopped() {
            client.cancel();
            break;
        }
        // Never tear down the user's running game to add or remove a
        // driver on wake. Use only capabilities available on both sides.
        let Negotiated {
            peer,
            video,
            optics,
            first,
        } = negotiated;
        let prefs = shared.connected(
            peer.ip,
            client.socket.peer_addr().ok().map(|addr| addr.port()),
            video,
            optics,
            client.caps,
            live.as_ref().map(|run| run.private_steamvr),
        );
        shared.connect_headset(client.caps.dial, client.headset);
        let run = match &mut live {
            Some(run) => {
                if !matches!(client.greeting, Greeting::Automatic(_)) {
                    *run.controls.lock().unwrap() = Default::default();
                }
                run.peer = peer;
                run.host.reset();
                run.host
                    .set_projection_correction(prefs.passthrough.projection_correction);
                run
            }
            None => {
                match Live::launch(
                    driver,
                    &negotiated,
                    client.caps.hands.then(|| Arc::clone(&shared.pipeline)),
                    prefs,
                ) {
                    Ok(run) => live.insert(run),
                    Err(e) => {
                        shared.connect_headset(false, None);
                        shared.listening(Some(&e));
                        continue;
                    }
                }
            }
        };
        shared.update(|s| {
            s.hands_enabled = run.hands.is_some() && client.caps.hands;
            s.index_fusion = Some(run.runtime.index_fusion());
        });
        let sound = shared.audio.start(client.audio, run.peer.ip);
        // Include changes saved during negotiation or a previous legacy connection.
        shared.video_changed.store(true, Release);
        run.station_session.take();
        let alignment = (!run.private_steamvr).then(|| {
            // Serialize initialization with panel edits, including any change
            // made while the headset was waiting for permission or XR focus.
            let prefs = shared.preferences();
            shared.alignment.start(
                run.runtime.alignment_source(),
                client.caps.spatial,
                client.caps.anchor_preview,
                prefs.alignment,
            )
        });
        run.host.set_overlay(shared.environment().protect_overlay);
        let local = client.socket.local_addr().ok();
        let result = pump(shared, run, client.socket, first, &sockets, client.caps);
        // Persist off the frame path, only after successful video delivery.
        if let Some(std::net::SocketAddr::V4(addr)) = local
            && shared.snapshot.lock().unwrap().phase == "streaming"
        {
            shared.inventory.remember(*addr.ip());
        }
        shared.connect_headset(false, None);
        // Publish unworn immediately, before waiting on any audio/IPC teardown.
        run.host.reset();
        if let Some(session) = alignment {
            session.disconnect();
            run.station_session = Some(session);
        }
        if let Some(worker) = &run.hands {
            worker.reset();
        } else {
            run.controls.lock().unwrap().suspend();
        }
        shared.update(|s| {
            s.gaze_at = None;
            s.hand_at = [None; 2];
            s.hands_enabled = false;
            s.passthrough_supported = false;
            s.projection_mode = None;
            s.fusion_sources = None;
            s.rotation_supported = false;
            s.vrs_supported = false;
            s.dynamic_supported = false;
            s.hevc_supported = false;
            s.av1_supported = false;
            s.ten_bit_supported = false;
            s.expanded_planar_supported = false;
        });
        drop(sound);
        if let Some(writer) = shared.inputs().as_mut() {
            writer.clear();
        }
        if shared.stopped() {
            break;
        }
        if let Err(e) = result {
            live = None;
            shared.listening(Some(&e));
            continue;
        }
        resume_caps = client.caps;
        shared.reconnecting(run.video);
    }
    pending.into_iter().for_each(Pending::cancel);
    Ok(())
}

struct Resolution(bool);

impl Drop for Resolution {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balance only a successful begin call on this process.
            unsafe {
                timeEndPeriod(1);
            }
        }
    }
}

// SteamVR may stop delivering new pictures while a dashboard is opening or
// the game is loading. Modern receivers accept a repeated XFS1 between full
// frames. An unchanged value leaves the capture epoch and permissions intact.
// This keeps the 8 s receiver read deadline alive without replaying any video.
struct VideoHeartbeat {
    sent: Option<bool>,
    last_write: Instant,
}

impl VideoHeartbeat {
    fn refresh(&mut self, out: &mut impl Write, enabled: bool, now: Instant) -> io::Result<()> {
        if let Some(previous) = self.sent
            && (previous != enabled
                || now.duration_since(self.last_write) >= Duration::from_secs(2))
        {
            out.write_all(&face::request(enabled))?;
            self.sent = Some(enabled);
            self.last_write = now;
        }
        Ok(())
    }
}

fn pump(
    shared: &Shared,
    run: &mut Live,
    stream: TcpStream,
    first: Tracking,
    tcp: &network::Listeners,
    caps: Capabilities,
) -> io::Result<()> {
    // SAFETY: process-local timing request for the PVR1 polling loop.
    let _resolution = Resolution(unsafe { timeBeginPeriod(1) } == 0);
    let mut frequency = 0;
    // SAFETY: a valid pointer to an i64 counter.
    unsafe {
        QueryPerformanceFrequency(&mut frequency);
    }
    let (mut session, frames) = Session::new();
    let last = Mutex::new(Incoming {
        samples: [None, Some(first)],
        hands: None,
        ready: None,
    });
    let mut reader = stream.try_clone()?;
    let mut writer = stream.try_clone()?;
    let base = run.pose_base;
    let personal = !run.private_steamvr;
    let mut profile = AadtProfile::new(run.video.render_size)?.with_codec(run.video.codec);
    let host_timing = Mutex::new(telemetry::Host::default());
    let _face_session = shared.face.connect(caps.face.is_some());
    thread::scope(|scope| {
        let rx = scope.spawn(|| {
            let mut id = first.pose.id;
            let mut last_head = first.pose.values;
            let mut for_hands = None;
            let mut for_face = None;
            let mut last_face = 0;
            let mut floor = floor::Floor::default();
            let mut timing = telemetry::Window::default();
            let mut tcp_stats = telemetry::TcpStats::default();
            let invalidate = || {
                *host_timing.lock().unwrap() = telemetry::Host::default();
                let mut status = shared.snapshot.lock().unwrap();
                status.telemetry = None;
                status.telemetry_at = None;
                status.frames
            };
            while let Ok(packet) = HeadsetPacket::read(&mut reader) {
                let sample = match packet {
                    HeadsetPacket::Timing(row) => {
                        if !caps.telemetry {
                            break;
                        }
                        match timing.push(row) {
                            telemetry::Feedback::Pending => {}
                            telemetry::Feedback::Discontinuity => {
                                invalidate();
                                tcp_stats = telemetry::TcpStats::default();
                            }
                            telemetry::Feedback::Complete(mut report) => {
                                let now = Instant::now();
                                host_timing.lock().unwrap().finish(&mut report, now);
                                tcp_stats.sample(&reader, &mut report);
                                shared.update(|s| {
                                    s.telemetry = Some(report);
                                    s.telemetry_at = Some(now);
                                });
                            }
                        }
                        continue;
                    }
                    HeadsetPacket::Floor(mut next) => {
                        if !caps.floor {
                            break;
                        }
                        if next.source == 0 {
                            next.y = floor.y;
                        }
                        let dy = next.y - floor.y;
                        last_head[1] += dy;
                        if personal {
                            shared.alignment.floor_update(next.generation, next.y);
                        }
                        floor = next;
                        continue;
                    }
                    HeadsetPacket::Face(frame) => {
                        if caps.face.is_none() {
                            break;
                        }
                        if let (Some((ns, at)), Some(frame)) = (for_face.take(), frame)
                            && frame.ns == ns
                            && ns > last_face
                            && Instant::now().saturating_duration_since(at)
                                < Duration::from_millis(250)
                        {
                            last_face = ns;
                            shared.face.submit(frame);
                        }
                        continue;
                    }
                    HeadsetPacket::Dial(sample) => {
                        if !caps.dial
                            || caps.extended != sample.extended()
                            || shared.receive_headset(sample).is_err()
                        {
                            break;
                        }
                        continue;
                    }
                    HeadsetPacket::SpatialAck(enabled) => {
                        if !shared.alignment.confirm_switch(enabled) {
                            break;
                        }
                        continue;
                    }
                    HeadsetPacket::Catalog(inventory) => {
                        if !caps.spatial.available() {
                            break;
                        }
                        shared.alignment.inventory(inventory);
                        continue;
                    }
                    HeadsetPacket::Ack(ack) => {
                        if !caps.spatial.available() {
                            break;
                        }
                        shared.alignment.ack(ack);
                        continue;
                    }
                    HeadsetPacket::Anchor(report) => {
                        if !caps.anchors || caps.multi != report.multi {
                            break;
                        }
                        if caps.spatial.available() {
                            shared
                                .alignment
                                .report_at(report, [last_head[0], last_head[1], last_head[2]]);
                        }
                        continue;
                    }
                    HeadsetPacket::Hands(mut hands) => {
                        if !caps.hands {
                            break;
                        }
                        if let Some(sample) = match_hands(&mut for_hands, &hands) {
                            floor.hands(&mut hands);
                            last.lock().unwrap().hands = Some((sample, hands));
                        }
                        continue;
                    }
                    HeadsetPacket::Ready(render) => {
                        // Invalidate feedback before exposing the ACK to the worker.
                        if caps.telemetry {
                            timing.resized(invalidate());
                            tcp_stats = telemetry::TcpStats::default();
                        }
                        if !caps.dynamic || last.lock().unwrap().ready.replace(render).is_some() {
                            break;
                        }
                        continue;
                    }
                    HeadsetPacket::Sample(mut sample) => {
                        sample.pose.values[1] += floor.y;
                        sample
                    }
                };
                let pose = sample.pose;
                if pose.id <= id || shared.stopped() {
                    break;
                }
                id = pose.id;
                last_head = pose.values;
                for_hands = Some(sample);
                for_face = caps.face.map(|_| (pose.sample_ns, Instant::now()));
                let mut pending = last.lock().unwrap();
                // An early/late pair must survive a single pump iteration.
                // Keep this bounded even when the socket resumes after a stall.
                pending.samples[0] = pending.samples[1].take();
                pending.samples[1] = Some(sample);
            }
        });
        let controls = run.controls.clone();
        let host_metrics = &host_timing;
        let tx = scope.spawn(move || {
            let mut sampled = None;
            let mut last_id = 0;
            let mut last_opaque = false;
            let mut mirror = passthrough_osc::Mirror::default();
            let mut heartbeat = VideoHeartbeat {
                sent: caps.face,
                last_write: Instant::now(),
            };
            loop {
                // Also deliver a stop while SteamVR has paused picture production.
                let packet = frames.recv_timeout(Duration::from_millis(50));
                if shared.stopped() {
                    break;
                }
                if heartbeat
                    .refresh(&mut writer, shared.face.enabled(), Instant::now())
                    .is_err()
                {
                    return;
                }
                let packet = match packet {
                    Ok(packet) => packet,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        // Focus may change while SteamVR is not producing frames.
                        mirror.tick(shared, Instant::now());
                        continue;
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                };
                if caps.spatial.available()
                    && let Some(request) = shared.alignment.take_request()
                    && let Err(e) = writer.write_all(&request)
                {
                    eprintln!("Anchor request failed: {e}");
                    return;
                }
                let (request, motion) = if caps.dial {
                    shared
                        .headset()
                        .as_mut()
                        .map(|link| link.outbound(Instant::now()))
                        .unwrap_or_default()
                } else {
                    (None, None)
                };
                if let Some(request) = request
                    && let Err(e) = writer.write_all(&request)
                {
                    eprintln!("Headset input request failed: {e}");
                    return;
                }
                let change = if caps.controls {
                    let pass = shared.environment();
                    let mut controls = controls.lock().unwrap();
                    controls.environment(pass);
                    if let Some((mapping, turns, pressed)) = motion {
                        controls.dial(mapping, turns, pressed);
                    }
                    controls.take().map(|packet| {
                        (
                            packet,
                            controls.passthrough_pct(),
                            controls.arm_only(),
                            controls.room_amount(),
                        )
                    })
                } else {
                    None
                };
                if let Some((change, pct, arm_only, amount)) = change {
                    if let Err(e) = writer.write_all(&change) {
                        eprintln!("Headset control send failed: {e}");
                        return;
                    }
                    if change[4] & 3 != 0 {
                        mirror.set_level(arm_only, amount);
                        shared.update(|s| {
                            s.passthrough_pct = pct;
                            s.arm_only = arm_only;
                        });
                    }
                }
                mirror.tick(shared, Instant::now());
                let frame = match packet {
                    Output::Frame(frame) => frame,
                    Output::Change(layout) => {
                        let Ok(next) = AadtProfile::new(layout.render_width) else {
                            return;
                        };
                        if let Err(e) = layout.write_change(&mut writer) {
                            eprintln!("Video layout send failed: {e}");
                            return;
                        }
                        profile = next.with_codec(layout.codec);
                        continue;
                    }
                };
                let send_start = Instant::now();
                let experiments = shared.lab();
                if lab::sync_opaque(&mut writer, caps.telemetry, experiments, &mut last_opaque)
                    .is_err()
                {
                    eprintln!("Vulkan control send failed");
                    return;
                }
                let result = if caps.telemetry && experiments.flags & lab::STEREO != 0 {
                    frame.write_pipelined(&mut writer, profile, caps.vrs)
                } else {
                    frame.write_aadt(&mut writer, profile, caps.vrs)
                };
                if let Err(e) = result {
                    eprintln!("Video send failed: {e}");
                    return;
                }
                heartbeat.last_write = Instant::now();
                if caps.telemetry {
                    host_metrics.lock().unwrap().record(
                        send_start,
                        frame.hevc.len(),
                        frame.encode_us,
                        heartbeat.last_write.duration_since(send_start),
                    );
                }
                shared.update(|s| {
                    s.phase = "streaming";
                    s.frames = frame.id;
                    s.encode_us = frame.encode_us;
                    let started = sampled.get_or_insert_with(Instant::now);
                    if frame.id == 1 {
                        last_id = frame.id;
                    } else if started.elapsed() >= Duration::from_secs(1) {
                        s.fps = (frame.id - last_id) as f32 / started.elapsed().as_secs_f32();
                        last_id = frame.id;
                        *started = Instant::now();
                    }
                });
            }
            // Only the writer knows it is between complete access units.
            if shared.stopped() {
                let _ = writer.write_all(b"END1");
                let _ = writer.shutdown(Shutdown::Write);
            }
        });
        let result = (|| -> io::Result<()> {
            let mut ready = false;
            let mut previous_mode = QuadMode::Stereo;
            let mut last_picture = Instant::now();
            let mut first_frame = true;
            let mut last_sample = Instant::now();
            let mut switch = None;
            let mut event_requested = false;
            let mut can_change = false;
            let mut check = None;
            while !shared.stopped() && !rx.is_finished() && !tx.is_finished() {
                let Incoming {
                    samples,
                    hands,
                    ready: ack,
                } = std::mem::take(&mut *last.lock().unwrap());
                if let Some(render) = ack {
                    if !matches!(switch, Some(LayoutSwitch::Awaiting(_)))
                        || render != u32::from(run.video.render_size)
                    {
                        break;
                    }
                    // Do not send pictures captured while MediaCodec was rebuilding.
                    run.host.resume_video();
                    switch = None;
                    last_picture = Instant::now();
                    last_sample = Instant::now();
                    shared.update(|s| s.active_video = Some(run.video));
                }
                if samples.iter().any(Option::is_some) {
                    if ready {
                        let sources = run.host.fusion_sources();
                        let buttons = run.host.controller_buttons();
                        shared.update(|s| {
                            s.observe_fusion(sources);
                            s.controller_buttons = buttons;
                        });
                    }
                    let settings = shared.lab();
                    event_requested = settings.flags & lab::SCHEDULING != 0;
                    run.host.publish_lab(settings.driver_word());
                    run.host.set_overlay(shared.environment().protect_overlay);
                    if caps.dial {
                        let (held, turn) = shared
                            .headset()
                            .as_ref()
                            .map(|link| link.steam_input(Instant::now()))
                            .unwrap_or_default();
                        run.host.publish_headset_input(held, turn);
                    }
                }
                for sample in samples.into_iter().flatten() {
                    last_sample = Instant::now();
                    let pose = sample.pose;
                    let id = pose
                        .id
                        .checked_add(base)
                        .ok_or(io::ErrorKind::InvalidData)?;
                    session.track(pose)?;
                    sample.publish(&mut run.host, id)?;
                    if let Some(writer) = shared.inputs().as_mut() {
                        writer.publish(
                            id,
                            pose.sample_ns,
                            pose.values,
                            sample.gaze.sample_ns,
                            sample.gaze.rotation,
                        );
                    }
                    shared.update(|s| s.gaze_at = (sample.gaze.sample_ns != 0).then(Instant::now));
                    run.pose_base = id;
                }
                if let Some((mut tracking, mut hands)) = hands {
                    let id = hands
                        .pose_id
                        .checked_add(base)
                        .ok_or(io::ErrorKind::InvalidData)?;
                    tracking.pose.id = id;
                    hands.pose_id = id;
                    if let Some(writer) = shared.inputs().as_mut() {
                        writer.publish_hands(&hands, &tracking.pose, &tracking.gaze);
                    }
                    shared.update(|s| {
                        s.hand_at = hands
                            .hands
                            .map(|hand| (hand.valid == 0x03ff_ffff).then(Instant::now));
                    });
                    if let Some(worker) = &run.hands {
                        worker.submit(hands, tracking.pose, tracking.gaze);
                    }
                }
                if check.is_none_or(|when: Instant| when.elapsed() >= Duration::from_millis(100)) {
                    let event_active = ready && event_requested && run.host.frame_event_ready();
                    shared.update(|s| {
                        s.frame_event_active = event_active;
                    });
                    let encoder = run
                        .host
                        .encoder_status()
                        .map_err(|hr| run.video.encoder.failure(hr))?;
                    run.runtime.check()?;
                    // Reject other headsets while busy.
                    if let Ok((other, _)) = tcp.accept() {
                        drop(other);
                    }
                    check = Some(Instant::now());
                    if !ready
                        && let Some((owner, applied)) = run.host.applied_optics()
                        && let Some(pid) = run.runtime.server_pid()?
                    {
                        if owner != pid || applied != run.optics.0 {
                            return Err(io::Error::other(
                                "头显驱动的进程或双眼投影与本次会话不一致。",
                            ));
                        }
                        run.runtime.enable_views(&run.video)?;
                        run.runtime.sync_resolution(&run.video);
                        ready = true;
                        shared.update(|s| {
                            s.server_pid = Some(pid);
                            s.session_nonce = Some(run.runtime.session_nonce());
                        });
                    }
                    if ready {
                        let mode = run.host.projection_mode();
                        let scale = run.host.steamvr_scale();
                        shared.update(|s| {
                            s.observe_projection(mode);
                            s.steamvr_scale = scale;
                            s.encoder_active = match encoder {
                                1 => Some(settings::Encoder::Nvenc),
                                2 => Some(settings::Encoder::Amf),
                                _ => None,
                            };
                        });
                    }
                    if can_change {
                        run.request_change(shared, caps);
                    }
                }
                if run.poll_change(shared) {
                    switch = Some(LayoutSwitch::Queueing);
                    can_change = false;
                }
                if let Some(step) = &switch {
                    match step {
                        LayoutSwitch::Queueing => {
                            match session.change_layout(run.video.layout()?) {
                                Ok(true) => switch = Some(LayoutSwitch::Awaiting(Instant::now())),
                                Ok(false) => {}
                                Err(_) => break,
                            }
                        }
                        LayoutSwitch::Awaiting(start) if start.elapsed() > CHANGE_TIMEOUT => break,
                        LayoutSwitch::Awaiting(_) => {}
                    }
                    thread::sleep(Duration::from_millis(1));
                    continue;
                }
                if last_sample.elapsed() > Duration::from_secs(2) {
                    break;
                }
                // Keep the independent 2 s tracking watchdog above. Give a
                // live headset time to get through a scene or menu stall.
                let timeout = if first_frame || caps.face.is_some() {
                    STARTUP
                } else {
                    Duration::from_secs(10)
                };
                if last_picture.elapsed() > timeout {
                    if !ready {
                        return Err(io::Error::other(
                            "SteamVR 未激活 PSVRP 头显驱动，请检查本次会话日志。",
                        ));
                    }
                    // The compositor can pause before the headset closes
                    // its socket. Reconnect to the still-running driver.
                    shared.update(|s| s.error = Some(
                        "未收到可发送的画面，请重新连接头显或检查 SteamVR 合成器和硬件编码日志。".into(),
                    ));
                    break;
                }
                if ready && let Some(mut frame) = run.host.try_frame().map_err(io::Error::other)? {
                    if frame.focus_flags & 1 != 0 {
                        return Err(io::Error::other("驱动返回的注视点布局与本次会话不一致。"));
                    }
                    // A late frame from before reset can never match a fresh POS1.
                    frame.pose_id = frame.pose_id.saturating_sub(base);
                    let mut now = 0;
                    // SAFETY: a valid pointer to an i64 counter.
                    unsafe {
                        QueryPerformanceCounter(&mut now);
                    }
                    let pc_us = if frame.copy_qpc > 0 && frequency > 0 {
                        (now as u64)
                            .saturating_sub(frame.copy_qpc)
                            .saturating_mul(1_000_000)
                            .checked_div(frequency as u64)
                            .unwrap_or_default()
                            .min(i32::MAX as u64) as u32
                    } else {
                        frame.encode_us
                    };
                    let mode = match (run.video.quad_views, frame.quad_mode) {
                        (true, 1) => QuadMode::Fixed,
                        (true, 2) => QuadMode::Gaze,
                        _ => QuadMode::Stereo,
                    };
                    match session.submit(frame, pc_us) {
                        Ok(Outcome::Enqueued) => {
                            if mode != previous_mode {
                                shared.update(|s| s.quad_mode = mode);
                                previous_mode = mode;
                            }
                            last_picture = Instant::now();
                            first_frame = false;
                            can_change = true;
                        }
                        Ok(outcome) => {
                            if outcome != Outcome::WaitingForIdr {
                                run.host.request_idr();
                            }
                            shared.update(|s| s.dropped += 1)
                        }
                        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => break,
                        Err(e) => return Err(e),
                    }
                } else if ready && event_requested {
                    run.host.wait_frame_hint();
                } else {
                    thread::sleep(Duration::from_millis(1));
                }
            }
            Ok(())
        })();
        drop(session);
        if shared.stopped() {
            // Give the writer a brief chance to finish the current access
            // unit and send END1. A blocked peer cannot prevent shutdown.
            let until = Instant::now() + Duration::from_millis(180);
            while !tx.is_finished() && Instant::now() < until {
                thread::sleep(Duration::from_millis(1));
            }
        }
        let _ = stream.shutdown(Shutdown::Both);
        result
    })
}

#[cfg(test)]
mod resume_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn connection_changes_push_immediately_but_frames_wait_for_a_sample() {
        let dir = std::env::temp_dir().join(format!("psvrp-feed-{}", std::process::id()));
        let core = Controller::new(dir.join("video-v1.json"), false, Audio::default());
        let mut rx = core.subscribe().unwrap();
        assert_eq!(rx.borrow_and_update().phase, "idle");
        core.shared.listening(None);
        assert_eq!(rx.borrow_and_update().phase, "listening");
        core.publish_performance();
        assert!(!rx.has_changed().unwrap());
        core.shared.update(|s| {
            s.phase = "connected";
            s.peer = Some(Ipv4Addr::LOCALHOST.into());
        });
        assert_eq!(rx.borrow_and_update().phase, "connected");
        core.shared.update(|s| {
            s.server_pid = Some(42);
            s.session_nonce = Some(123);
        });
        assert!(rx.has_changed().unwrap());
        assert_eq!(rx.borrow_and_update().dashboard, Some((42, 123)));
        core.shared.update(|s| s.phase = "streaming");
        assert_eq!(rx.borrow_and_update().phase, "streaming");
        core.shared.update(|s| s.fps = 90.0);
        assert!(!rx.has_changed().unwrap());
        core.publish_performance();
        assert_eq!(rx.borrow_and_update().fps, 90.0);
        core.shared.reconnecting(Video::default());
        assert_eq!(rx.borrow_and_update().phase, "reconnecting");
        assert_eq!(rx.borrow().dashboard, Some((42, 123)));
        core.publish_performance();
        assert!(!rx.has_changed().unwrap());
    }

    #[test]
    fn input_feed_is_independent_and_clears_on_standby() {
        let dir = std::env::temp_dir().join(format!("psvrp-input-feed-{}", std::process::id()));
        let core = Controller::new(dir.join("video-v1.json"), false, Audio::default());
        let mut inputs = core.subscribe_inputs().unwrap();
        core.shared.update(|s| {
            s.phase = "streaming";
            s.peer = Some(Ipv4Addr::LOCALHOST.into());
            s.index_fusion = Some([FusionState::Matched, FusionState::Preset]);
            s.observe_fusion([1, 2]);
            s.controller_buttons = [None, Some(5)];
            s.passthrough_supported = true;
            s.passthrough_pct = 62;
        });
        let mut stream = core.subscribe().unwrap();
        assert_eq!(stream.borrow_and_update().phase, "streaming");
        core.publish_inputs();
        assert_eq!(
            inputs.borrow_and_update().fusion_sources,
            Some([Some(1), Some(2)])
        );
        assert_eq!(inputs.borrow().controller_buttons, [None, Some(5)]);
        assert_eq!(inputs.borrow().passthrough_pct, Some(62));
        core.publish_inputs();
        assert!(!inputs.has_changed().unwrap());
        core.shared
            .update(|s| s.controller_buttons = [None, Some(0)]);
        core.publish_inputs();
        assert!(inputs.has_changed().unwrap());
        assert_eq!(
            inputs.borrow_and_update().controller_buttons,
            [None, Some(0)]
        );
        assert!(!stream.has_changed().unwrap());
        core.shared.reconnecting(Video::default());
        core.publish_inputs();
        assert!(*inputs.borrow_and_update() == InputUpdate::default());
        drop(inputs);
        assert!(!core.watching_inputs());
    }

    #[test]
    fn video_stall_refreshes_only_negotiated_state_between_frames() -> io::Result<()> {
        let start = Instant::now();
        for state in [None, Some(false), Some(true)] {
            let mut heartbeat = VideoHeartbeat {
                sent: state,
                last_write: start,
            };
            let mut wire = Vec::new();
            let enabled = state.unwrap_or(false);
            for second in 1..=12 {
                heartbeat.refresh(&mut wire, enabled, start + Duration::from_secs(second))?;
                assert_eq!(
                    wire.len(),
                    if state.is_some() {
                        second as usize / 2 * 8
                    } else {
                        0
                    }
                );
            }
            if state.is_some() {
                assert_eq!(wire, face::request(enabled).repeat(6));
            }
            wire.clear();
            heartbeat.last_write = start + Duration::from_secs(13);
            heartbeat.refresh(&mut wire, enabled, start + Duration::from_secs(14))?;
            assert!(wire.is_empty());
            heartbeat.refresh(&mut wire, !enabled, start + Duration::from_secs(14))?;
            if state.is_some() {
                assert_eq!(wire, face::request(!enabled));
            } else {
                assert!(wire.is_empty());
            }
        }
        Ok(())
    }

    #[test]
    fn switching_alignment_does_not_restart_the_stream_or_change_its_profile() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("psvrp-live-switch-{}", std::process::id()));
        let settings = dir.join("settings-v1.json");
        let mut core = Controller::new(dir.join("video-v1.json"), false, Audio::default());
        let shared = core.shared.clone();
        // Simulate a running service without launching SteamVR or opening a LAN port.
        core.worker = Some(thread::spawn(move || {
            while !shared.stopped() {
                thread::sleep(Duration::from_millis(2));
            }
        }));
        core.shared.update(|s| {
            s.phase = "streaming";
            s.peer = Some(Ipv4Addr::LOCALHOST.into());
            s.private_steamvr = Some(false);
        });
        let c = core.shared.alignment.clone();
        let session = c.start(None, alignment::Policy::Live(false), false, false);
        core.save_private_steamvr(true).unwrap(); // For the next launch only.
        for enabled in [true, false, true] {
            core.save_alignment(enabled).unwrap();
            assert_eq!(Preferences::load(&settings).alignment, enabled);
            assert_eq!(c.take_request().unwrap()[7], u8::from(enabled));
            assert!(c.confirm_switch(enabled));
            let status = core.status();
            assert_eq!(status.phase, "streaming");
            assert_eq!(status.peer, Some(Ipv4Addr::LOCALHOST.into()));
            assert_eq!(status.private_steamvr, Some(false));
            assert!(core.running());
        }
        session.disconnect();
        core.shared.update(|s| s.phase = "reconnecting");
        core.save_alignment(false).unwrap();
        assert!(!Preferences::load(&settings).alignment);
        assert!(c.take_request().is_none());
        drop(session);
        core.shared.update(|s| s.private_steamvr = Some(true));
        assert!(core.save_alignment(true).is_err());
        assert!(!Preferences::load(&settings).alignment);
        drop(core);
        fs::remove_file(settings)?;
        fs::remove_dir(dir)
    }

    #[test]
    fn spatial_switch_reply_has_a_strict_size_and_value() {
        for value in [false, true] {
            let mut buf = b"XAT1\0\0\0\0RDY1\0\0\0\x03".to_owned();
            buf[7] = u8::from(value);
            let mut bytes = buf.as_slice();
            assert!(
                matches!(HeadsetPacket::read(&mut bytes), Ok(HeadsetPacket::SpatialAck(v)) if v == value)
            );
            assert!(matches!(
                HeadsetPacket::read(&mut bytes),
                Ok(HeadsetPacket::Ready(3))
            ));
        }
        assert!(HeadsetPacket::read(&mut b"XAT1\0\0\0\x02".as_slice()).is_err());
        assert!(HeadsetPacket::read(&mut b"XAT1\0".as_slice()).is_err());
    }

    #[test]
    fn listening_warning_tracks_live_processes_without_masking_other_errors() {
        let shared = Shared::default();
        let conflict = crate::steamvr::conflict(42, "vrserver.exe".to_owned());
        shared.listening(Some(&conflict));
        let mut status = shared.snapshot.lock().unwrap().clone();
        assert!(status.error.is_none());
        for active in [false, true, false] {
            status.refresh_steamvr(|| Ok(active));
            assert_eq!(
                serde_json::to_value(&status).unwrap()["steamvr_running"],
                active
            );
        }
        status.refresh_steamvr(|| Err(io::Error::other("cannot inspect processes")));
        assert_eq!(status.steamvr_running, None);
        for phase in [
            "idle",
            "connected",
            "streaming",
            "reconnecting",
            "stopping",
            "error",
        ] {
            status.phase = phase;
            status.refresh_steamvr(|| panic!("session must not probe its own SteamVR"));
            assert_eq!(status.steamvr_running, None);
        }
        shared.listening(Some(&io::Error::new(
            io::ErrorKind::AlreadyExists,
            "mapping busy",
        )));
        let mut status = shared.snapshot.lock().unwrap().clone();
        status.refresh_steamvr(|| Ok(false));
        assert_eq!(status.error.as_deref(), Some("mapping busy"));
    }

    #[test]
    fn fusion_selection_uses_discovered_families_and_preserves_saved_choices() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("psvrp-fusion-choice-{}", std::process::id()));
        let path = dir.join("settings-v1.json");
        let mut core = Controller::new(dir.join("video-v1.json"), false, Audio::default());
        core.fusion_presets = vec![FusionPreset {
            id: "fixture_pad".into(),
            name: "Test controller".into(),
        }];
        assert!(core.save_fusion_preset("fixture_pad".into()).is_ok());
        assert_eq!(core.fusion_preset(), "fixture_pad");
        assert!(core.index_fusion());
        assert_eq!(core.status().fusion_preset, None);
        let saved = fs::read(&path)?;
        core.fusion_presets.clear();
        for invalid in ["fixture_pad", "../unknown", "", "other"] {
            assert!(core.save_fusion_preset(invalid.into()).is_err());
            assert_eq!(fs::read(&path)?, saved);
            assert_eq!(core.fusion_preset(), "fixture_pad");
        }
        core.save_private_steamvr(true).unwrap();
        assert!(core.save_fusion_preset("auto".into()).is_err());
        assert_eq!(Preferences::load(&path).fusion_preset(), "fixture_pad");
        core.save_fusion_preset("off".into()).unwrap();
        assert!(!core.index_fusion());
        assert!(core.private_steamvr());
        fs::remove_file(path)?;
        fs::remove_dir(dir)
    }

    #[test]
    fn last_fov_survives_disconnect_and_restart_and_rejects_bad_values() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("psvrp-fov-{}", std::process::id()));
        fs::create_dir_all(&dir)?;
        let path = dir.join("last-hfov-v1.json");
        fs::write(&path, "180")?;
        let shared = Shared {
            last_fov: Arc::new(LastFov::load(path.clone())),
            ..Shared::default()
        };
        assert_eq!(*shared.last_fov.degrees.lock().unwrap(), None);
        for degrees in [99.75_f32, 95.23] {
            let t = (degrees.to_radians() / 2.).tan();
            shared.connected(
                Ipv4Addr::LOCALHOST.into(),
                None,
                Video::default(),
                Optics([-0.032, 0.032].map(|x| [-t, t, 1., -1., x, 0., 0., 0., 0., 0., 1.])),
                Capabilities::default(),
                None,
            );
            shared.listening(None);
            for bad in [0., -1., 180., f32::NAN, f32::INFINITY] {
                shared.last_fov.remember(bad);
            }
            let cached = shared.last_fov.degrees.lock().unwrap().unwrap();
            assert!((cached - degrees).abs() < 0.0001);
            assert_eq!(
                *LastFov::load(path.clone()).degrees.lock().unwrap(),
                Some(cached)
            );
        }
        fs::remove_file(path)?;
        fs::remove_dir(dir)
    }

    #[test]
    fn projection_mode_is_a_driver_receipt_for_the_current_connection() {
        let shared = Shared::default();
        let connect = |retained| {
            shared.connected(
                Ipv4Addr::LOCALHOST.into(),
                None,
                Video::default(),
                Optics([-0.032, 0.032].map(|x| [-1., 1., 1., -1., x, 0., 0., 0., 0., 0., 1.])),
                Capabilities::default(),
                retained,
            )
        };
        let mode = || shared.snapshot.lock().unwrap().projection_mode;
        shared.preferences().passthrough.projection_correction = true;
        let first = connect(None);
        assert!(!first.passthrough.enabled && first.passthrough.projection_correction);
        assert_eq!(mode(), None);
        for (reply, expected) in [
            (1, Some("native")),
            (3, Some("unavailable")),
            (0, None),
            (4, None),
            (2, Some("calibrated")),
        ] {
            shared.update(|s| s.observe_projection(reply));
            assert_eq!(mode(), expected);
        }
        shared.reconnecting(Video::default());
        assert_eq!(mode(), None);
        let resumed = connect(Some(first.private_steamvr));
        assert!(resumed.passthrough.projection_correction);
        assert_eq!(mode(), None);
        shared.update(|s| s.observe_projection(2));
        shared.listening(None);
        assert_eq!(mode(), None);
    }

    #[test]
    fn fusion_reports_only_matched_sides_in_the_current_stream() {
        use FusionState::*;
        let shared = Shared::default();
        shared.update(|s| {
            s.phase = "connected";
            s.index_fusion = Some([Matched, Ambiguous]);
            s.observe_fusion([1, 2]);
            assert_eq!(s.fusion_sources, None);
            s.phase = "streaming";
            s.observe_fusion([0, 2]);
            assert_eq!(s.fusion_sources, Some([Some(0), None]));
            s.index_fusion = Some([Missing, StockProfile]);
            s.observe_fusion([1, 5]);
            assert_eq!(s.fusion_sources, Some([None, Some(5)]));
            s.index_fusion = Some([Preset, Unavailable]);
            s.observe_fusion([2, 3]);
            assert_eq!(s.fusion_sources, Some([Some(2), None]));
            s.index_fusion = Some([Off; 2]);
            s.observe_fusion([1, 2]);
            assert_eq!(s.fusion_sources, None);
            s.index_fusion = Some([Matched; 2]);
            s.observe_fusion([1, 2]);
            assert_eq!(s.fusion_sources, Some([Some(1), Some(2)]));
            s.observe_fusion([4, 3]);
            assert_eq!(s.fusion_sources, Some([Some(4), Some(3)]));
        });
        shared.reconnecting(Video::default());
        shared.update(|s| {
            assert_eq!(s.index_fusion, Some([Matched; 2]));
            assert_eq!(s.fusion_sources, None);
            s.observe_fusion([2, 1]);
            assert_eq!(s.fusion_sources, None);
        });
    }

    #[test]
    fn steamvr_mode_and_index_fusion_change_only_on_a_new_runtime() {
        let shared = Shared::default();
        let video = Video::default();
        let connect = |retained| {
            shared.connected(
                Ipv4Addr::LOCALHOST.into(),
                None,
                video,
                Optics([-0.032, 0.032].map(|x| [-1., 1., 1., -1., x, 0., 0., 0., 0., 0., 1.])),
                Capabilities::default(),
                retained,
            )
        };
        let active = || shared.snapshot.lock().unwrap().private_steamvr;
        let fusion = || shared.snapshot.lock().unwrap().index_fusion;
        let preset = || shared.snapshot.lock().unwrap().fusion_preset.clone();
        shared.listening(None);
        for mode in [false, true] {
            assert_eq!(active(), None);
            assert_eq!(fusion(), None);
            assert_eq!(preset(), None);
            let launched = connect(None);
            assert_eq!(launched.private_steamvr, mode);
            assert_eq!(launched.index_fusion, mode);
            assert_eq!(
                launched.fusion_preset(),
                if mode { "fixture_pad" } else { "off" }
            );
            assert_eq!(active(), Some(mode));
            shared.preferences.lock().unwrap().private_steamvr = !mode;
            shared
                .preferences()
                .select_fusion(if mode { "off" } else { "fixture_pad" }.into());
            let states = [if mode {
                FusionState::Private
            } else {
                FusionState::Off
            }; 2];
            shared.update(|s| {
                s.phase = "streaming";
                s.index_fusion = Some(states);
            });
            assert_eq!(active(), Some(mode));
            shared.reconnecting(video);
            assert_eq!(active(), Some(mode));
            assert_eq!(fusion(), Some(states));
            assert_eq!(preset().as_deref(), Some(launched.fusion_preset()));
            let resumed = connect(Some(launched.private_steamvr));
            assert_eq!(resumed.private_steamvr, mode);
            assert_eq!(resumed.fusion_preset(), launched.fusion_preset());
            assert_eq!(preset().as_deref(), Some(launched.fusion_preset()));
            assert_eq!(active(), Some(mode));
            assert_eq!(fusion(), Some(states));
            shared.listening(None);
        }
        let next = connect(None);
        assert!(!next.private_steamvr);
        assert!(!next.index_fusion);
        shared.listening(Some(&io::Error::other("launch failed")));
        assert_eq!(active(), None);
        assert_eq!(preset(), None);
    }

    #[test]
    fn only_local_addresses_and_exact_discovery_datagrams() -> io::Result<()> {
        assert!(!lan("8.8.8.8".parse().unwrap()));
        let server = UdpSocket::bind("127.0.0.1:0")?;
        let client = UdpSocket::bind("127.0.0.1:0")?;
        client.set_read_timeout(Some(Duration::from_secs(1)))?;
        client.send_to(b"PSVRP_DISCOVER_1", server.local_addr()?)?;
        discovery(&server);
        let mut buf = [0; 32];
        let n = client.recv(&mut buf)?;
        assert_eq!(&buf[..n], b"PSVRP_HOST_1");
        Ok(())
    }
    #[test]
    fn quad_views_is_latched_to_vrserver_while_encoder_changes_are_live() {
        for quad_views in [true, false] {
            let active = Video {
                quad_views,
                ..Video::default()
            };
            let requested = Video {
                quad_views: !quad_views,
                encoder: settings::Encoder::Amf,
                render_size: 1920,
                outer: 60,
                mbps: 210,
                codec: Codec::Hevc,
                preset: 3,
                ..active
            };
            let dynamic = Capabilities {
                dynamic: true,
                hevc: true,
                ..Capabilities::default()
            };
            assert_eq!(dynamic.compatible_video(requested), requested);
            assert_eq!(
                dynamic.live_target(active, requested),
                Video {
                    quad_views,
                    encoder: active.encoder,
                    ..requested
                }
            );
            assert_eq!(
                Capabilities::default().live_target(active, requested),
                Video {
                    mbps: 210,
                    preset: 3,
                    ..active
                }
            );
        }
    }

    #[test]
    fn unsupported_codecs_do_not_block_preset_bitrate_or_supported_resizes() {
        let old = Video::default();
        let next = Video {
            render_size: 1920,
            outer: 60,
            mbps: 80,
            preset: 5,
            codec: Codec::Hevc,
            ..old
        };
        let mut caps = Capabilities::default();
        assert_eq!(
            caps.live_target(old, next),
            Video {
                mbps: 80,
                preset: 5,
                ..old
            }
        );
        caps.dynamic = true;
        assert_eq!(
            caps.live_target(old, next),
            Video {
                codec: Codec::Avc,
                ..next
            }
        );
        caps.hevc = true;
        assert_eq!(caps.live_target(old, next), next);
        let av1 = Video {
            codec: Codec::Av1,
            ..next
        };
        assert_eq!(caps.live_target(old, av1), next);
        caps.av1 = true;
        assert_eq!(caps.live_target(old, av1), av1);
        let amf = Video {
            encoder: settings::Encoder::Amf,
            ..av1
        };
        assert_eq!(caps.compatible_video(amf).codec, Codec::Hevc);
        for (codec, base) in [
            (Codec::Av1Ten, Codec::Av1),
            (Codec::Hevc10, Codec::Hevc),
            (Codec::Hevc444, Codec::Hevc),
        ] {
            let request = Video { codec, ..next };
            caps.ten_bit = false;
            assert_eq!(caps.live_target(old, request).codec, base);
            caps.ten_bit = true;
            assert_eq!(caps.live_target(old, request), request);
            assert_eq!(caps.live_target(amf, request).codec, Codec::Hevc);
        }
        for codec in [Codec::HevcPlanar8, Codec::Av1Planar8, Codec::Av1Planar10] {
            let request = Video { codec, ..next };
            caps.expanded_planar = false;
            assert_eq!(
                caps.live_target(old, request).codec,
                codec.without_packing()
            );
            caps.expanded_planar = true;
            assert_eq!(caps.live_target(old, request), request);
            assert_eq!(caps.live_target(amf, request).codec, Codec::Hevc);
        }
    }

    #[test]
    fn multi_anchor_capability_requires_an_explicit_new_handshake() -> io::Result<()> {
        for (prefix, hevc, multi) in [
            (b"PSPA", false, false),
            (b"PSPB", true, false),
            (b"PSPC", false, true),
            (b"PSPD", true, true),
            (b"PSPE", false, false),
            (b"PSPF", true, false),
            (b"PSPG", false, true),
            (b"PSPH", true, true),
            (b"PSPI", false, true),
            (b"PSPJ", true, true),
            (b"PSPK", false, true),
            (b"PSPL", true, true),
            (b"PSPM", false, true),
            (b"PSPN", true, true),
            (b"PSPO", false, true),
            (b"PSPP", true, true),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let mut client = TcpStream::connect(listener.local_addr()?)?;
            let (socket, addr) = listener.accept()?;
            let mut pending = Pending::new(socket, addr.ip())?;
            client.write_all(prefix)?;
            while matches!(pending.step, Step::Version) {
                pending.advance(
                    Video::default(),
                    None,
                    &audio_live::Control::default(),
                    Some(true),
                    false,
                )?;
                thread::yield_now();
            }
            let caps = pending.caps;
            assert!(caps.hands && caps.controls);
            assert_eq!(caps.anchors, !matches!(prefix, b"PSPE" | b"PSPF"));
            assert_eq!((caps.hevc, caps.multi), (hevc, multi));
            assert!(!caps.anchor_preview, "no NEW1 or RSM1");
            assert_eq!(
                caps.extended,
                matches!(prefix, b"PSPK" | b"PSPL" | b"PSPO" | b"PSPP")
            );
            assert_eq!(
                caps.dial,
                matches!(prefix, b"PSPI" | b"PSPJ") || caps.extended
            );
            assert_eq!(
                caps.spatial.available(),
                matches!(prefix, b"PSPG" | b"PSPH" | b"PSPM" | b"PSPN") || caps.dial
            );
            if matches!(prefix, b"PSPE" | b"PSPF") || caps.spatial.available() {
                let mut offer = [0; 88];
                client.read_exact(&mut offer)?;
                assert_eq!(&offer[80..87], b"XAS1\0\0\0");
                assert_eq!(offer[87], u8::from(caps.spatial.available()));
            }
        }
        Ok(())
    }

    #[test]
    fn direct_av1_offer_has_telemetry_without_launcher_features() -> io::Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let mut client = TcpStream::connect(listener.local_addr()?)?;
        let (socket, addr) = listener.accept()?;
        let mut pending = Pending::new(socket, addr.ip())?;
        client.write_all(b"PSQ9")?;
        let video = Video {
            codec: Codec::Av1,
            ..Video::default()
        };
        while matches!(pending.step, Step::Version) {
            pending.advance(
                video,
                None,
                &audio_live::Control::default(),
                Some(true),
                true,
            )?;
        }
        let mut offer = [0; 80];
        client.read_exact(&mut offer)?;
        assert_eq!(offer[39], 5);
        let caps = pending.caps;
        assert!(caps.av1 && caps.hevc && caps.telemetry && caps.controls && caps.hands);
        assert!(!caps.anchors && !caps.floor && !caps.dial && caps.face.is_none());
        Ok(())
    }

    #[test]
    fn disabling_alignment_skips_anchor_upload_but_keeps_video_and_controls() -> io::Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let mut client = TcpStream::connect(listener.local_addr()?)?;
        let (socket, addr) = listener.accept()?;
        let mut pending = Pending::new(socket, addr.ip())?;
        client.write_all(b"PSPH")?;
        while matches!(pending.step, Step::Version) {
            pending.advance(
                Video::default(),
                None,
                &audio_live::Control::default(),
                Some(false),
                false,
            )?;
        }
        let mut offer = [0; 88];
        client.read_exact(&mut offer)?;
        assert_eq!(&offer[80..], b"XAS1\0\0\0\0");
        let caps = pending.caps;
        assert!(caps.controls && caps.hevc && caps.hands);
        assert!(!caps.anchors && !caps.spatial.available() && !caps.multi);
        Ok(())
    }

    #[test]
    fn psp4_downgrades_a_saved_hevc_choice_before_sending_the_offer() -> io::Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let mut client = TcpStream::connect(listener.local_addr()?)?;
        client.set_read_timeout(Some(Duration::from_secs(2)))?;
        let (socket, addr) = listener.accept()?;
        let mut pending = Pending::new(socket, addr.ip())?;
        let video = Video {
            codec: Codec::Hevc,
            preset: 5,
            ..Video::default()
        };
        client.write_all(b"PSP4")?;
        while matches!(pending.step, Step::Version) {
            pending.advance(
                video,
                None,
                &audio_live::Control::default(),
                Some(false),
                false,
            )?;
            thread::yield_now();
        }
        let Step::Projection(chosen) = pending.step else {
            panic!("missing video offer")
        };
        assert_eq!(
            chosen,
            Video {
                codec: Codec::Avc,
                ..video
            }
        );
        assert_eq!(
            psvrp_protocol::VideoLayout::read(&mut client)?,
            chosen.layout()?
        );
        Ok(())
    }

    #[test]
    fn hands_require_the_preceding_pose_and_expire_across_duplicates() -> io::Result<()> {
        let tracking = Tracking {
            pose: Pose {
                id: 8,
                sample_ns: 500_000_000,
                values: [0., 1.6, 0., 0., 0., 0., 1., 0.064],
            },
            gaze: Gaze::MISSING,
        };
        let hands = Hands {
            pose_id: 8,
            sample_ns: 490_000_000,
            ..Hands::default()
        };
        let mut input = Vec::new();
        tracking.pose.write(&mut input)?;
        tracking.gaze.write(&mut input)?;
        hands.write(&mut input)?;
        input.extend_from_slice(b"RDY1");
        input.extend_from_slice(&1728_u32.to_be_bytes());
        let mut wire = input.as_slice();
        let HeadsetPacket::Sample(sample) = HeadsetPacket::read(&mut wire)? else {
            panic!()
        };
        let HeadsetPacket::Hands(packet) = HeadsetPacket::read(&mut wire)? else {
            panic!()
        };
        assert_eq!(*packet, hands);
        let mut last = Some(sample);
        assert_eq!(match_hands(&mut last, &packet), Some(tracking));
        assert!(match_hands(&mut last, &packet).is_none());
        assert!(
            match_hands(
                &mut Some(sample),
                &Hands {
                    pose_id: 7,
                    ..hands
                }
            )
            .is_none()
        );
        assert!(
            match_hands(
                &mut Some(sample),
                &Hands {
                    sample_ns: 1,
                    ..hands
                }
            )
            .is_none()
        );
        assert!(matches!(
            HeadsetPacket::read(&mut wire)?,
            HeadsetPacket::Ready(1728)
        ));
        assert!(wire.is_empty());
        Ok(())
    }

    #[test]
    fn direct_negotiation_and_tracking() -> io::Result<()> {
        for (i, render_size) in AadtProfile::SIZES.into_iter().enumerate() {
            let (valid_gaze, vrs_supported) = (i & 1 != 0, i & 2 != 0);
            let dynamic_supported = i & 4 != 0;
            let hevc_supported = i & 2 != 0;
            let hand_protocol = i & 1 != 0;
            let controls = hand_protocol && dynamic_supported;
            let hands_ready = hand_protocol && dynamic_supported;
            let video = Video {
                render_size,
                codec: if hevc_supported {
                    Codec::Hevc
                } else {
                    Codec::Avc
                },
                outer: if render_size < 3000 { 60 } else { 40 },
                ..Video::default()
            };
            let tcp = TcpListener::bind("127.0.0.1:0")?;
            let addr = tcp.local_addr()?;
            let optics = Optics([
                [-1., 1., 1., -1., -0.032, 0., 0., 0., 0., 0., 1.],
                [-1., 1., 1., -1., 0.032, 0., 0., 0., 0., 0., 1.],
            ]);
            let first = Pose {
                id: 1,
                sample_ns: 900,
                values: [0., 1.6, 0., 0., 0., 0., 1., 0.064],
            };

            let gaze = if valid_gaze {
                Gaze {
                    sample_ns: first.sample_ns,
                    ..Gaze::MISSING
                }
            } else {
                Gaze::MISSING
            };
            let expected_layout = video.layout()?;
            assert!(expected_layout.legend_plus);
            let client = thread::spawn(move || -> io::Result<()> {
                let mut s = TcpStream::connect(addr)?;
                s.set_read_timeout(Some(Duration::from_secs(3)))?;
                s.write_all(match (hand_protocol, hevc_supported) {
                    (false, false) => b"PSP4",
                    (false, true) => b"PSP5",
                    (true, false) if controls => b"PSP8",
                    (true, true) if controls => b"PSP9",
                    (true, false) => b"PSP6",
                    (true, true) => b"PSP7",
                })?;
                assert_eq!(
                    psvrp_protocol::VideoLayout::read_offer(&mut s)?,
                    (expected_layout, true)
                );
                let mut header = [0; 40];
                s.read_exact(&mut header)?;
                assert_eq!(&header[..6], b"AUD1\x01\x00");
                assert_ne!(&header[6..8], &[0, 0]);
                let mut request = Vec::new();
                optics.write(&mut request)?;
                request[..4].copy_from_slice(match (dynamic_supported, vrs_supported) {
                    (false, false) => b"XRF2",
                    (false, true) => b"XRV1",
                    (true, false) if hands_ready => b"XRH0",
                    (true, true) if hands_ready => b"XRH1",
                    (true, false) => b"XRD0",
                    (true, true) => b"XRD1",
                });
                s.write_all(&request)?;
                assert_eq!(Optics::read(&mut s)?, optics);
                first.write(&mut s)?;
                gaze.write(&mut s)?;
                if dynamic_supported {
                    let mut magic = [0; 4];
                    s.read_exact(&mut magic)?;
                    assert_eq!(&magic, b"CFG1");
                    let next = psvrp_protocol::VideoLayout::read(&mut s)?;
                    assert_eq!(
                        next,
                        AadtProfile::new(1728)?.layout(expected_layout.square_aadt)
                    );
                    s.write_all(b"RDY1")?;
                    s.write_all(&u32::from(next.render_width).to_be_bytes())?;
                    Pose { id: 2, ..first }.write(&mut s)?;
                    gaze.write(&mut s)?;
                }
                Ok(())
            });
            let (stream, src) = tcp.accept()?;
            let mut pending = Pending::new(stream, src.ip())?;
            loop {
                if let Some(Negotiated {
                    video: chosen,
                    optics: applied,
                    first: sample,
                    ..
                }) = pending.advance(
                    video,
                    valid_gaze.then_some((
                        Peer {
                            ip: src.ip(),
                            resume: None,
                        },
                        optics,
                    )),
                    &audio_live::Control::default(),
                    Some(false),
                    false,
                )? {
                    assert_eq!(chosen, video);
                    assert!(pending.audio.is_some());
                    assert_eq!(pending.caps.vrs, vrs_supported);
                    assert_eq!(pending.caps.dynamic, dynamic_supported);
                    assert_eq!(pending.caps.hevc, hevc_supported);
                    assert_eq!(pending.caps.hands, hands_ready);
                    assert_eq!(pending.caps.controls, controls);
                    assert_eq!(applied, optics);
                    assert_eq!(horizontal_fov(applied), 90.);
                    assert_eq!(sample, Tracking { pose: first, gaze });
                    if dynamic_supported {
                        AadtProfile::new(1728)?
                            .layout(expected_layout.square_aadt)
                            .write_change(&mut pending.socket)?;
                        assert!(matches!(
                            HeadsetPacket::read(&mut pending.socket)?,
                            HeadsetPacket::Ready(1728)
                        ));
                        assert!(
                            matches!(HeadsetPacket::read(&mut pending.socket)?, HeadsetPacket::Sample(s) if s.pose.id == 2 && s.gaze == gaze)
                        );
                    }
                    break;
                }
                thread::sleep(Duration::from_millis(1));
            }
            client.join().unwrap()?;
        }
        Ok(())
    }
    #[test]
    fn vid4_always_uses_negotiated_vrs_and_preserves_both_planes() -> io::Result<()> {
        let left = [0, 0, 1, 0x41, 1];
        let mut aux = [255, 0].repeat(psvrp_protocol::AUX_BYTES / 2);
        // Exercise non-opaque samples in both halves of the RG8 plane.
        aux[0] = 0;
        aux[psvrp_protocol::AUX_BYTES / 2] = 127;
        let frame = psvrp_protocol::Frame {
            id: 1,
            pose: Pose {
                id: 1,
                sample_ns: 900,
                values: [0., 1.6, 0., 0., 0., 0., 1., 0.064],
            },
            pc_us: 100,
            encode_us: 50,
            focus_ns: 0,
            focus: [[2602, 2602]; 2],
            opacity: 128,
            flags: 0,
            aux: aux.into(),
            hevc: [left.as_slice(), &left, &5u32.to_le_bytes()].concat(),
        };
        let mut wire = Vec::new();
        let profile = AadtProfile::LEGEND_PLUS;
        frame.write_aadt(&mut wire, profile, false)?;
        assert_eq!(wire[119], 8);
        let decoded = psvrp_protocol::Frame::read_legend(&mut wire.as_slice())?;
        assert_eq!(decoded.opacity, frame.opacity);
        assert_eq!(decoded.aux, frame.aux);
        assert_eq!(decoded.hevc, frame.hevc);
        for (tag, flags) in [(b"XRV1", 24), (b"XRD0", 8), (b"XRD1", 24), (b"XRF2", 8)] {
            let mut request = Vec::new();
            Optics([-0.032, 0.032].map(|x| [-1., 1., 1., -1., x, 0., 0., 0., 0., 0., 1.]))
                .write(&mut request)?;
            request[..4].copy_from_slice(tag);
            let (_, capable, _, _) = Optics::read_legend_request(&mut request.as_slice())?;
            let mut next = Vec::new();
            frame.write_aadt(&mut next, profile, capable)?;
            assert_eq!(next[119], flags);
            next[119] = 8;
            assert_eq!(next, wire);
        }
        wire[119] = 0;
        assert!(psvrp_protocol::Frame::read_legend(&mut wire.as_slice()).is_err());
        Ok(())
    }
    #[test]
    fn stop_during_xr_setup_cancels_all_pending_clients() -> io::Result<()> {
        let tcp = TcpListener::bind("127.0.0.1:0")?;
        tcp.set_nonblocking(true)?;
        let addr = tcp.local_addr()?;
        let shared = Arc::new(Shared::default());
        let server = shared.clone();
        let worker =
            thread::spawn(move || serve(&server, Path::new(""), network::Listeners::test(tcp)));
        let mut clients = Vec::new();
        let mut manual = TcpStream::connect(addr)?;
        manual.set_read_timeout(Some(Duration::from_secs(2)))?;
        manual.write_all(b"NEW1")?;
        let mut preface = [0; 20];
        manual.read_exact(&mut preface)?;
        assert_eq!(&preface[..4], b"RSM1");
        clients.push(manual);
        // A pending NEW1 has no Live yet. Its ID must not start SteamVR.
        let mut attempt = TcpStream::connect(addr)?;
        attempt.set_read_timeout(Some(Duration::from_secs(2)))?;
        attempt.write_all(&preface)?;
        let mut tag = [0; 4];
        attempt.read_exact(&mut tag)?;
        assert_eq!(&tag, b"END1");
        let mut fragment = TcpStream::connect(addr)?;
        fragment.set_read_timeout(Some(Duration::from_secs(2)))?;
        fragment.write_all(&preface[..8])?;
        clients.push(fragment);
        for _ in 0..2 {
            let mut s = TcpStream::connect(addr)?;
            s.set_read_timeout(Some(Duration::from_secs(2)))?;
            s.write_all(b"PSP4")?;
            let (_, tracking) = psvrp_protocol::VideoLayout::read_offer(&mut s)?;
            assert!(tracking);
            let mut audio = [0; 40];
            s.read_exact(&mut audio)?;
            assert_eq!(&audio[..4], b"AUD1");
            clients.push(s);
        }
        shared.stop.store(true, Relaxed);
        for mut client in clients {
            let mut data = [0; 4];
            client.read_exact(&mut data)?;
            assert_eq!(&data, b"END1");
        }
        worker.join().unwrap()
    }

    #[test]
    fn stale_gaze_is_discarded() -> io::Result<()> {
        let mut packet = Vec::new();
        Pose {
            id: 1,
            sample_ns: 500_000_000,
            values: [0., 1.6, 0., 0., 0., 0., 1., 0.064],
        }
        .write(&mut packet)?;
        Gaze {
            sample_ns: 1,
            ..Gaze::MISSING
        }
        .write(&mut packet)?;
        assert_eq!(Tracking::read(&mut &packet[..])?.gaze, Gaze::MISSING);
        Ok(())
    }
    #[test]
    fn vid4_rejects_legacy_and_unknown_handshakes() -> io::Result<()> {
        for version in [b"JUNK", b"PSP2", b"PSP3", b"PSP!"] {
            reject_version(version)?;
        }
        Ok(())
    }

    fn reject_version(version: &[u8; 4]) -> io::Result<()> {
        let tcp = TcpListener::bind("127.0.0.1:0")?;
        let mut client = TcpStream::connect(tcp.local_addr()?)?;
        client.write_all(version)?;
        let (stream, src) = tcp.accept()?;
        let mut p = Pending::new(stream, src.ip())?;
        let started = Instant::now();
        loop {
            assert!(
                started.elapsed() < Duration::from_secs(2),
                "unexpectedly accepted {version:?}"
            );
            match p.advance(
                Video::default(),
                None,
                &audio_live::Control::default(),
                Some(false),
                false,
            ) {
                Ok(None) => thread::sleep(Duration::from_millis(1)),
                Err(e) => {
                    assert_eq!(e.kind(), io::ErrorKind::InvalidData);
                    break;
                }
                Ok(Some(_)) => panic!("invalid handshake accepted"),
            }
        }
        Ok(())
    }
}
