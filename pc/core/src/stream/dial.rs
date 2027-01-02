//! One XHI2 subscription and one acknowledged XHC2 command per video socket.
//! Only the video writer applies fresh, coalesced deltas to the shared CTL1.
use super::setup::Target;
use crate::gestures::Environment;
use crate::settings::{Capture, Dial, Passthrough};
use serde::Serialize;
use std::{
    io::{self, Read},
    time::{Duration, Instant},
};

const ACTIVE: Duration = Duration::from_millis(250);
pub(super) const IDLE: Duration = Duration::from_millis(800);
const RETRY: Duration = Duration::from_millis(500);
const TIMEOUT: Duration = Duration::from_secs(3);
const PAUSE: u8 = 32;
const RESUME: u8 = 33;
const HOME_OFF: u8 = 34;
const HOME_ON: u8 = 35;
const ROTATION: u8 = 16;
const CROWN: u8 = 2;
const DISPLAY: u32 = 1 << 30;

#[derive(Clone, Copy, Serialize)]
struct Brightness {
    percent: u8,
    writable: bool,
    adb: bool,
    failed: bool,
}

#[derive(Clone, Copy, Default, Serialize)]
pub(super) struct Status {
    brightness: Option<Brightness>,
    allow_input: bool,
    accessibility: Option<bool>,
    service_bound: Option<bool>,
    power_allowlisted: Option<bool>,
    can_open_by_app: Option<bool>,
    mask_enabled: Option<bool>,
    passthrough: Option<bool>,
    arm_supported: bool,
    gaze_sampling: Option<bool>,
    xr_focused: Option<bool>,
    arm_active: bool,
    arm_unavailable: bool,
    home: bool,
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
}

/// Only the APK can report device state. A missing or unreadable setting is
/// distinct from a confirmed "no", including when the desired value is zero.
#[derive(Clone, Copy, Debug, Default)]
struct Extra {
    bits: u32,
    nonce: [u8; 16],
}

impl Extra {
    // The APK distinguishes a failed read (0) from a value it actually
    // read that was neither "0" nor "1" (3). Only the latter differs
    // from both binary targets, and neither is a confirmed "off".
    fn arm_differs(self, shift: u32, expected: bool) -> bool {
        let code = (self.bits >> shift) & 3;
        code != 0 && self.check(shift) != Some(expected)
    }

    fn check(self, shift: u32) -> Option<bool> {
        match (self.bits >> shift) & 3 {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        }
    }
    fn home(self) -> bool {
        self.bits & (1 << 11) != 0
    }
    fn arm_supported(self) -> bool {
        self.bits & (1 << 12) != 0
    }
    fn arm_unavailable(self) -> bool {
        self.bits & (1 << 14) != 0
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Sample {
    brightness: u8,
    flags: u32,
    seq: u32,
    epoch: u32,
    total: i64,
    events: u64,
    presses: [u32; 4],
    report: u32,
    extra: Extra,
}

impl Sample {
    pub(super) fn read(input: &mut impl Read) -> io::Result<Self> {
        let mut raw = [0; 48];
        input.read_exact(&mut raw)?;
        let word = |i: usize| u32::from_be_bytes(raw[i..i + 4].try_into().unwrap());
        let sample = Self {
            brightness: raw[0],
            flags: word(0) & 0x00ff_ffff,
            seq: word(4),
            epoch: word(8),
            total: i64::from_be_bytes(raw[12..20].try_into().unwrap()),
            events: u64::from_be_bytes(raw[20..28].try_into().unwrap()),
            presses: std::array::from_fn(|i| word(28 + i * 4)),
            report: word(44),
            extra: {
                let mut bits = [0; 4];
                let mut nonce = [0; 16];
                input.read_exact(&mut bits)?;
                input.read_exact(&mut nonce)?;
                Extra {
                    bits: u32::from_be_bytes(bits),
                    nonce,
                }
            },
        };
        let flags = sample.flags;
        if sample.seq == 0
            || sample.epoch == 0
            || sample.report & 0x80fc != 0x8000
            || sample.brightness > 200
            || sample.brightness != 0 && sample.extra.bits & DISPLAY == 0
            || flags & !0xff7 != 0
            || !matches!(flags & 7, 0 | 4..=7)
            || flags & 1 == 0 && sample.events != 0
            || sample.events == 0 && sample.total != 0
            || flags & 2 == 0 && flags & 0xff0 != 0
            || sample.held() & !sample.intercept() != 0
            || sample
                .presses
                .iter()
                .enumerate()
                .any(|(i, n)| *n != 0 && sample.intercept() & (1 << i) == 0)
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid XHI2"));
        }
        Ok(sample)
    }

    fn ack(self) -> u16 {
        (self.report >> 16) as u16
    }
    fn settings(self) -> u8 {
        (self.report >> 8) as u8 & 31
    }
    fn paused(self) -> bool {
        self.report & 0x2000 != 0
    }
    fn authorized(self) -> bool {
        self.report & 1 != 0 && self.extra.bits & 1 != 0
    }
    fn held(self) -> u8 {
        (self.flags >> 4) as u8 & 15
    }
    // XHI2 display-only bits. Never use these for SteamVR, CTL1 or capture.
    fn observation(self) -> Option<(u8, u8)> {
        let bits = self.extra.bits;
        if bits & (1 << 17) == 0
            || !self.authorized()
            || self.report & 2 == 0
            || self.flags & 4 == 0
            || self.paused()
        {
            return None;
        }
        Some(((bits >> 18) as u8 & 15, (bits >> 22) as u8 & 15))
    }
    fn intercept(self) -> u8 {
        (self.flags >> 8) as u8 & 15
    }
    fn active(self) -> u8 {
        if self.paused() || self.flags & 4 == 0 || self.report & 3 != 3 {
            return 0;
        }
        let rotation = if self.flags & 1 != 0 { ROTATION } else { 0 };
        self.settings() & (self.intercept() | rotation)
    }

    fn follows(self, prev: Self) -> bool {
        self.seq > prev.seq
            && self.extra.nonce == prev.extra.nonce
            && self.ack() >= prev.ack()
            && (self.epoch > prev.epoch
                || self.epoch == prev.epoch
                    && (prev.flags ^ self.flags) & !0xf0 == 0
                    && (self.events > prev.events
                        || self.events == prev.events && self.total == prev.total)
                    && self
                        .presses
                        .iter()
                        .zip(prev.presses)
                        .all(|(n, old)| *n >= old))
    }
}

struct Request {
    action: u8,
    started: Instant,
    sent: Option<Instant>,
}

type Adjustment = (Dial, i64, bool);

// XHI is cumulative: DOWN and UP can both fall between reports. Stretch
// a short tap across several SteamVR frames, never across a lost lease.
#[derive(Default)]
struct SteamInput {
    down: u8,
    pressed: [Option<Instant>; 4],
    turn: Option<(Instant, i8)>,
}

impl SteamInput {
    fn update(&mut self, prev: Sample, next: Sample, active: u8, now: Instant) {
        self.down &= next.held();
        for i in 0..4 {
            let bit = 1 << i;
            if active & bit != 0 && next.presses[i] > prev.presses[i] {
                self.pressed[i] = Some(now);
                self.down |= next.held() & bit;
            }
        }
        if active & ROTATION != 0 && next.total != prev.total {
            let delta = next.total.saturating_sub(prev.total).clamp(-127, 127);
            self.turn = Some((now, delta as i8));
        }
    }

    fn read(&self, now: Instant) -> (u8, i8) {
        let mut held = self.down;
        for (i, at) in self.pressed.iter().enumerate() {
            if at.is_some_and(|at| now.duration_since(at) < Duration::from_millis(40)) {
                held |= 1 << i;
            }
        }
        let turn = self
            .turn
            .filter(|(at, _)| now.duration_since(*at) < Duration::from_millis(60));
        (held, turn.map_or(0, |(_, delta)| delta))
    }
}

fn command(serial: u16, action: u8) -> [u8; 8] {
    let mut bytes = *b"XHC2\0\0\0\0";
    bytes[4..].copy_from_slice(&((u32::from(serial) << 6) | u32::from(action)).to_be_bytes());
    bytes
}

// The APK normally controls the setting itself. Some B3110 builds reject
// screen_brightness even with WRITE_SETTINGS granted. Only retry a local
// adjustment, never a level supplied unsolicited by the network peer.
#[derive(Default)]
struct Backlight {
    position: Option<(Instant, f32)>,
    pending: Option<(Instant, u8)>,
    worker: Option<std::thread::JoinHandle<bool>>,
    failed: bool,
}

impl Backlight {
    fn adjust(&mut self, now: Instant, current: u8, absolute: Option<u8>, delta: f32) {
        let start = self
            .position
            .filter(|(at, _)| now.duration_since(*at) < Duration::from_secs(2))
            .map_or(f32::from(current), |(_, p)| p);
        let next = absolute
            .map_or(start + delta * 100., f32::from)
            .clamp(4., 100.);
        self.position = Some((now, next));
        self.pending = Some((now, next.round() as u8));
    }

    fn take(&mut self, now: Instant, sample: Sample) -> Option<u8> {
        let (at, target) = self.pending?;
        if now.duration_since(at) > Duration::from_secs(2)
            || !(1..=100).contains(&sample.brightness)
        {
            self.pending = None;
            return None;
        }
        if sample.extra.bits & (1 << 31) == 0 || self.worker.is_some() {
            return None;
        }
        self.pending = None;
        (target != sample.brightness).then_some(target)
    }

    fn pump(&mut self, now: Instant, sample: Sample) {
        if self.worker.as_ref().is_some_and(|w| w.is_finished()) {
            self.failed = !self.worker.take().unwrap().join().unwrap_or(false);
        }
        if let Some(level) = self.take(now, sample) {
            let nonce = sample.extra.nonce;
            self.worker = std::thread::Builder::new()
                .name("display-brightness".into())
                .spawn(move || crate::adb::set_brightness(nonce, level).is_ok())
                .ok();
            self.failed = self.worker.is_none();
        }
    }
}

#[derive(Default)]
pub(super) struct Link {
    backlight: Backlight,
    display_subscribed: bool,
    display_pending: Option<u8>,
    mapping: Dial,
    desired: Option<Capture>,
    last: Option<(Instant, Sample)>,
    serial: u16,
    request: Option<Request>,
    failure: Option<u8>,
    armed: bool,
    motion: Option<(Instant, i64, bool)>,
    steam: SteamInput,
    observed_at: [Option<Instant>; 4],
}

impl Link {
    pub(super) fn configure(&mut self, capture: Option<Capture>) {
        if self.desired != capture {
            self.release();
        }
        self.desired = capture;
        self.failure = None;
    }

    pub(super) fn remap(&mut self, mapping: Dial) {
        if self.mapping != mapping {
            self.mapping = mapping;
            self.release();
        }
    }

    fn release(&mut self) {
        self.steam = SteamInput::default();
        self.armed = false;
        self.motion = None;
    }

    pub(super) fn steam_input(&self, now: Instant) -> (u8, i8) {
        if self.live(now).is_none() {
            return (0, 0);
        }
        self.steam.read(now)
    }

    // Keep the direction visible across panel ticks without extending the
    // SteamVR pulse or taking the adjustment queued for the video writer.
    pub(super) fn turn_direction(&self, now: Instant) -> Option<i8> {
        let sample = self.live(now)?;
        if !sample.authorized() || sample.active() & ROTATION == 0 {
            return None;
        }
        Some(
            self.steam
                .turn
                .filter(|(at, _)| now.duration_since(*at) < Duration::from_millis(150))
                .map_or(0, |(_, delta)| delta.signum()),
        )
    }

    pub(super) fn button_state(&self, now: Instant) -> Option<u8> {
        let sample = self.live(now)?;
        if let Some((mut held, _)) = sample.observation() {
            // Give a short tap at least one tick of the 50 ms panel feed.
            for (i, at) in self.observed_at.iter().enumerate() {
                if at.is_some_and(|t| now.duration_since(t) < Duration::from_millis(80)) {
                    held |= 1 << i;
                }
            }
            return Some(held);
        }
        let mask = sample.active() & 15;
        (mask != 0).then_some(sample.held() & mask)
    }

    fn live(&self, now: Instant) -> Option<Sample> {
        let (when, s) = self.last?;
        let age = if s.flags & 3 != 0 || s.report & 0x4000 != 0 || s.observation().is_some() {
            ACTIVE
        } else {
            IDLE
        };
        (now.duration_since(when) < age).then_some(s)
    }

    pub(super) fn xr_focused(&self, now: Instant) -> Option<bool> {
        self.live(now)?.extra.check(28)
    }

    pub(super) fn update_overview(&self, now: Instant, next: &mut super::InputUpdate) {
        if let Some(x) = self.live(now).map(|s| s.extra) {
            next.gaze_sampling = x.check(26);
            next.xr_focused = x.check(28);
            next.arm_active = Some(x.bits & (1 << 13) != 0);
            next.arm_unavailable = Some(x.arm_unavailable());
            next.passthrough_shown = x.check(9);
        }
    }

    pub(super) fn environment(&self, pass: Passthrough, now: Instant) -> Environment {
        // CTL1 extension support belongs to this connection. Only the mask
        // flags expire with the heartbeat. Bit 14 reports an APK layer fault,
        // which the APK handles without changing the room's opacity.
        let extended = self
            .last
            .map(|(_, s)| s.extra)
            .is_some_and(Extra::arm_supported);
        let mask_ready = self
            .live(now)
            .map(|s| s.extra)
            .is_some_and(|x| x.check(5) == Some(true) && x.check(7) == Some(true));
        Environment::new(pass, extended, mask_ready)
    }

    pub(super) fn target(&self, arms: Option<bool>, now: Instant) -> Option<Target> {
        use crate::adb::{ACCESSIBILITY, CAN_OPEN, MASK_OFF, MASK_ON};
        let sample = self.live(now)?;
        let x = sample.extra;
        if x.nonce == [0; 16] {
            return None;
        }
        let arms = arms.filter(|_| x.arm_supported());
        let can_open_by_app = x.check(5).map(|zero| !zero);
        let mask_enabled = x.check(7);
        let mut missing = if x.check(1) == Some(true) {
            0
        } else {
            ACCESSIBILITY
        };
        if let Some(enabled) = arms {
            if (enabled || mask_enabled == Some(true)) && x.arm_differs(5, true) {
                missing |= CAN_OPEN;
            }
            if x.arm_differs(7, enabled) {
                missing |= if enabled { MASK_ON } else { MASK_OFF };
            }
        }
        Some(Target {
            nonce: x.nonce,
            missing,
            // Rebinding requires explicit authorization and matching reports.
            service_bound: x.check(3).filter(|&bound| {
                sample.authorized() && x.check(1) == Some(true) && bound == (sample.report & 2 != 0)
            }),
            power_allowlisted: x.check(15),
            arms,
            can_open_by_app,
            mask_enabled,
        })
    }

    pub(super) fn receive(&mut self, next: Sample, now: Instant) -> io::Result<()> {
        if next.ack() > self.serial || self.last.is_some_and(|(_, prev)| !next.follows(prev)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid XHI2 sequence",
            ));
        }
        if let Some(request) = &self.request
            && next.ack() == self.serial
        {
            let failed = match request.action {
                PAUSE => !next.paused(),
                RESUME => next.paused(),
                HOME_OFF | HOME_ON => next.extra.home() != (request.action == HOME_ON),
                mask => next.settings() != mask,
            };
            self.failure = failed.then_some(request.action);
            self.request = None;
        }
        let previous = self.live(now);
        // Even if the outbox coalesces DOWN and UP, the parity bit changes.
        // A reconnect or lease change supplies a baseline, never a press.
        let last = previous
            .filter(|p| p.epoch == next.epoch)
            .and_then(Sample::observation);
        if let (Some((_, before)), Some((_, after))) = (last, next.observation()) {
            for (i, at) in self.observed_at.iter_mut().enumerate() {
                if (before ^ after) & (1 << i) != 0 {
                    *at = Some(now);
                }
            }
        } else {
            self.observed_at = [None; 4];
        }
        self.last = Some((now, next));
        if !next.authorized() && !self.request.as_ref().is_some_and(|r| r.action == PAUSE) {
            // Reconcile with a new serial when authorization returns.
            self.request = None;
            self.failure = None;
        }
        let mask = self.desired.map_or(31, |c| c.settings);
        let active = next.active() & mask;
        let Some(prev) = previous.filter(|p| {
            active != 0
                && active == p.active() & mask
                && p.epoch == next.epoch
                && !self.request.as_ref().is_some_and(|r| r.action == PAUSE)
        }) else {
            // First packet, new subscription, lost focus or expired heartbeat.
            // Baseline only, even when the first sample already has a held key.
            self.release();
            return Ok(());
        };
        if next.authorized() && prev.authorized() {
            self.steam.update(prev, next, active, now);
        } else {
            self.steam = SteamInput::default();
        }
        let turns = if active & ROTATION != 0 {
            next.total.saturating_sub(prev.total)
        } else {
            0
        };
        let mut toggle = false;
        if active & CROWN != 0 {
            // A complete tap can fit between heartbeats. Wait for UP, so the
            // three-second emergency pause cancels the press before it fires.
            let starts = u64::from(next.presses[1] - prev.presses[1]) + u64::from(self.armed);
            self.armed = starts > 0 && next.held() & CROWN != 0;
            toggle = (starts - u64::from(self.armed)) % 2 != 0;
        }
        if turns != 0 || toggle {
            let (_, old, press) = self
                .motion
                .take()
                .filter(|(at, ..)| now.duration_since(*at) < ACTIVE)
                .unwrap_or((now, 0, false));
            self.motion = Some((now, old.saturating_add(turns), press ^ toggle));
        }
        Ok(())
    }

    fn expire(&mut self, now: Instant) {
        if self.live(now).is_none() {
            self.release();
        }
        if self
            .request
            .as_ref()
            .is_some_and(|r| now.duration_since(r.started) >= TIMEOUT)
        {
            self.failure = self.request.take().map(|r| r.action);
        }
    }

    pub(super) fn status(&mut self, now: Instant) -> Status {
        self.expire(now);
        let current = self.live(now);
        let s = current.unwrap_or_default();
        let x = s.extra;
        Status {
            brightness: (s.brightness != 0).then(|| Brightness {
                percent: (s.brightness - 1) % 100 + 1,
                writable: s.brightness <= 100,
                adb: x.bits & (1 << 31) != 0,
                failed: self.backlight.failed,
            }),
            allow_input: x.bits & 1 != 0,
            accessibility: x.check(1),
            service_bound: x.check(3),
            power_allowlisted: x.check(15),
            can_open_by_app: x.check(5).map(|zero| !zero),
            mask_enabled: x.check(7),
            passthrough: x.check(9),
            gaze_sampling: x.check(26),
            xr_focused: x.check(28),
            arm_supported: x.arm_supported(),
            arm_active: x.bits & (1 << 13) != 0,
            arm_unavailable: x.arm_unavailable(),
            home: x.home(),
            live: current.is_some(),
            settings: s.settings(),
            paused: s.paused(),
            pending: self.request.is_some(),
            failed: self.failure.is_some(),
            focused: s.flags & 4 != 0,
            authorized: s.report & 1 != 0,
            bound: s.report & 2 != 0,
            navigation: s.report & 0x4000 != 0,
            rotating: s.active() & ROTATION != 0,
            intercept: s.active() & 15,
            held: s.held() & s.active(),
            events: s.events,
            presses: s.presses[1],
        }
    }

    pub(super) fn request(&mut self, action: u8, now: Instant) -> Result<(), String> {
        if action > RESUME {
            return Err("无法识别头显输入命令。".into());
        }
        self.queue(action, now)
    }

    fn sync_capture(&mut self, now: Instant) {
        // Never synthesize PAUSE/RESUME. The APK's escape latch is independent
        // of its saved key mask and remains set while we reconcile both fields.
        let (Some(desired), Some(s)) = (self.desired, self.live(now)) else {
            return;
        };
        if self.request.is_some() || !s.authorized() {
            return;
        }
        let action = if desired.settings != s.settings() {
            desired.settings
        } else if s.extra.home() != desired.home {
            if desired.home { HOME_ON } else { HOME_OFF }
        } else {
            if !matches!(self.failure, Some(PAUSE | RESUME)) {
                self.failure = None;
            }
            return;
        };
        // One bounded retry window per edit. A new preference supersedes a
        // failed older one, and a user can explicitly reapply the same value.
        if self.failure != Some(action) && self.queue(action, now).is_err() {
            self.failure = Some(action);
        }
    }

    fn queue(&mut self, action: u8, now: Instant) -> Result<(), String> {
        let status = self.status(now);
        if !status.live {
            return Err("尚未收到头显输入状态。".into());
        }
        if action != PAUSE {
            if status.pending {
                return Err("请等待头显确认上一次设置。".into());
            }
            if !status.authorized || !status.allow_input {
                return Err("请从头显连接电脑，并在设置页确认无障碍服务已授权。".into());
            }
        }
        self.serial = self.serial.checked_add(1).ok_or("请重新连接头显。")?;
        if action == PAUSE {
            // Discard even the tap queued for the next frame. No round trip
            // to the headset is needed to suspend the local mapping.
            self.release();
        }
        self.request = Some(Request {
            action,
            started: now,
            sent: None,
        });
        self.failure = None;
        Ok(())
    }

    pub(super) fn set_brightness(&mut self, percent: u8, now: Instant) -> Result<(), String> {
        if !(4..=100).contains(&percent)
            || !self
                .live(now)
                .is_some_and(|s| (1..=100).contains(&s.brightness))
        {
            return Err("无法调整亮度，请检查头显连接和客户端版本。".into());
        }
        self.display_pending = Some(percent);
        Ok(())
    }

    pub(super) fn display_command(
        &mut self,
        now: Instant,
        motion: Option<Adjustment>,
    ) -> Option<[u8; 28]> {
        let pending = self.display_pending.take();
        let sample = self.live(now)?;
        if sample.extra.bits & DISPLAY == 0 {
            return None;
        }
        // Only opt into the XHI2 high byte when both sides support it.
        let turns = motion
            .filter(|(mapping, _, _)| {
                mapping.rotation == crate::settings::Rotation::HeadsetBrightness
            })
            .map_or(0, |(_, turns, _)| turns);
        let delta = (turns as f32 / crate::gestures::SPAN as f32).clamp(-1., 1.);
        if self.display_subscribed
            && (1..=100).contains(&sample.brightness)
            && (pending.is_some() || turns != 0)
        {
            self.backlight
                .adjust(now, sample.brightness, pending, delta);
        }
        self.backlight.pump(now, sample);
        let (mask, level) = if !self.display_subscribed {
            self.display_subscribed = true;
            (0x100u32, 0.)
        } else if sample.extra.bits & (1 << 31) != 0 {
            return None;
        } else if let Some(percent) = pending {
            (0x400, f32::from(percent) / 100.)
        } else {
            if !(1..=100).contains(&sample.brightness) || turns == 0 {
                return None;
            }
            (0x200, delta)
        };
        let mut packet = [0; 28];
        packet[..4].copy_from_slice(b"CTL1");
        packet[4..8].copy_from_slice(&mask.to_le_bytes());
        packet[20..24].copy_from_slice(&level.to_le_bytes());
        Some(packet)
    }

    pub(super) fn outbound(&mut self, now: Instant) -> (Option<[u8; 8]>, Option<Adjustment>) {
        self.expire(now);
        self.sync_capture(now);
        let request = self.request.as_mut().and_then(|r| {
            if r.sent.is_some_and(|sent| now.duration_since(sent) < RETRY) {
                return None;
            }
            r.sent = Some(now);
            Some(command(self.serial, r.action))
        });
        let motion = self
            .motion
            .take()
            .filter(|(at, ..)| now.duration_since(*at) < ACTIVE)
            .map(|(_, turns, pressed)| (self.mapping, turns, pressed));
        (request, motion)
    }
}

#[cfg(test)]
mod tests;
