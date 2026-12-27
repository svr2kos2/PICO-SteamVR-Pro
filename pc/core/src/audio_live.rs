//! Audio follows one accepted video connection. The LAN video handshake
//! transports the temporary PSA1 key, so this is NOT peer authentication.
use crate::{
    audio::Audio,
    endpoints::{Desktop, Microphone},
};
use psvrp_protocol::audio::{self, DOWN, STEREO, UP};
use ring::rand::{SecureRandom, SystemRandom};
use std::{
    io::{self, Write},
    net::{IpAddr, Shutdown, TcpListener, TcpStream},
    sync::{Arc, Mutex, MutexGuard, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const PERIOD: Duration = Duration::from_millis(10);
const UNAVAILABLE: &str = "音频连接不可用，请重新连接头显。";
const WAITING: &str = "未收到头显音频连接，请检查授权和局域网连接。";
const INPUT_PAUSED: &str = "音频输入已暂停，请确认头显串流应用在前台且已允许本次录音。";

impl Audio {
    fn mask(&self) -> u8 {
        (u8::from(self.downlink) * DOWN) | (u8::from(self.uplink) * UP)
    }
    fn restrict(&mut self, mask: u8) {
        self.downlink &= mask & DOWN != 0;
        self.uplink &= mask & UP != 0;
    }
}

#[derive(Clone, Default)]
pub struct Status {
    pub active_audio: Option<Audio>,
    pub downlink_active: bool,
    pub uplink_active: bool,
    pub audio_error: Option<&'static str>,
}

#[derive(Default)]
struct Inner {
    saved: Audio,
    status: Status,
    socket: Option<TcpStream>,
}
impl Inner {
    fn stop_link(&mut self) {
        if let Some(socket) = self.socket.take() {
            let _ = socket.shutdown(Shutdown::Both);
        }
        self.status.downlink_active = false;
        self.status.uplink_active = false;
    }
    fn mask(&self) -> u8 {
        self.status.active_audio.as_ref().map_or(0, Audio::mask)
    }
}

#[derive(Default)]
pub struct Control(Mutex<Inner>);

pub struct Offer {
    settings: Audio,
    channel: Option<Channel>,
}
struct Channel {
    listener: TcpListener,
    key: [u8; 32],
    port: u16,
}

impl Channel {
    fn create(ip: IpAddr) -> io::Result<Self> {
        let listener = TcpListener::bind((ip, 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let mut key = [0; 32];
        SystemRandom::new()
            .fill(&mut key)
            .map_err(|_| io::Error::other("audio session key"))?;
        Ok(Self {
            listener,
            key,
            port,
        })
    }
}

impl Control {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn status(&self) -> Status {
        self.lock().status.clone()
    }

    pub fn configure(&self, next: Audio) {
        let mut inner = self.lock();
        let before = inner.mask();
        if let Some(live) = &mut inner.status.active_audio {
            // Changes that could start capturing require a new video handshake.
            live.restrict(next.mask());
        }
        if before != inner.mask() {
            inner.stop_link();
            inner.status.audio_error = None;
        }
        inner.saved = next;
    }

    pub fn offer(&self, video: &mut TcpStream) -> io::Result<Offer> {
        let settings = self.lock().saved.clone();
        let mut header = [0; 40];
        header[..4].copy_from_slice(b"AUD1");
        header[5] = settings.mic_source as u8;
        let mut channel = None;
        if settings.mask() != 0 {
            match Channel::create(video.local_addr()?.ip()) {
                Ok(ch) => {
                    header[4] = settings.mask();
                    header[6..8].copy_from_slice(&ch.port.to_be_bytes());
                    header[8..].copy_from_slice(&ch.key);
                    channel = Some(ch);
                }
                Err(e) => eprintln!("audio listener unavailable: {e}"),
            }
        }
        video.write_all(&header)?;
        Ok(Offer { settings, channel })
    }

    pub fn start(self: &Arc<Self>, offer: Option<Offer>, peer: IpAddr) -> Running {
        let mut running = Running {
            control: self.clone(),
            worker: None,
        };
        let mut inner = self.lock();
        let Some(Offer {
            mut settings,
            channel,
        }) = offer
        else {
            if inner.saved.mask() != 0 {
                inner.status.audio_error = Some("此头显客户端未请求音频，请更新 APK。");
            }
            return running;
        };
        settings.restrict(inner.saved.mask());
        inner.status.active_audio = Some(settings.clone());
        if settings.mask() == 0 {
            return running;
        }
        let Some(channel) = channel else {
            inner.status.audio_error = Some(UNAVAILABLE);
            return running;
        };
        let control = self.clone();
        match thread::Builder::new()
            .name("psvrp-audio".into())
            .spawn(move || {
                channel.serve(&control, peer, &settings);
            }) {
            Ok(worker) => running.worker = Some(worker),
            Err(_) => inner.status.audio_error = Some(UNAVAILABLE),
        }
        running
    }

    pub fn cancel(&self) {
        let mut inner = self.lock();
        inner.stop_link();
        inner.status = Status::default();
    }
}

pub struct Running {
    control: Arc<Control>,
    worker: Option<JoinHandle<()>>,
}
impl Drop for Running {
    fn drop(&mut self) {
        self.control.cancel();
        if let Some(job) = self.worker.take() {
            let _ = job.join();
        }
    }
}

#[derive(Debug)]
enum Failure {
    Transport(io::Error),
    Device(u8, &'static str),
}
impl From<io::Error> for Failure {
    fn from(e: io::Error) -> Self {
        Self::Transport(e)
    }
}

impl Channel {
    fn serve(self, control: &Control, peer: IpAddr, settings: &Audio) {
        let mut available = settings.mask();
        let mut issue = None;
        let began = Instant::now();
        loop {
            let enabled = control.lock().mask();
            let offered = available & enabled;
            if enabled == offered {
                issue = None;
            }
            if offered == 0 {
                return;
            }
            let mut socket = match self.listener.accept() {
                Ok((s, src)) if src.ip() == peer => s,
                Ok(_) => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    if began.elapsed() > Duration::from_secs(12) {
                        let mut inner = control.lock();
                        if inner.mask() != 0 {
                            inner.status.audio_error.get_or_insert(WAITING);
                        }
                    }
                    thread::sleep(PERIOD);
                    continue;
                }
                Err(_) => {
                    let mut inner = control.lock();
                    if inner.mask() != 0 {
                        inner.status.audio_error = Some(UNAVAILABLE);
                    }
                    return;
                }
            };
            {
                let mut inner = control.lock();
                if enabled != inner.mask() {
                    continue;
                }
                let Ok(handle) = socket.try_clone() else {
                    continue;
                };
                inner.socket = Some(handle);
            }
            let result = self.connect(&mut socket, control, settings, offered, issue);
            let mut inner = control.lock();
            inner.stop_link();
            if enabled != inner.mask() {
                continue;
            }
            match result {
                Err(Failure::Device(mask, text)) => {
                    available &= !mask;
                    issue = Some(text);
                    inner.status.audio_error = issue;
                }
                Err(Failure::Transport(e)) => {
                    eprintln!("PSA1 disconnected: {e}");
                    inner.status.audio_error = issue.or(Some(if offered == UP {
                        INPUT_PAUSED
                    } else {
                        "音频连接已中断，等待头显重新连接。"
                    }));
                }
                Ok(()) => return,
            }
        }
    }

    fn connect(
        &self,
        socket: &mut TcpStream,
        control: &Control,
        settings: &Audio,
        offered: u8,
        issue: Option<&'static str>,
    ) -> Result<(), Failure> {
        socket.set_nonblocking(false)?;
        socket.set_nodelay(true)?;
        socket.set_read_timeout(Some(Duration::from_secs(2)))?;
        socket.set_write_timeout(Some(Duration::from_millis(500)))?;
        let session = audio::negotiate(socket, &self.key, offered)?;
        let mode = session.accepted;
        if control.lock().socket.is_none() {
            return Err(io::Error::from(io::ErrorKind::Interrupted).into());
        }
        let mut output = if mode & DOWN != 0 {
            Some(Desktop::open(settings.output_id.as_deref()).map_err(|e| {
                eprintln!("WASAPI loopback: {e}");
                Failure::Device(DOWN, "音频输出设备不可用，请检查播放设备后重新连接。")
            })?)
        } else {
            None
        };
        let mut input = if mode & UP != 0 {
            let id = settings
                .device_id
                .as_deref()
                .ok_or(Failure::Device(UP, "请选择虚拟麦克风。"))?;
            Some(Microphone::open(id).map_err(|e| {
                eprintln!("virtual microphone: {e}");
                Failure::Device(UP, "虚拟麦克风不可用，请检查设备是否被占用，然后重新连接。")
            })?)
        } else {
            None
        };
        if let (Some(source), Some(sink)) = (&output, &input)
            && source.conflicts(sink)
        {
            return Err(Failure::Device(
                UP,
                "音频输入和输出使用了同一虚拟线路，请更换设备。",
            ));
        }
        let error = issue.or(match offered & !mode {
            UP => Some(INPUT_PAUSED),
            DOWN => Some("头显未启用音频输出。"),
            _ => None,
        });
        pump(
            socket,
            session,
            control,
            error,
            |block| {
                if let Some(device) = &mut output {
                    device.read(block).map_err(|_| {
                        Failure::Device(DOWN, "音频输出设备已断开，请检查后重新连接。")
                    })?;
                }
                Ok(())
            },
            |block| {
                if let Some(device) = &mut input {
                    device.write(block).map_err(|_| {
                        Failure::Device(UP, "音频输入设备已断开，请检查后重新连接。")
                    })?;
                }
                Ok(())
            },
        )
    }
}

// One paced sender and one blocking reader. Device handles stay on the
// sender's COM thread. A bounded handoff prevents a stale microphone backlog.
fn pump(
    socket: &mut TcpStream,
    session: audio::Session,
    control: &Control,
    error: Option<&'static str>,
    mut capture: impl FnMut(&mut [u8; STEREO]) -> Result<(), Failure>,
    mut render: impl FnMut(&[u8]) -> Result<(), Failure>,
) -> Result<(), Failure> {
    let audio::Session {
        accepted,
        mut down,
        mut up,
    } = session;
    let mut reader = socket.try_clone()?;
    thread::scope(|scope| {
        let (tx, rx) = mpsc::sync_channel(5);
        let receive = scope.spawn(move || {
            while let Ok(block) = up.receive(&mut reader) {
                if let Err(mpsc::TrySendError::Disconnected(_)) = tx.try_send(block) {
                    break;
                }
            }
        });
        let mut stereo = [0u8; STEREO];
        let mut due = Instant::now();
        let mut confirmed = false;
        let result = (|| loop {
            if receive.is_finished() || control.lock().socket.is_none() {
                return Err(io::Error::from(io::ErrorKind::ConnectionAborted).into());
            }
            if Instant::now() >= due {
                let bytes = if accepted & DOWN != 0 {
                    capture(&mut stereo)?;
                    &stereo[..]
                } else {
                    &[]
                };
                down.send(socket, bytes)?;
                due += PERIOD;
                if due < Instant::now() {
                    due = Instant::now() + PERIOD;
                }
            }
            match rx.recv_timeout(due.saturating_duration_since(Instant::now())) {
                Ok(block) => {
                    if !block.is_empty() {
                        render(&block)?;
                    }
                    if !confirmed {
                        let mut inner = control.lock();
                        if inner.socket.is_some() {
                            inner.status.downlink_active = accepted & DOWN != 0;
                            inner.status.uplink_active = accepted & UP != 0;
                            inner.status.audio_error = error;
                            confirmed = true;
                        }
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => (),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
                }
            }
        })();
        let _ = socket.shutdown(Shutdown::Both);
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::MicSource;
    use std::io::Read;

    fn offer(c: &Control) -> io::Result<(Offer, [u8; 40])> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let mut hmd = TcpStream::connect(listener.local_addr()?)?;
        hmd.set_read_timeout(Some(Duration::from_secs(2)))?;
        let value = c.offer(&mut listener.accept()?.0)?;
        let mut bytes = [0; 40];
        hmd.read_exact(&mut bytes)?;
        Ok((value, bytes))
    }

    #[test]
    fn new_offers_are_per_connection_and_disabled_audio_has_no_port() -> io::Result<()> {
        let c = Control::default();
        let mut s = Audio {
            downlink: false,
            ..Audio::default()
        };
        c.configure(s.clone());
        let (disabled, h) = offer(&c)?;
        assert!(disabled.channel.is_none() && h[4..].iter().all(|v| *v == 0));
        s.uplink = true;
        for (index, mode) in [
            MicSource::Unprocessed,
            MicSource::VoiceCommunication,
            MicSource::VoiceRecognition,
            MicSource::Mic,
        ]
        .into_iter()
        .enumerate()
        {
            s.mic_source = mode;
            c.configure(s.clone());
            let (one, h) = offer(&c)?;
            let (_, other) = offer(&c)?;
            assert_eq!(h[4..6], [UP, index as u8]);
            assert_eq!(&h[6..8], &one.channel.unwrap().port.to_be_bytes());
            assert_ne!(&h[8..], &other[8..]);
        }
        Ok(())
    }

    #[test]
    fn permissions_only_shrink_during_setup_or_an_active_call() -> io::Result<()> {
        let c = Arc::new(Control::default());
        let both = Audio {
            uplink: true,
            device_id: Some("mic".into()),
            ..Audio::default()
        };
        c.configure(both.clone());
        let (pending, h) = offer(&c)?;
        c.configure(Audio::default());
        let live = c.start(Some(pending), "127.0.0.1".parse().unwrap());
        let mut peer = TcpStream::connect(("127.0.0.1", u16::from_be_bytes([h[6], h[7]])))?;
        peer.set_read_timeout(Some(Duration::from_secs(2)))?;
        let mut hello = [0; 21];
        peer.read_exact(&mut hello)?;
        assert_eq!(&hello[..4], b"PSA1");
        assert_eq!(hello[20], DOWN);
        assert!(!c.status().downlink_active);
        c.configure(both.clone());
        assert_eq!(c.lock().mask(), DOWN);
        c.configure(Audio {
            downlink: false,
            ..both
        });
        assert_eq!(c.lock().mask(), 0);
        match peer.read(&mut hello) {
            Ok(0) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted
                ) => {}
            result => panic!("expected audio socket shutdown, got {result:?}"),
        }
        drop(peer);
        drop(live);
        assert!(c.status().active_audio.is_none());
        Ok(())
    }
}
