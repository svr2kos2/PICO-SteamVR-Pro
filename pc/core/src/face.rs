//! Private face uplink. Only the negotiated socket can submit samples.
//! The tracking reader never performs discovery, mapping, or UDP sends.
mod mapping;
mod osc;
mod output;
mod parameters;
mod query;
mod shapes;

use serde::{Deserialize, Serialize};
use std::{
    io::{self, Read},
    path::Path,
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_millis(250);
const UPPER: u32 = 1;
const LOWER: u32 = 2;
const GAZE: u32 = 4;
const CAPTURE: u32 = 8;
const PERMISSION: u32 = 16;
const UNSUPPORTED: u32 = 32;
const UNFOCUSED: u32 = 64;
const DATA: u32 = UPPER | LOWER | GAZE;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Output {
    #[default]
    Vrchat,
    External,
    Paused,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub enabled: bool,
    pub output: Output,
    pub direct_gaze: bool,
    // Gains in percent and offsets in tenths of a degree.
    pub gain_x: u16,
    pub gain_up: u16,
    pub gain_down: u16,
    pub yaw_offset: i16,
    pub pitch_offset: i16,
    pub jaw_gain: u16,
    pub smile_gain: u16,
    pub wink_latch: bool,
    pub smoothing_ms: u16,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            output: Output::Vrchat,
            direct_gaze: true,
            gain_x: 100,
            gain_up: 100,
            gain_down: 100,
            pitch_offset: 0,
            yaw_offset: 0,
            jaw_gain: 100,
            smile_gain: 100,
            wink_latch: true,
            smoothing_ms: 0,
        }
    }
}

impl Settings {
    fn valid(&self) -> bool {
        [
            self.gain_x,
            self.gain_up,
            self.gain_down,
            self.jaw_gain,
            self.smile_gain,
        ]
        .into_iter()
        .all(|v| v <= 300)
            && self.pitch_offset.unsigned_abs() <= 300
            && self.yaw_offset.unsigned_abs() <= 300
            && self.smoothing_ms <= 100
    }
}

#[derive(Clone, Copy)]
pub struct Frame {
    pub flags: u32,
    pub ns: u64,
    pub pitch: f32,
    pub yaw: f32,
    pub weights: [f32; 52],
}
impl Default for Frame {
    fn default() -> Self {
        Self {
            flags: 0,
            ns: 0,
            pitch: 0.,
            yaw: 0.,
            weights: [0.; 52],
        }
    }
}
impl Frame {
    // XFC2 marker already consumed. Preserve the fixed framing on a bad
    // sensor reading so the video session can continue.
    pub fn read(input: &mut impl Read) -> io::Result<Option<Self>> {
        let mut buf = [0; 228];
        input.read_exact(&mut buf)?;
        let flags = u32::from_be_bytes(buf[0..4].try_into().unwrap());
        let ns = u64::from_be_bytes(buf[4..12].try_into().unwrap());
        if ns == 0
            || flags & !127 != 0
            || (flags != 0 && flags & CAPTURE == 0)
            || (flags & (PERMISSION | UNSUPPORTED | UNFOCUSED) != 0 && flags & DATA != 0)
        {
            return Ok(None);
        }
        let mut sample = Self {
            flags,
            ns,
            ..Default::default()
        };
        let (words, _) = buf[12..].as_chunks::<4>();
        let mut values = words.iter().copied().map(f32::from_be_bytes);
        let pitch = values.next().unwrap();
        let yaw = values.next().unwrap();
        if flags & GAZE != 0 && pitch.abs() <= 90. && yaw.abs() <= 90. {
            sample.pitch = pitch;
            sample.yaw = yaw;
        } else {
            sample.flags &= !GAZE;
        }
        for (i, v) in values.enumerate() {
            let group = if i < 19 { UPPER } else { LOWER };
            if flags & group != 0 && (0.0..=1.0).contains(&v) {
                sample.weights[i] = v;
            }
        }
        Ok(Some(sample))
    }

    fn calibrated(mut self, settings: Settings) -> Self {
        if self.flags & GAZE != 0 {
            let apply = |angle: f32, gain: u16, bias: i16| {
                (angle * f32::from(gain) / 100. + f32::from(bias) / 10.).clamp(-89.9, 89.9)
            };
            self.pitch = apply(
                self.pitch,
                if self.pitch < 0. {
                    settings.gain_up
                } else {
                    settings.gain_down
                },
                settings.pitch_offset,
            );
            self.yaw = apply(self.yaw, settings.gain_x, settings.yaw_offset);
        }
        self
    }
}

pub fn request(enabled: bool) -> [u8; 8] {
    let mut bytes = *b"XFS1\0\0\0\0";
    bytes[7] = u8::from(enabled);
    bytes
}

#[derive(Clone, Copy, Default, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Route {
    #[default]
    None,
    Waiting,
    Native,
    Parameters,
    Eyes,
    External,
    Error,
}

#[derive(Clone, Copy, Serialize, PartialEq)]
pub struct Status {
    settings: Settings,
    state: &'static str,
    upper: bool,
    lower: bool,
    gaze: bool,
    route: Route,
    eye_active: Option<bool>,
    face_active: Option<bool>,
    parameter_count: Option<usize>,
}

#[derive(Default)]
struct State {
    settings: Settings,
    negotiated: Option<bool>,
    pending: Option<(Instant, Frame)>,
    last: Option<(Instant, u32)>,
    preview: Option<([u8; 102], f32, f32)>,
    route: Route,
    eye_active: Option<bool>,
    face_active: Option<bool>,
    parameter_count: Option<usize>,
    revision: u64,
}

impl State {
    fn clear(&mut self) {
        self.pending = None;
        self.last = None;
        self.clear_output();
        self.revision = self.revision.wrapping_add(1);
    }
    fn clear_output(&mut self) {
        self.preview = None;
        self.route = Route::None;
        self.eye_active = None;
        self.face_active = None;
        self.parameter_count = None;
    }
}

#[derive(Default)]
pub struct Control {
    state: Mutex<State>,
    wake: Condvar,
}

impl Control {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn load(path: &Path) -> Self {
        let control = Self::default();
        if let Ok(bytes) = std::fs::read(path)
            && let Ok(settings) = serde_json::from_slice::<Settings>(&bytes)
            && settings.valid()
        {
            control.lock().settings = settings;
        }
        control
    }

    pub fn save(&self, path: &Path, next: Settings) -> Result<(), String> {
        if !next.valid() {
            return Err("面部追踪设置超出范围。".into());
        }
        crate::settings::persist(&next, path).map_err(|_| "无法保存面部追踪设置。".to_owned())?;
        let mut s = self.lock();
        if s.settings.enabled != next.enabled || s.settings.output != next.output {
            s.clear();
            s.settings = next;
            self.wake.notify_one();
        } else {
            // Retain the OSCQuery session and wink history when tweaking
            // calibration. The sender releases only the channels that stop.
            s.settings = next;
        }
        Ok(())
    }

    pub fn enabled(&self) -> bool {
        self.lock().settings.enabled
    }

    pub fn status(&self) -> Status {
        let s = self.lock();
        let flags = s
            .last
            .filter(|(t, _)| t.elapsed() < TIMEOUT)
            .map_or(0, |(_, mask)| mask);
        let state = if !s.settings.enabled {
            "off"
        } else if s.negotiated.is_none() {
            "disconnected"
        } else if s.negotiated == Some(false) {
            "not_negotiated"
        } else if s.last.is_none() || s.last.is_some_and(|(_, mask)| mask == 0) {
            "waiting"
        } else if flags & PERMISSION != 0 {
            "permission"
        } else if flags & UNSUPPORTED != 0 {
            "unsupported"
        } else if flags & UNFOCUSED != 0 {
            "unfocused"
        } else if flags & DATA == 0 {
            "lost"
        } else {
            "tracking"
        };
        Status {
            settings: s.settings,
            state,
            upper: flags & UPPER != 0,
            lower: flags & LOWER != 0,
            gaze: flags & GAZE != 0,
            route: if state == "tracking" || matches!(s.route, Route::Error) {
                s.route
            } else {
                Route::None
            },
            eye_active: s.eye_active,
            face_active: s.face_active,
            parameter_count: if state == "tracking" && matches!(s.route, Route::Parameters) {
                s.parameter_count
            } else {
                None
            },
        }
    }

    pub fn preview(&self) -> serde_json::Value {
        let s = self.lock();
        if let Some((blob, pitch, yaw)) = &s.preview
            && s.last
                .is_some_and(|(t, mask)| t.elapsed() < TIMEOUT && mask & DATA != 0)
        {
            return serde_json::json!({"blob":blob.as_slice(),"pitch":pitch,"yaw":yaw});
        }
        serde_json::json!({"blob":[],"pitch":0,"yaw":0})
    }

    pub fn connect(self: &Arc<Self>, negotiated: bool) -> Session {
        {
            let mut s = self.lock();
            s.clear();
            s.negotiated = Some(negotiated);
        }
        let worker = if negotiated {
            let ctl = Arc::clone(self);
            match thread::Builder::new()
                .name("face-output".into())
                .spawn(move || ctl.run())
            {
                Ok(handle) => Some(handle),
                Err(_) => {
                    self.lock().route = Route::Error;
                    None
                }
            }
        } else {
            None
        };
        Session(Arc::clone(self), worker)
    }

    pub fn disconnect(&self) {
        let mut s = self.lock();
        s.negotiated = None;
        s.clear();
        self.wake.notify_one();
    }

    pub fn submit(&self, frame: Frame) {
        // Do not queue behind the first UDP bind or a simultaneous panel read.
        let Ok(mut s) = self.state.try_lock() else {
            return;
        };
        if s.negotiated == Some(true) && s.settings.enabled {
            s.pending = Some((Instant::now(), frame));
            self.wake.notify_one();
        }
    }

    fn run(&self) {
        let mut output = output::Sender::default();
        let mut mapper = mapping::Mapper::default();
        let mut previous = None;
        let mut revision = 0;
        let mut s = self.lock();
        while s.negotiated == Some(true) {
            let now = Instant::now();
            let expired = previous.is_some_and(|t| now.saturating_duration_since(t) >= TIMEOUT);
            if revision != s.revision || expired {
                revision = s.revision;
                output.stop();
                mapper = mapping::Mapper::default();
                previous = None;
                s.clear_output();
            }
            if let Some((received, frame)) = s.pending.take() {
                s.last = Some((received, frame.flags));
                if frame.flags & DATA == 0 || received.elapsed() >= TIMEOUT {
                    output.stop();
                    mapper = mapping::Mapper::default();
                    previous = None;
                    s.clear_output();
                } else {
                    let dt =
                        previous.map_or(Duration::ZERO, |t| received.saturating_duration_since(t));
                    previous = Some(received);
                    let frame = frame.calibrated(s.settings);
                    let blob = mapper.map(&frame, &s.settings, dt);
                    s.preview = Some((blob, frame.pitch, frame.yaw));
                    let (route, eye, face) = output.send(&frame, &blob, s.settings);
                    s.route = route;
                    s.eye_active = eye;
                    s.face_active = face;
                    s.parameter_count = output.parameter_count();
                }
            }
            s = if let Some(t) = previous {
                self.wake
                    .wait_timeout(s, TIMEOUT.saturating_sub(t.elapsed()))
                    .unwrap()
                    .0
            } else {
                self.wake.wait(s).unwrap()
            };
        }
    }
}

pub struct Session(Arc<Control>, Option<JoinHandle<()>>);
impl Drop for Session {
    fn drop(&mut self) {
        self.0.disconnect();
        if let Some(worker) = self.1.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests;
