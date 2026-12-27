//! A trusted-LAN listener owned by the desktop core. The panel can stop the
//! listener without exiting the application. Only validated tracking starts VR.
use crate::{
    audio::Audio,
    audio_live,
    session::{Outcome, Session},
    settings::{self, Preferences, Video},
    steamvr::Runtime,
};
use psvrp_channel::{Host, MAPPING_NAME, input::Writer as Inputs};
use psvrp_protocol::{Gaze, Optics, Pose};
use serde::Serialize;
use std::{
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, Shutdown, TcpListener, TcpStream, UdpSocket},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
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
    active_video: Option<Video>,
    hfov_deg: Option<f32>,
    gaze_active: bool,
    quad_mode: QuadMode,
    #[serde(skip)]
    gaze_at: Option<Instant>,
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    audio: Arc<audio_live::Control>,
    snapshot: Mutex<Status>,
    video: Mutex<Video>,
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
}

pub struct Controller {
    worker: Option<JoinHandle<()>>,
    shared: Arc<Shared>,
    preferences: Preferences,
    path: PathBuf,
}

impl Controller {
    pub fn new(path: PathBuf, managed: bool, audio: Audio) -> Self {
        let mut this = Self {
            worker: None,
            shared: Arc::new(Shared::default()),
            preferences: Preferences::load(&path.with_file_name("settings-v1.json")),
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
        self.preferences.share_inputs
    }
    fn running(&self) -> bool {
        !self.shared.stopped() && self.worker.as_ref().is_some_and(|w| !w.is_finished())
    }
    pub fn sharing_error(&self) -> Option<&'static str> {
        (self.share_inputs() && self.running() && self.shared.inputs().is_none())
            .then_some("无法创建共享内存，请检查是否有其他实例占用，再重新开启共享。")
    }
    pub fn save_sharing(&mut self, enabled: bool) -> Result<(), String> {
        let next = Preferences {
            share_inputs: enabled,
        };
        settings::persist(&next, &self.path.with_file_name("settings-v1.json"))
            .map_err(|_| "无法保存共享设置，请检查配置目录。".to_string())?;
        self.preferences = next;
        self.shared.set_sharing(enabled && self.running());
        Ok(())
    }

    pub fn save_video(&self, video: Video) -> Result<(), String> {
        video.layout().map_err(|e| e.to_string())?;
        settings::persist(&video, &self.path)
            .map_err(|_| "无法保存画面设置，请检查配置目录。".to_string())?;
        *self.shared.video.lock().unwrap_or_else(|e| e.into_inner()) = video;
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
            current.active_video = None;
            current.gaze_active = false;
            current.quad_mode = QuadMode::Stereo;
        } else if self.shared.stopped() {
            current.phase = "stopping";
            current.gaze_active = false;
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
            audio: Arc::clone(&self.shared.audio),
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

#[derive(Debug)]
enum Step {
    Version,
    Projection(Video),
    Tracking(Video, Optics),
}

/// A client may have to wait for the user to approve gaze tracking. Pending
/// sockets must not monopolize the listener, prevent discovery or delay stop.
struct Pending {
    socket: TcpStream,
    audio: Option<audio_live::Offer>,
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
                    if !matches!(input, b"PSP2" | b"PSP3") {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    video.layout()?.write_offer(&mut self.socket, true)?;
                    if input == b"PSP3" {
                        self.audio = Some(audio.offer(&mut self.socket)?);
                    }
                    self.step = Step::Projection(video);
                    self.deadline = Instant::now() + XR_READY;
                }
                Step::Projection(v) => {
                    let requested = Optics::read(&mut input)?;
                    let applied = previous.unwrap_or(requested);
                    applied.write(&mut self.socket)?;
                    self.step = Step::Tracking(v, applied);
                    self.deadline = Instant::now() + Duration::from_secs(5);
                }
                Step::Tracking(v, optics) => {
                    let sample = Tracking::read(&mut input)?;
                    self.socket.set_nonblocking(false)?;
                    self.socket.set_read_timeout(Some(Duration::from_secs(2)))?;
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
    host: Host,
    optics: Optics,
    video: Video,
    peer: IpAddr,
    pose_base: u64,
}

impl Live {
    fn launch(
        driver: &Path,
        optics: Optics,
        peer: IpAddr,
        first: Tracking,
        video: Video,
    ) -> io::Result<Self> {
        let mut host = Host::create(MAPPING_NAME, video.config()?)?;
        host.set_optics(optics.0).map_err(io::Error::other)?;
        first.publish(&mut host, first.pose.id)?;
        let runtime = Runtime::launch(driver, video.quad_views)?;
        Ok(Self {
            runtime,
            host,
            optics,
            video,
            peer,
            pose_base: 0,
        })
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
    while !shared.stopped() {
        if let Some(run) = &mut live {
            // Short reconnects reuse the exact original settings, never half
            // of a newly saved configuration. Expiry releases the VR job.
            if Instant::now() >= deadline || run.runtime.check().is_err() {
                live = None;
                pending.drain(..).for_each(Pending::cancel);
                shared.listening(None);
            } else {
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
        while i < pending.len() {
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
        shared.update(|s| {
            *s = Status {
                phase: "connected",
                address: s.address,
                peer: Some(client.ip),
                hfov_deg: Some(horizontal_fov(optics)),
                active_video: Some(video),
                ..Status::default()
            };
        });
        let run = match &mut live {
            Some(run) => {
                run.host.reset();
                run
            }
            None => match Live::launch(driver, optics, client.ip, first, video) {
                Ok(run) => live.insert(run),
                Err(e) => {
                    shared.listening(Some(e.to_string()));
                    continue;
                }
            },
        };
        let sound = shared.audio.start(client.audio, client.ip);
        let result = pump(shared, run, client.socket, first, &tcp);
        drop(sound);
        if let Some(writer) = shared.inputs().as_mut() {
            writer.clear();
        }
        shared.update(|s| s.gaze_at = None);
        if shared.stopped() {
            break;
        }
        if let Err(e) = result {
            live = None;
            shared.listening(Some(e.to_string()));
            continue;
        }
        run.host.reset();
        shared.update(|s| {
            s.phase = "reconnecting";
            s.quad_mode = QuadMode::Stereo;
            s.fps = 0.;
        });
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
) -> io::Result<()> {
    // SAFETY: process-local timing request for the PVR1 polling loop.
    let _resolution = Resolution(unsafe { timeBeginPeriod(1) } == 0);
    let mut frequency = 0;
    // SAFETY: a valid pointer to an i64 counter.
    unsafe {
        QueryPerformanceFrequency(&mut frequency);
    }
    let (mut session, frames) = Session::new();
    let last = Mutex::new(Some(first));
    let mut reader = stream.try_clone()?;
    let mut writer = stream.try_clone()?;
    let base = run.pose_base;
    let foveated = run.video.foveated;
    thread::scope(|scope| {
        let rx = scope.spawn(|| {
            let mut id = first.pose.id;
            while let Ok(sample) = Tracking::read(&mut reader) {
                let pose = sample.pose;
                if pose.id <= id || shared.stopped() {
                    break;
                }
                id = pose.id;
                *last.lock().unwrap() = Some(sample);
            }
        });
        let tx = scope.spawn(move || {
            let mut sampled = None;
            let mut last_id = 0;
            for frame in frames {
                if shared.stopped() {
                    break;
                }
                if frame.write(&mut writer).is_err() {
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
            let mut check = None;
            while !shared.stopped() && !rx.is_finished() && !tx.is_finished() {
                if let Some(sample) = last.lock().unwrap().take() {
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
                    if (frame.focus_flags & 1 == 0) != foveated {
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
    fn direct_negotiation_and_tracking() -> io::Result<()> {
        for (foveated, valid_gaze) in [(false, false), (false, true), (true, false), (true, true)] {
            let video = Video {
                foveated,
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
            let client = thread::spawn(move || -> io::Result<()> {
                let mut s = TcpStream::connect(addr)?;
                s.set_read_timeout(Some(Duration::from_secs(3)))?;
                s.write_all(if valid_gaze { b"PSP3" } else { b"PSP2" })?;
                assert_eq!(
                    psvrp_protocol::VideoLayout::read_offer(&mut s)?,
                    (expected_layout, true)
                );
                if valid_gaze {
                    let mut header = [0; 40];
                    s.read_exact(&mut header)?;
                    assert_eq!(&header[..6], b"AUD1\x01\x00");
                    assert_ne!(&header[6..8], &[0, 0]);
                }
                optics.write(&mut s)?;
                assert_eq!(Optics::read(&mut s)?, optics);
                first.write(&mut s)?;
                gaze.write(&mut s)?;
                Ok(())
            });
            let (stream, src) = tcp.accept()?;
            let mut pending = Pending::new(stream, src.ip())?;
            loop {
                if let Some((chosen, applied, sample)) =
                    pending.advance(video, None, &audio_live::Control::default())?
                {
                    assert_eq!(chosen, video);
                    assert_eq!(applied, optics);
                    assert_eq!(horizontal_fov(applied), 90.);
                    assert_eq!(sample, Tracking { pose: first, gaze });
                    break;
                }
                thread::sleep(Duration::from_millis(1));
            }
            client.join().unwrap()?;
        }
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
            s.write_all(b"PSP2")?;
            let (_, tracking) = psvrp_protocol::VideoLayout::read_offer(&mut s)?;
            assert!(tracking);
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
    fn unsupported_version_is_dropped() -> io::Result<()> {
        let tcp = TcpListener::bind("127.0.0.1:0")?;
        let mut client = TcpStream::connect(tcp.local_addr()?)?;
        client.write_all(b"JUNK")?;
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
