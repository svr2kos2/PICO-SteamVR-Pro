//! ADB applies settings on the session-matched headset. Live state comes from the APK.
use crate::adb::{self, Failure};
use serde::Serialize;
use std::{
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const CONFIRMATION: Duration = Duration::from_secs(6);
// XHI2 heartbeats can repeat the same cached property sample for a second.
const PROPERTY_REFRESH: Duration = Duration::from_secs(1);
const PROBE_NO_DEVICE_COOLDOWN: Duration = Duration::from_secs(2);
const PROBE_ERROR_COOLDOWN: Duration = Duration::from_secs(10);
const MAX_ATTEMPTS: u8 = 3;
const UNCONFIRMED: &str = "头显尚未确认手臂透视设置，请检查头显回报和 ADB 连接后重试。";

#[derive(Clone, Copy)]
pub(super) struct Target {
    pub nonce: [u8; 16],
    pub missing: u8,
    pub service_bound: Option<bool>,
    pub power_allowlisted: Option<bool>,
    pub arms: Option<bool>,
    pub mask_enabled: Option<bool>,
    pub can_open_by_app: Option<bool>,
}

impl Target {
    // Only differences actually reported by the APK count for the ADB warning.
    fn arm_changes(self) -> u8 {
        self.missing & (adb::CAN_OPEN | adb::MASK_ON | adb::MASK_OFF)
    }

    // Only the user's input setup action can request a persistent power
    // exception. Older APKs cannot report it, so check it during a new grant.
    fn input_flags(self) -> u8 {
        let mut flags = self.missing & adb::ACCESSIBILITY;
        if self.power_allowlisted == Some(false) || (self.power_allowlisted.is_none() && flags != 0)
        {
            flags |= adb::POWER_ALLOWLIST;
        }
        flags
    }

    fn confirmed(self) -> bool {
        match self.arms {
            Some(true) => self.mask_enabled == Some(true) && self.can_open_by_app == Some(false),
            Some(false) => self.mask_enabled == Some(false),
            None => false,
        }
    }
}

#[derive(Clone, Copy)]
struct ArmJob {
    desired: Option<bool>,
    flags: u8,
    show_busy: bool,
}

#[derive(Default)]
struct Arms {
    desired: Option<bool>,
    queued: Option<ArmJob>,
    active: Option<ArmJob>,
    requested: bool,
    may_be_on: bool,
    restored: Option<Instant>,
    // A superseded write can still change the property after our last sample.
    // Keep the compensating command even when that sample shows no difference.
    compensate: bool,
    sent: Option<Instant>,
    attempts: u8,
    next_probe: Option<Instant>,
    no_device: bool,
    error: Option<String>,
}

impl Arms {
    fn reset_retries(&mut self) {
        self.attempts = 0;
        self.next_probe = None;
        self.no_device = false;
        self.error = None;
    }

    fn update(&mut self, target: Target, explicit: Option<bool>, now: Instant) {
        let changed = self.desired != target.arms;
        if changed || explicit.is_some() {
            self.reset_retries();
        }
        if changed {
            self.desired = target.arms;
            self.queued = None;
            let cached_before_restore = self
                .restored
                .take()
                .is_some_and(|t| now.saturating_duration_since(t) < PROPERTY_REFRESH);
            self.compensate |=
                self.active.is_some() || self.sent.is_some() || cached_before_restore;
            self.sent = None;
        }
        // If the intent changed back to the active job, its result still
        // belongs to this intent. Never enqueue another copy of that job.
        if self.active.is_some_and(|job| job.desired == target.arms) {
            return;
        }
        let Some(enabled) = target.arms else {
            if (self.requested || self.active.is_some()) && self.retry_due(now) {
                self.queued = Some(ArmJob {
                    desired: None,
                    flags: adb::RESTORE,
                    show_busy: false,
                });
            }
            return;
        };
        if let Some(sent) = self.sent {
            let elapsed = now.saturating_duration_since(sent);
            if target.confirmed() && elapsed >= PROPERTY_REFRESH {
                self.sent = None;
                self.compensate = false;
            } else if explicit.is_none() {
                if elapsed < CONFIRMATION {
                    return;
                }
                self.error = Some(UNCONFIRMED.into());
                self.next_probe.get_or_insert(sent + PROBE_ERROR_COOLDOWN);
            } else {
                self.sent = None;
                self.compensate = true;
            }
        }
        if target.confirmed() && !self.compensate {
            self.may_be_on &= enabled;
            self.queued = None;
            self.reset_retries();
            return;
        }
        if !self.retry_due(now) {
            return;
        }

        let mut flags = target.arm_changes();
        // A property may not exist yet on a fresh boot. Keep initializing
        // requested flags when ADB is available, without inferring their value.
        if enabled {
            if target.can_open_by_app.is_none() {
                flags |= adb::CAN_OPEN;
            }
            if target.mask_enabled.is_none() {
                flags |= adb::MASK_ON;
            }
        }
        if self.compensate || (!enabled && self.may_be_on && target.mask_enabled.is_none()) {
            // A restore can change both properties behind a cached XHI2 sample.
            flags |= if enabled {
                adb::CAN_OPEN | adb::MASK_ON
            } else {
                adb::MASK_OFF
            };
        }
        if flags == 0 {
            self.queued = None;
        } else {
            self.queued = Some(ArmJob {
                desired: target.arms,
                flags,
                show_busy: explicit.unwrap_or_else(|| self.queued.is_some_and(|job| job.show_busy)),
            });
        }
    }

    fn retry_due(&self, now: Instant) -> bool {
        self.attempts < MAX_ATTEMPTS && self.next_probe.is_none_or(|until| now >= until)
    }

    fn start(&mut self) -> Option<ArmJob> {
        let job = self.queued.take()?;
        self.active = Some(job);
        Some(job)
    }

    fn finish(&mut self, job: ArmJob, result: Result<(), Failure>, now: Instant) {
        self.active = None;
        // NoDevice and Auth are returned before the shell can run. Other
        // errors may be reported after a partial write and need rollback.
        if job.desired.is_some() && matches!(result, Ok(()) | Err(Failure::Other(_))) {
            self.requested = true;
            self.may_be_on |= job.flags & adb::MASK_ON != 0;
        }
        if job.desired != self.desired {
            if self.desired.is_none() && !self.requested {
                self.queued = None;
                self.compensate = false;
            }
            return;
        }
        self.no_device = matches!(result, Err(Failure::NoDevice(_)));
        match result {
            Ok(()) if job.desired.is_none() => {
                // The device keeps the original values and never sends them back.
                *self = Self {
                    restored: Some(now),
                    ..Self::default()
                };
            }
            Ok(()) => {
                self.attempts += 1;
                self.sent = Some(now);
                self.error = None;
                self.next_probe = None;
                self.compensate = false;
            }
            Err(failure) => {
                // An unplugged headset is not a failed write. Keep watching
                // heartbeats so plugging in ADB can complete the current intent.
                if self.no_device {
                    self.error = None;
                    self.next_probe = Some(now + PROBE_NO_DEVICE_COOLDOWN);
                } else {
                    self.attempts += 1;
                    self.error = Some(failure.message());
                    self.next_probe = Some(now + PROBE_ERROR_COOLDOWN);
                }
                if job.desired.is_none() {
                    self.error = Some(
                        "无法立即恢复手臂透视原设置，请检查 ADB 连接。断开串流时头显会尝试恢复。"
                            .into(),
                    );
                }
            }
        }
    }
}

enum Rebind {
    Queued(Instant),
    Running,
    Waiting(Instant),
    Confirmed,
    Failed(String),
}

#[derive(Default)]
struct State {
    worker_active: bool,
    generation: u64,
    nonce: [u8; 16],
    manual_busy: bool,
    pending_manual: Option<u8>,
    last_manual: Option<Result<Instant, String>>,
    rebind: Option<Rebind>,
    arms: Arms,
}

impl State {
    fn observe_binding(&mut self, target: Target, now: Instant) {
        match self.rebind {
            Some(Rebind::Queued(_)) if target.service_bound != Some(false) => {
                self.pending_manual = None;
                self.manual_busy = false;
                self.rebind = None;
            }
            Some(Rebind::Queued(_)) => self.rebind = Some(Rebind::Queued(now)),
            Some(Rebind::Waiting(_)) if target.service_bound == Some(true) => {
                self.rebind = Some(Rebind::Confirmed);
            }
            Some(Rebind::Confirmed) if target.service_bound != Some(true) => self.rebind = None,
            // A late recovery (including Android reconnecting on its own)
            // supersedes an ADB error without attributing success to the request.
            Some(Rebind::Failed(_)) if target.service_bound == Some(true) => self.rebind = None,
            _ => {}
        }
    }

    fn busy(&self) -> bool {
        self.manual_busy
            || matches!(self.rebind, Some(Rebind::Waiting(at)) if at.elapsed() < CONFIRMATION)
    }

    fn reset(&mut self, nonce: [u8; 16]) {
        // An old runner may still hold the ADB transport. Keep one worker
        // and have it discard the old result before draining the new queue.
        *self = Self {
            worker_active: self.worker_active,
            generation: self.generation.wrapping_add(1),
            nonce,
            ..Self::default()
        };
    }

    fn admit(&mut self, nonce: [u8; 16]) -> Result<(), String> {
        if nonce == [0; 16] {
            return Err("头显未提供本次连接的匹配信息。".into());
        }
        if self.nonce == [0; 16] {
            self.nonce = nonce;
        }
        if self.nonce != nonce {
            return Err("头显连接已更换，请重试。".into());
        }
        Ok(())
    }
}

#[derive(Serialize)]
pub(crate) struct Status {
    can_configure: bool,
    busy: bool,
    rebind: bool,
    arm_sync_busy: bool,
    arm_sync_pending: bool,
    arm_sync_needs_adb: bool,
    error: Option<String>,
    arm_sync_error: Option<String>,
    message: Option<&'static str>,
}

enum Job {
    Manual(u8),
    Arms(ArmJob),
}

#[derive(Default)]
pub(super) struct Control {
    state: Mutex<State>,
}

impl Control {
    pub(super) fn disconnect(&self) {
        self.state.lock().unwrap().reset([0; 16]);
    }

    pub(super) fn status(&self, target: Option<Target>) -> Status {
        let state = self.state.lock().unwrap();
        let same = target.is_some_and(|t| t.nonce == state.nonce);
        let (error, message) = match (state.last_manual.as_ref(), target.filter(|_| same)) {
            (_, Some(t)) if state.rebind.is_some() => match state.rebind {
                Some(Rebind::Confirmed) if t.service_bound == Some(true) => {
                    (None, Some("头显已确认输入服务重新绑定。"))
                }
                Some(Rebind::Waiting(at)) if at.elapsed() >= CONFIRMATION => (
                    Some(
                        "头显尚未确认输入服务绑定。请让串流回到前台并重新连接，仍未绑定时再重试。"
                            .into(),
                    ),
                    None,
                ),
                Some(Rebind::Waiting(_)) => (None, Some("正在等待头显确认输入服务绑定。")),
                Some(Rebind::Queued(_) | Rebind::Running) => {
                    (None, Some("正在请求重新绑定输入服务…"))
                }
                Some(Rebind::Failed(ref error)) => (Some(error.clone()), None),
                _ => (None, None),
            },
            (Some(Err(e)), Some(_)) => (Some(e.clone()), None),
            (Some(Ok(sent)), Some(t)) => {
                if t.input_flags() == 0 {
                    let message = if t.power_allowlisted.is_some() {
                        "头显已确认配置。"
                    } else {
                        "无障碍已授权，头显未回报电池优化状态。"
                    };
                    (None, Some(message))
                } else if sent.elapsed() >= CONFIRMATION {
                    let item = if t.missing & adb::ACCESSIBILITY != 0 {
                        "无障碍授权"
                    } else {
                        "电池优化白名单"
                    };
                    (
                        Some(format!("头显尚未确认{item}，请保持连接后重试。")),
                        None,
                    )
                } else {
                    (None, Some("已发送配置，等待头显确认。"))
                }
            }
            _ => (None, None),
        };
        let arms = &state.arms;
        let current = target.is_none_or(|t| t.nonce == state.nonce && t.arms == arms.desired);
        let expired = arms.sent.is_some_and(|sent| sent.elapsed() >= CONFIRMATION);
        let arm_sync_needs_adb = current
            && arms.no_device
            && target.is_some_and(|t| t.arms.is_some() && t.arm_changes() != 0);
        // A later device lookup supersedes the previous attempt's timeout.
        let arm_sync_error = if !current || arm_sync_needs_adb {
            None
        } else if expired {
            Some(UNCONFIRMED.into())
        } else {
            arms.error.clone()
        };
        let busy = state.busy();
        Status {
            can_configure: target.is_some() && !busy,
            busy,
            rebind: state.rebind.is_some() && same,
            arm_sync_busy: current
                && [arms.active, arms.queued]
                    .iter()
                    .flatten()
                    .any(|j| j.show_busy && j.desired == arms.desired),
            arm_sync_pending: current && arms.sent.is_some() && !expired,
            arm_sync_needs_adb,
            error,
            arm_sync_error,
            message,
        }
    }

    pub(super) fn configure_accessibility(self: &Arc<Self>, target: Target) -> Result<(), String> {
        self.start_accessibility_with(target, adb::configure)
    }

    pub(super) fn rebind(self: &Arc<Self>, target: Target) -> Result<(), String> {
        self.start_manual(target, adb::REBIND, adb::configure)
    }

    pub(super) fn sync_arms(
        self: &Arc<Self>,
        target: Target,
        show_busy: bool,
    ) -> Result<(), String> {
        self.start_arm_sync_with(target, show_busy, adb::configure)
    }

    pub(super) fn poll_arms(self: &Arc<Self>, target: Target) {
        self.poll_arms_with(target, adb::configure);
    }

    fn schedule(
        self: &Arc<Self>,
        state: &mut State,
        runner: impl Fn([u8; 16], u8) -> Result<(), Failure> + Send + 'static,
    ) -> Result<(), String> {
        if state.worker_active || (state.pending_manual.is_none() && state.arms.queued.is_none()) {
            return Ok(());
        }
        let control = Arc::clone(self);
        thread::Builder::new()
            .name("psvrp-headset-setup".into())
            .spawn(move || control.drain_queue(&runner))
            .map_err(|_| {
                let msg = "无法启动头显配置任务。".to_owned();
                if state.pending_manual.take().is_some() {
                    state.manual_busy = false;
                    state.rebind = None;
                    state.last_manual = Some(Err(msg.clone()));
                }
                if state.arms.queued.take().is_some() {
                    state.arms.error = Some(msg.clone());
                    state.arms.next_probe = Some(Instant::now() + PROBE_ERROR_COOLDOWN);
                }
                msg
            })?;
        state.worker_active = true;
        Ok(())
    }

    fn drain_queue(&self, runner: &impl Fn([u8; 16], u8) -> Result<(), Failure>) {
        loop {
            let (generation, nonce, job) = {
                let mut state = self.state.lock().unwrap();
                let job = if let Some(flags) = state.pending_manual.take() {
                    if let Some(Rebind::Queued(at)) = state.rebind {
                        if at.elapsed() >= super::dial::IDLE {
                            state.rebind = Some(Rebind::Failed(
                                "头显状态已过期，请让串流回到前台后重试。".into(),
                            ));
                            state.manual_busy = false;
                            continue;
                        }
                        state.rebind = Some(Rebind::Running);
                    }
                    Job::Manual(flags)
                } else if let Some(job) = state.arms.start() {
                    Job::Arms(job)
                } else {
                    state.worker_active = false;
                    return;
                };
                (state.generation, state.nonce, job)
            };
            let result = runner(
                nonce,
                match job {
                    Job::Manual(flags) => flags,
                    Job::Arms(job) => job.flags,
                },
            );
            let mut state = self.state.lock().unwrap();
            if state.generation != generation {
                continue;
            }
            match job {
                Job::Manual(flags) => {
                    if flags == adb::REBIND {
                        state.rebind = Some(match result {
                            Ok(()) => Rebind::Waiting(Instant::now()),
                            Err(error) => Rebind::Failed(error.message()),
                        });
                    } else {
                        state.rebind = None;
                        state.last_manual =
                            Some(result.map(|()| Instant::now()).map_err(Failure::message));
                    }
                    state.manual_busy = false;
                }
                Job::Arms(job) => state.arms.finish(job, result, Instant::now()),
            }
        }
    }

    fn start_accessibility_with(
        self: &Arc<Self>,
        target: Target,
        runner: impl Fn([u8; 16], u8) -> Result<(), Failure> + Send + 'static,
    ) -> Result<(), String> {
        self.start_manual(target, target.input_flags(), runner)
    }

    fn start_manual(
        self: &Arc<Self>,
        target: Target,
        flags: u8,
        runner: impl Fn([u8; 16], u8) -> Result<(), Failure> + Send + 'static,
    ) -> Result<(), String> {
        if flags == adb::REBIND
            && (target.missing & adb::ACCESSIBILITY != 0 || target.service_bound != Some(false))
        {
            return Err("仅可重新绑定已授权且未连接的输入服务，请刷新头显状态。".into());
        }
        let mut state = self.state.lock().unwrap();
        state.admit(target.nonce)?;
        if state.busy() {
            return Err("正在配置头显输入，请稍候。".into());
        }
        state.manual_busy = true;
        state.last_manual = None;
        state.pending_manual = Some(flags);
        state.rebind = (flags == adb::REBIND).then(|| Rebind::Queued(Instant::now()));
        self.schedule(&mut state, runner)
    }

    fn start_arm_sync_with(
        self: &Arc<Self>,
        target: Target,
        show_busy: bool,
        runner: impl Fn([u8; 16], u8) -> Result<(), Failure> + Send + 'static,
    ) -> Result<(), String> {
        let mut state = self.state.lock().unwrap();
        state.admit(target.nonce)?;
        state.arms.update(target, Some(show_busy), Instant::now());
        self.schedule(&mut state, runner)
    }

    fn poll_arms_with(
        self: &Arc<Self>,
        target: Target,
        runner: impl Fn([u8; 16], u8) -> Result<(), Failure> + Send + 'static,
    ) {
        let mut state = self.state.lock().unwrap();
        if state.admit(target.nonce).is_err() {
            return;
        }
        let now = Instant::now();
        state.observe_binding(target, now);
        state.arms.update(target, None, now);
        let _ = self.schedule(&mut state, runner);
    }
}

#[cfg(test)]
mod tests;
