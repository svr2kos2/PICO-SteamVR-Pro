//! A trusted-LAN listener owned by the desktop core. The panel can stop the
//! listener without exiting the application. Only validated tracking starts VR.
use crate::{
    audio::Audio,
    audio_live,
    gestures::{HandWorker, Library, Pipeline},
    session::{Outcome, Output, Session},
    settings::{self, Preferences, Video},
    steamvr::Runtime,
};
use psvrp_channel::{Host, MAPPING_NAME, input::Writer as Inputs};
use psvrp_protocol::{AadtProfile, Codec, Gaze, Hands, Optics, Pose};
use serde::Serialize;
use std::{
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, Shutdown, TcpListener, TcpStream, UdpSocket},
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
const RESUME_WAIT: Duration = Duration::from_secs(30);
const STARTUP: Duration = Duration::from_secs(60);
const XR_READY: Duration = Duration::from_secs(90);
const CHANGE_TIMEOUT: Duration = Duration::from_secs(8);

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
    error: Option<String>,
    frames: u64,
    dropped: u64,
    fps: f32,
    encode_us: u32,
    server_pid: Option<u32>,
    private_steamvr: Option<bool>,
    active_video: Option<Video>,
    dynamic_supported: bool,
    hevc_supported: bool,
    video_error: Option<String>,
    hfov_deg: Option<f32>,
    gaze_active: bool,
    hands_enabled: bool,
    hands_active: [bool; 2],
    #[serde(skip)]
    hand_at: [Option<Instant>; 2],
    rotation_supported: bool,
    vrs_supported: bool,
    quad_mode: QuadMode,
    #[serde(skip)]
    gaze_at: Option<Instant>,
}

#[derive(Default)]
struct Shared {
    pipeline: Arc<Mutex<Pipeline>>,
    stop: AtomicBool,
    audio: Arc<audio_live::Control>,
    snapshot: Mutex<Status>,
    preferences: Mutex<Preferences>,
    video: Mutex<Video>,
    video_changed: AtomicBool,
    inputs: Mutex<Option<Inputs>>,
}
impl Shared {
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
        f(&mut self.snapshot.lock().unwrap_or_else(|e| e.into_inner()))
    }
    fn stopped(&self) -> bool {
        self.stop.load(Relaxed)
    }
    fn preferences(&self) -> Preferences {
        *self.preferences.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn video(&self) -> Video {
        *self.video.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn listening(&self, error: Option<String>) {
        self.update(|s| {
            *s = Status {
                phase: "listening",
                address: s.address,
                error,
                ..Status::default()
            }
        });
    }

    fn connected(
        &self,
        peer: IpAddr,
        video: Video,
        optics: Optics,
        caps: Capabilities,
        retained_mode: Option<bool>,
    ) -> bool {
        // The launch decision is fixed before reporting "connected". A short
        // reconnect reuses that decision even if the preference has changed.
        let private_steamvr = retained_mode.unwrap_or_else(|| self.preferences().private_steamvr);
        self.update(|s| {
            *s = Status {
                phase: "connected",
                address: s.address,
                peer: Some(peer),
                rotation_supported: true,
                vrs_supported: caps.vrs,
                dynamic_supported: caps.dynamic,
                hevc_supported: caps.hevc,
                hfov_deg: Some(horizontal_fov(optics)),
                private_steamvr: Some(private_steamvr),
                active_video: Some(video),
                ..Status::default()
            };
        });
        private_steamvr
    }

    fn reconnecting(&self, video: Video) {
        self.update(|s| {
            s.phase = "reconnecting";
            s.active_video = Some(video);
            s.quad_mode = QuadMode::Stereo;
            s.fps = 0.;
        });
    }
}

pub struct Controller {
    pub gestures: Library,
    worker: Option<JoinHandle<()>>,
    shared: Arc<Shared>,
    path: PathBuf,
}

impl Controller {
    pub fn new(path: PathBuf, managed: bool, audio: Audio) -> Self {
        let mut this = Self {
            gestures: Library::load(path.with_file_name("gestures-v1.json")),
            worker: None,
            shared: Arc::new(Shared {
                preferences: Mutex::new(Preferences::load(
                    &path.with_file_name("settings-v1.json"),
                )),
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
    pub fn video(&self) -> Video {
        self.shared.video()
    }
    pub fn share_inputs(&self) -> bool {
        self.shared.preferences().share_inputs
    }
    pub fn private_steamvr(&self) -> bool {
        self.shared.preferences().private_steamvr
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
    fn save_preferences(&mut self, next: Preferences) -> Result<(), String> {
        settings::persist(&next, &self.path.with_file_name("settings-v1.json"))
            .map_err(|_| "无法保存设置，请检查配置目录。".to_string())?;
        *self
            .shared
            .preferences
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = next;
        Ok(())
    }
    pub fn save_private_steamvr(&mut self, enabled: bool) -> Result<(), String> {
        self.save_preferences(Preferences {
            private_steamvr: enabled,
            ..self.shared.preferences()
        })
    }
    pub fn save_sharing(&mut self, enabled: bool) -> Result<(), String> {
        self.save_preferences(Preferences {
            share_inputs: enabled,
            ..self.shared.preferences()
        })?;
        self.shared.set_sharing(enabled && self.running());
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

    pub fn status(&self) -> Status {
        let mut current = self
            .shared
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        current.gaze_active = current
            .gaze_at
            .is_some_and(|t| t.elapsed() <= Duration::from_millis(90));
        current.hands_active = current
            .hand_at
            .map(|at| at.is_some_and(|t| t.elapsed() <= Duration::from_millis(150)));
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
            current.private_steamvr = None;
            current.active_video = None;
            current.video_error = None;
            current.dynamic_supported = false;
            current.hevc_supported = false;
            current.gaze_active = false;
            current.rotation_supported = false;
            current.vrs_supported = false;
            current.quad_mode = QuadMode::Stereo;
        } else if self.shared.stopped() {
            current.phase = "stopping";
            current.dynamic_supported = false;
            current.hevc_supported = false;
            current.gaze_active = false;
            current.rotation_supported = false;
            current.vrs_supported = false;
        }
        if !matches!(current.phase, "connected" | "streaming") {
            current.hands_enabled = false;
            current.hands_active = [false; 2];
        }
        current
    }

    pub fn start(&mut self) -> io::Result<()> {
        if self.worker.as_ref().is_some_and(|w| !w.is_finished()) {
            return Err(io::Error::other("串流服务已启动或正在停止。"));
        }
        let driver = driver_dir()?;
        crate::steamvr::cleanup_layer(&driver);
        let tcp = TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT))
            .map_err(|e| io::Error::other(format!("无法监听 TCP {PORT}，请检查端口占用。{e}")))?;
        tcp.set_nonblocking(true)?;
        let udp = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, PORT))
            .ok()
            .filter(|s| s.set_nonblocking(true).is_ok());
        let shared = Arc::new(Shared {
            pipeline: Arc::clone(&self.gestures.pipeline),
            audio: Arc::clone(&self.shared.audio),
            preferences: Mutex::new(self.shared.preferences()),
            video: Mutex::new(self.video()),
            ..Default::default()
        });
        shared.update(|s| {
            s.phase = "listening";
            s.address = preferred_ip();
        });
        shared.set_sharing(self.share_inputs());
        let state = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name("steamvr-stream".into())
            .spawn(move || {
                let result = serve(&shared, &driver, tcp, udp);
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
        self.shared = state;
        self.worker = Some(worker);
        Ok(())
    }
    pub fn stop(&self) {
        self.shared.stop.store(true, Relaxed);
        self.shared.audio.cancel();
        self.shared.set_sharing(false);
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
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

fn preferred_ip() -> Option<IpAddr> {
    // UDP connect only asks Windows to resolve a route. No packet is sent.
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect("192.168.0.1:9").ok()?;
    Some(socket.local_addr().ok()?.ip()).filter(|ip| lan(*ip))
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
    Sample(Tracking),
    Hands(Box<Hands>),
    Ready(u32),
}

impl HeadsetPacket {
    fn read(input: &mut impl Read) -> io::Result<Self> {
        let mut packet = [0; 80];
        input.read_exact(&mut packet[..4])?;
        match &packet[..4] {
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
    Projection(Video),
    Tracking(Video, Optics),
}

#[derive(Clone, Copy, Default)]
struct Capabilities {
    hevc: bool,
    vrs: bool,
    dynamic: bool,
    hands: bool,
    controls: bool,
}

impl Capabilities {
    fn compatible_video(self, mut desired: Video) -> Video {
        if !self.hevc {
            desired.codec = Codec::Avc;
        }
        desired
    }

    fn live_target(self, active: Video, desired: Video) -> Video {
        if self.dynamic {
            self.compatible_video(desired)
        } else {
            // Changing the NVENC preset and bitrate never needs a new decoder.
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
    caps: Capabilities,
    ip: IpAddr,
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
            caps: Capabilities::default(),
            ip,
            step: Step::Version,
            deadline: Instant::now() + Duration::from_secs(3),
            data: [0; 92],
            used: 0,
        })
    }

    // A headset may still be waiting on eye permission or XR focus. A clean
    // cancellation is distinguishable from a socket lost during wake-up.
    fn cancel(mut self) {
        if !matches!(self.step, Step::Version) {
            let _ = self.socket.write_all(b"END1");
            let _ = self.socket.shutdown(Shutdown::Write);
        }
    }

    fn advance(
        &mut self,
        video: Video,
        previous: Option<Optics>,
        audio: &audio_live::Control,
    ) -> io::Result<Option<(Video, Optics, Tracking)>> {
        if Instant::now() >= self.deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        loop {
            let length = match self.step {
                Step::Version => 4,
                Step::Projection(_) => 92,
                Step::Tracking(_, _) => 80, // POS1 followed by EYE1, even when gaze is missing.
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
            let mut input = &self.data[..length];
            match self.step {
                Step::Version => {
                    if !matches!(
                        input,
                        b"PSP4" | b"PSP5" | b"PSP6" | b"PSP7" | b"PSP8" | b"PSP9"
                    ) {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "VID4 requires PSP4 through PSP9",
                        ));
                    }
                    self.caps.hevc = matches!(input, b"PSP5" | b"PSP7" | b"PSP9");
                    self.caps.controls = matches!(input, b"PSP8" | b"PSP9");
                    self.caps.hands = self.caps.controls || matches!(input, b"PSP6" | b"PSP7");
                    // A reconnect must match the encoder still running in the
                    // driver. Never label an active HEVC stream as AVC.
                    if previous.is_some() && video.codec == Codec::Hevc && !self.caps.hevc {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "HEVC requires PSP5, PSP7 or PSP9",
                        ));
                    }
                    let video = self.caps.compatible_video(video);
                    video.layout()?.write_offer(&mut self.socket, true)?;
                    self.audio = Some(audio.offer(&mut self.socket)?);
                    self.step = Step::Projection(video);
                    self.deadline = Instant::now() + XR_READY;
                }
                Step::Projection(v) => {
                    // Reuse the applied projection across short reconnects,
                    // but always negotiate VRS again for the new renderer.
                    let (requested, vrs_supported, dynamic, hands) =
                        Optics::read_legend_request(&mut input)?;
                    if hands && !self.caps.hands {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    self.caps.hands = hands;
                    self.caps.vrs = vrs_supported;
                    self.caps.dynamic = dynamic;
                    let applied = previous.unwrap_or(requested);
                    applied.write(&mut self.socket)?;
                    self.step = Step::Tracking(v, applied);
                    self.deadline = Instant::now() + Duration::from_secs(5);
                }
                Step::Tracking(v, optics) => {
                    let sample = Tracking::read(&mut input)?;
                    self.socket.set_nonblocking(false)?;
                    // A decoder/swapchain rebuild may briefly pause POS1.
                    self.socket.set_read_timeout(Some(if self.caps.dynamic {
                        CHANGE_TIMEOUT
                    } else {
                        Duration::from_secs(2)
                    }))?;
                    self.socket
                        .set_write_timeout(Some(Duration::from_secs(2)))?;
                    return Ok(Some((v, optics, sample)));
                }
            }
        }
    }
}

struct Live {
    runtime: Runtime,
    private_steamvr: bool,
    host: Host,
    optics: Optics,
    video: Video,
    changing: Option<Video>,
    peer: IpAddr,
    pose_base: u64,
    hands: Option<HandWorker>,
}

impl Drop for Live {
    fn drop(&mut self) {
        self.runtime.shutdown(&self.host);
    }
}

impl Live {
    fn launch(
        driver: &Path,
        optics: Optics,
        peer: IpAddr,
        first: Tracking,
        video: Video,
        pipeline: Option<Arc<Mutex<Pipeline>>>,
        private_steamvr: bool,
    ) -> io::Result<Self> {
        let mut host = Host::create(MAPPING_NAME, video.config()?)?;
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
            private_steamvr,
        )?;
        Ok(Self {
            runtime,
            private_steamvr,
            host,
            optics,
            video,
            changing: None,
            peer,
            pose_base: 0,
            hands,
        })
    }

    // A request belongs to the driver mapping. It can outlive the socket
    // that initiated it, in which case the next offer must use its result.
    fn poll_change(&mut self, shared: &Shared) -> bool {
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
        if !reset_decoders {
            shared.update(|s| s.active_video = Some(next));
        }
        reset_decoders
    }

    fn request_change(&mut self, shared: &Shared, caps: Capabilities) {
        if self.changing.is_some() || !shared.video_changed.swap(false, Acquire) {
            return;
        }
        let next = caps.live_target(self.video, shared.video());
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

fn serve(
    shared: &Shared,
    driver: &Path,
    tcp: TcpListener,
    udp: Option<UdpSocket>,
) -> io::Result<()> {
    let mut live: Option<Live> = None;
    let mut pending: Vec<Pending> = vec![];
    let mut deadline = Instant::now();
    let mut resume_caps = Capabilities::default();
    while !shared.stopped() {
        if let Some(run) = &mut live {
            // Short reconnects use the last confirmed driver profile.
            if Instant::now() >= deadline || run.runtime.check().is_err() {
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
        if let Some(socket) = &udp {
            discovery(socket);
        }
        match tcp.accept() {
            Ok((socket, addr)) => {
                if lan(addr.ip())
                    && live.as_ref().is_none_or(|l| l.peer == addr.ip())
                    && pending.len() < 8
                    && let Ok(p) = Pending::new(socket, addr.ip())
                {
                    pending.push(p);
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::ConnectionAborted
                ) => {}
            Err(e) => return Err(e),
        }
        let mut ready = None;
        let mut i = 0;
        while i < pending.len() && live.as_ref().is_none_or(|l| l.changing.is_none()) {
            let video = live.as_ref().map_or_else(|| shared.video(), |l| l.video);
            match pending[i].advance(video, live.as_ref().map(|l| l.optics), &shared.audio) {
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
        let Some((client, (video, optics, first))) = ready else {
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
        // The device list and dashboard policy are fixed when vrserver starts.
        // Re-negotiate them if hand permission changed during a short reconnect.
        if live
            .as_ref()
            .is_some_and(|run| run.hands.is_some() != client.caps.hands)
        {
            live = None;
        }
        let private_steamvr = shared.connected(
            client.ip,
            video,
            optics,
            client.caps,
            live.as_ref().map(|run| run.private_steamvr),
        );
        let run = match &mut live {
            Some(run) => {
                run.host.reset();
                run
            }
            None => {
                match Live::launch(
                    driver,
                    optics,
                    client.ip,
                    first,
                    video,
                    client.caps.hands.then(|| Arc::clone(&shared.pipeline)),
                    private_steamvr,
                ) {
                    Ok(run) => live.insert(run),
                    Err(e) => {
                        shared.listening(Some(e.to_string()));
                        continue;
                    }
                }
            }
        };
        shared.update(|s| s.hands_enabled = run.hands.is_some());
        let sound = shared.audio.start(client.audio, client.ip);
        // Include changes saved during negotiation or a previous legacy connection.
        shared.video_changed.store(true, Release);
        let result = pump(shared, run, client.socket, first, &tcp, client.caps);
        if let Some(worker) = &run.hands {
            worker.reset();
        }
        shared.update(|s| {
            s.gaze_at = None;
            s.hand_at = [None; 2];
            s.hands_enabled = false;
            s.rotation_supported = false;
            s.vrs_supported = false;
            s.dynamic_supported = false;
            s.hevc_supported = false;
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
            shared.listening(Some(e.to_string()));
            continue;
        }
        run.host.reset();
        resume_caps = client.caps;
        shared.reconnecting(run.video);
        deadline = Instant::now() + RESUME_WAIT;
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

fn pump(
    shared: &Shared,
    run: &mut Live,
    stream: TcpStream,
    first: Tracking,
    tcp: &TcpListener,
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
    let mut profile = AadtProfile::new(run.video.render_size)?.with_codec(run.video.codec);
    thread::scope(|scope| {
        let rx = scope.spawn(|| {
            let mut id = first.pose.id;
            let mut for_hands = None;
            while let Ok(packet) = HeadsetPacket::read(&mut reader) {
                let sample = match packet {
                    HeadsetPacket::Hands(hands) => {
                        if !caps.hands {
                            break;
                        }
                        if let Some(sample) = match_hands(&mut for_hands, &hands) {
                            last.lock().unwrap().hands = Some((sample, hands));
                        }
                        continue;
                    }
                    HeadsetPacket::Ready(render) => {
                        if !caps.dynamic || last.lock().unwrap().ready.replace(render).is_some() {
                            break;
                        }
                        continue;
                    }
                    HeadsetPacket::Sample(sample) => sample,
                };
                let pose = sample.pose;
                if pose.id <= id || shared.stopped() {
                    break;
                }
                id = pose.id;
                for_hands = Some(sample);
                let mut pending = last.lock().unwrap();
                // An early/late pair must survive a single pump iteration.
                // Keep this bounded even when the socket resumes after a stall.
                pending.samples[0] = pending.samples[1].take();
                pending.samples[1] = Some(sample);
            }
        });
        let controls = run
            .hands
            .as_ref()
            .filter(|_| caps.controls)
            .map(|h| h.controls.clone());
        let tx = scope.spawn(move || {
            let mut sampled = None;
            let mut last_id = 0;
            for packet in frames {
                if shared.stopped() {
                    break;
                }
                if let Some(change) = controls.as_ref().and_then(|c| c.lock().unwrap().take())
                    && let Err(e) = writer.write_all(&change)
                {
                    eprintln!("Headset control send failed: {e}");
                    return;
                }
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
                if let Err(e) = frame.write_aadt(&mut writer, profile, caps.vrs) {
                    eprintln!("Video send failed: {e}");
                    return;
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
                        ready = true;
                        shared.update(|s| s.server_pid = Some(pid));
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
                let timeout = if first_frame {
                    STARTUP
                } else {
                    Duration::from_secs(10)
                };
                if last_picture.elapsed() > timeout {
                    return Err(io::Error::other(if ready {
                        "未收到可发送的画面，请检查 SteamVR 合成器和 NVENC 日志。"
                    } else {
                        "SteamVR 未激活 PSVRP 头显驱动，请检查本次会话日志。"
                    }));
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
mod tests {
    use super::*;

    #[test]
    fn private_steamvr_changes_only_on_a_new_runtime() {
        let shared = Shared::default();
        let video = Video::default();
        let connect = |retained| {
            shared.connected(
                Ipv4Addr::LOCALHOST.into(),
                video,
                Optics([-0.032, 0.032].map(|x| [-1., 1., 1., -1., x, 0., 0., 0., 0., 0., 1.])),
                Capabilities::default(),
                retained,
            )
        };
        let active = || shared.snapshot.lock().unwrap().private_steamvr;
        shared.listening(None);
        for mode in [false, true] {
            assert_eq!(active(), None);
            let launched = connect(None);
            assert_eq!(launched, mode);
            assert_eq!(active(), Some(mode));
            shared.preferences.lock().unwrap().private_steamvr = !mode;
            shared.update(|s| s.phase = "streaming");
            assert_eq!(active(), Some(mode));
            shared.reconnecting(video);
            assert_eq!(active(), Some(mode));
            assert_eq!(connect(Some(launched)), mode);
            assert_eq!(active(), Some(mode));
            shared.listening(None);
        }
        assert!(!connect(None));
        shared.listening(Some("launch failed".into()));
        assert_eq!(active(), None);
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
            pending.advance(video, None, &audio_live::Control::default())?;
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
                if let Some((chosen, applied, sample)) = pending.advance(
                    video,
                    valid_gaze.then_some(optics),
                    &audio_live::Control::default(),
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
            aux,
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
        let worker = thread::spawn(move || serve(&server, Path::new(""), tcp, None));
        let mut clients = Vec::new();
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
    fn vid4_requires_psp4_or_psp5() -> io::Result<()> {
        for version in [b"JUNK", b"PSP2", b"PSP3", b"PSPX"] {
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
        loop {
            match p.advance(Video::default(), None, &audio_live::Control::default()) {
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
