//! Each bound anchor stores a calibration centre and A_from_station poses.
//! Joint recovery uses live driver poses only. No Standing/Chaperone edits.
mod agent;
mod cache;
mod catalog;
mod coarse;
mod comparison;
pub(crate) use catalog::{Ack, Inventory};
use catalog::{Catalog, Metadata};
mod deletion;
mod fit;
mod manual;
mod point_fit;
mod preview;
mod recovery;
mod rooms;
mod selection;
mod space_cal;
mod stations;
mod sync;
pub(crate) use sync::Policy;
mod transform;

use agent::{Agent, Permit, Reply};
use deletion::Deletion;
pub(crate) use manual::Change as ManualChange;
use recovery::worker;
use rooms::{Profile, Space};
use serde::{Deserialize, Serialize};
pub(crate) use stations::is_openhouse;
use std::{
    fs, io,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
pub(crate) use transform::Report;
use transform::{Key, Rigid};

#[derive(Clone)]
pub struct Source {
    pub module: PathBuf,
    pub config: PathBuf,
    pub runtime: PathBuf,
    pub session: PathBuf,
    pub pid: u32,
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Add,
    Update,
    Cancel,
    Rename,
    Forget,
    Delete,
    Preview,
    Pause,
    Resume,
}

impl Action {
    fn metadata(self) -> bool {
        matches!(self, Self::Rename | Self::Forget)
    }
}

#[derive(Default, Serialize, Clone)]
struct Anchor {
    target: String,
    anchor: String,
    name: String,
    saved: bool,
    visible: bool,
    selected: bool,
    stations: usize,
    live_stations: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    station_summary: Option<String>,
    can_update: bool,
    can_delete: bool,
    can_preview: bool,
    warning: String,
}
/// The confirmed Lighthouse-to-PICO transform, including live driver levelling.
/// Preview commands never replace this value until the fitting step is confirmed.
#[derive(Clone, Copy, Serialize)]
struct Current {
    source: &'static str,
    transform: Rigid,
    external: bool,
}

#[derive(Default, Serialize, Clone)]
pub struct Status {
    enabled: bool,
    phase: &'static str,
    message: String,
    devices: u32,
    targets: Vec<manual::Target>,
    can_manual: bool,
    can_import: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    current: Option<Current>,
    #[serde(skip)]
    manual_start: Option<manual::Start>,
    #[serde(skip_serializing_if = "Option::is_none")]
    manual: Option<manual::Calibration>,
    catalog_ready: bool,
    cached: bool,
    stations: Vec<stations::DisplayStation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    station_source: Option<&'static str>,
    station_universe: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    details: Option<rooms::Details>,
    station_status_known: bool,
    online_stations: usize,
    valid_stations: usize,
    saved: usize,
    applied: bool,
    can_add: bool,
    can_pause: bool,
    can_resume: bool,
    can_cancel: bool,
    anchors: Vec<Anchor>,
    position_error_mm: Option<f64>,
    angle_error_deg: Option<f64>,
    #[serde(skip)]
    selected: Option<Key>,
    #[serde(skip)]
    warnings: Vec<(Key, String)>,
    // Only the selected details request needs the complete station breakdown.
    #[serde(skip)]
    checks: Vec<(Key, Arc<comparison::StationCheck>)>,
}

impl Status {
    fn set(&mut self, phase: &'static str, message: impl Into<String>) {
        self.phase = phase;
        self.message = message.into();
    }
    fn check(&self, key: Key) -> Option<&comparison::StationCheck> {
        self.checks
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, c)| c.as_ref())
    }
    fn row(&self, key: Key, p: Option<&Profile>, visible: bool, managed: bool) -> Anchor {
        Anchor {
            target: key.target(),
            anchor: key.short(),
            name: p.map(|p| p.name.clone()).unwrap_or_default(),
            saved: p.is_some(),
            visible,
            selected: self.applied && self.selected == Some(key),
            stations: p.map_or(0, |p| p.stations.len()),
            live_stations: p.map_or(0, |p| p.stations.len()),
            station_summary: self
                .check(key)
                .filter(|_| visible && p.is_some())
                .map(|c| c.summary.clone()),
            can_update: visible && self.can_add && managed,
            can_delete: visible && managed,
            can_preview: false,
            warning: self
                .warnings
                .iter()
                .filter(|(k, _)| visible && *k == key)
                .map(|(_, w)| w.as_str())
                .collect::<Vec<_>>()
                .join(" "),
        }
    }
}

#[derive(Default)]
struct State {
    sync: sync::SpatialSync,
    // A committed manual/imported correction belongs to this LOCAL space.
    // Anchor visibility, catalog edits and writes cannot preempt it.
    pinned: bool,
    catalog: Catalog,
    disconnected: bool,
    last: Option<(Report, Instant)>,
    head_m: Option<[f64; 3]>,
    floor_generation: Option<u32>,
    floor_y: f64,
    pending_y: f64,
    worker: Option<thread::Thread>,
    epoch: u64,
    permit: Option<Permit>,
    status: Status,
    manual: Option<manual::Calibration>,
    action: Option<(Action, Option<Key>, u64)>,
    outbound: Option<u32>,
    creating: Option<u32>,
    manage_anchors: bool,
    preview_supported: bool,
    preview: Option<preview::Preview>,
    deleting: Option<Deletion>,
    delete_error: Option<&'static str>,
}
fn request_id() -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        if id != 0 {
            return id;
        }
    }
}
const MAX_AGE: Duration = Duration::from_millis(700);
impl State {
    fn revoke(&self) {
        if let Some(p) = &self.permit {
            p.revoke();
        }
    }
    fn invalidate(&mut self) {
        self.revoke();
        self.pending_y = 0.;
        self.epoch = self.epoch.wrapping_add(1);
        self.outbound = None;
        self.creating = None;
        self.preview = None;
        self.pinned = false;
        self.status.current = None;
        self.status.selected = None;
        self.status.can_add = false;
        self.status.can_manual = false;
        self.manual = None;
        self.status.applied = false;
        self.status.checks.clear();
        self.status.warnings.clear();
    }
    fn invalidate_anchors(&mut self) {
        if !self.pinned && self.manual.is_none() {
            self.invalidate();
        }
    }
    fn live(&self, epoch: u64) -> bool {
        !self.disconnected && self.sync.enabled() && epoch == self.epoch
    }
    fn can_drive(&self, epoch: u64) -> bool {
        self.live(epoch) && (self.pinned || self.manual.is_some() || self.accepts(epoch))
    }
    fn accepts(&self, epoch: u64) -> bool {
        self.live(epoch)
            && self.sync.receiving()
            && self.catalog.accepts()
            && self.action.is_none()
            && self.deleting.as_ref().is_none_or(|op| !op.bound)
            && self.current().is_some_and(Report::ready)
    }
    fn current(&self) -> Option<&Report> {
        self.last
            .as_ref()
            .filter(|(_, t)| t.elapsed() <= MAX_AGE)
            .map(|(r, _)| r)
    }
    fn can_manage(&self) -> bool {
        self.manage_anchors
            && self.sync.receiving()
            && !self.disconnected
            && self.catalog.ready()
            && self.manual.is_none()
            && self.action.is_none()
            && self.deleting.is_none()
            && self.creating.is_none()
            && !self.preview_pending()
            && !self.status.can_cancel
            && self.status.phase != "applying"
    }
    fn report(&mut self, r: Report) {
        if !self.catalog.observe(&r) {
            self.invalidate_anchors();
            self.last = None;
            return;
        }
        if let Some(op) = &mut self.deleting {
            op.acknowledge(&r);
        }
        if self
            .preview
            .as_ref()
            .is_some_and(|op| r.get(op.key).is_none())
        {
            self.preview = None;
        }
        // A create acknowledgement may precede the first stable pose of the
        // new UUID. Only this *one* extra, not-yet-bound UUID is expected.
        let selected = self.status.selected.filter(|_| self.status.applied);
        let same = if self.manual.is_some() || self.pinned {
            // First authorization or a stale anchor heartbeat need not interrupt
            // a local edit. An actual change of LOCAL reference always does.
            self.last.as_ref().is_none_or(|(prev, _)| {
                prev.headset == r.headset && prev.generation == r.generation
            })
        } else {
            self.current().is_some_and(|prev| {
                prev.headset == r.headset
                    && prev.generation == r.generation
                    && prev.ready() == r.ready()
                    && if let Some(key) = selected {
                        // Incoming anchors and their residuals are diagnostics.
                        // Keep the running fit until its own reference is lost.
                        prev.get(key).is_some() && r.get(key).is_some()
                    } else {
                        prev.visible.iter().all(|&(k, p)| match r.get(k) {
                            Some(q) => p.close(q),
                            None => self
                                .deleting
                                .as_ref()
                                .is_some_and(|op| op.removed_unbound(k)),
                        }) && r.visible.iter().all(|&(k, _)| {
                            prev.get(k).is_some()
                                || self.creating == Some(r.request)
                                    && r.result == 2
                                    && k.anchor == r.created
                        })
                    }
            })
        };
        if !same {
            self.invalidate();
        }
        self.last = Some((r, Instant::now()));
    }
}

#[derive(Default)]
pub struct Control {
    state: Mutex<State>,
    cache: cache::Cache,
}

impl Control {
    pub fn new(cache_file: PathBuf) -> Self {
        Self {
            cache: cache::Cache::open(cache_file),
            ..Default::default()
        }
    }
    pub fn status(&self, enabled: bool) -> Status {
        self.snapshot(enabled, None).unwrap()
    }
    pub fn snapshot(&self, enabled: bool, target: Option<&str>) -> Result<Status, String> {
        let state = self.state.lock().unwrap();
        let mut s = state.status.clone();
        s.enabled = enabled;
        if !enabled {
            let message = if state.disconnected {
                ""
            } else {
                state.sync.off_message()
            };
            s.set("disabled", message);
            s.applied = false;
            s.current = None;
            s.can_add = false;
            s.can_pause = false;
            s.can_resume = false;
            s.can_cancel = false;
        } else if s.phase.is_empty() {
            s.set("waiting", "请使用个人 SteamVR 环境连接头显，等待空间定位。");
        }
        if enabled && !state.disconnected {
            state.catalog.annotate(&mut s);
            if !state.manage_anchors
                && state.permit.is_some()
                && !state.pinned
                && state.manual.is_none()
            {
                s.set(
                    "waiting",
                    "本次连接仅支持手动校准。更新头显应用后可同步锚点。",
                );
            } else if state.sync.changing() {
                s.set("syncing", "正在启用头显锚点同步。");
                s.catalog_ready = false;
            }
        }
        let report = state.current().filter(|_| enabled);
        if state.disconnected && enabled {
            s.set("waiting", "头显已断开，正在等待重新连接。");
            s.cached = !state.catalog.entries.is_empty();
            s.can_cancel = false;
            s.can_resume = false;
            s.can_pause = false;
            s.catalog_ready = false;
        } else if enabled && (state.deleting.is_some() || state.preview_pending()) {
            if state.deleting.is_some() {
                s.set("deleting", "正在删除头显上的本地锚点，等待头显确认。");
            } else {
                s.set("previewing", "正在请求头显暂停串流并预览锚点。");
            }
            s.can_add = false;
            s.can_pause = false;
            s.can_resume = false;
            s.can_cancel = false;
        } else if enabled && let Some(error) = state.delete_error {
            s.set("error", error);
        }
        let managed = enabled && s.catalog_ready && state.can_manage();
        let preview = enabled && s.catalog_ready && state.can_preview();
        state.describe_manual(&mut s);
        s.can_add &= managed && report.is_some_and(Report::ready);
        if enabled && state.catalog.downloaded() {
            for entry in &state.catalog.entries {
                let key = entry.key;
                let visible = report.and_then(|r| r.get(key)).is_some();
                let mut row = s.row(key, entry.profile(), visible, managed);
                row.can_preview = visible && preview;
                row.name = entry.name().into();
                row.stations = entry.station_count();
                s.saved += usize::from(row.saved);
                if target == Some(&row.target) {
                    let mut details = entry.details();
                    if row.station_summary.is_some() {
                        details.station_check = s.check(key).cloned();
                    }
                    s.details = Some(details);
                }
                s.anchors.push(row);
            }
        } else {
            self.cache.show(&mut s, target);
        }
        if target.is_some() && s.details.is_none() {
            return Err("该锚点已不在当前头显列表中。".into());
        }
        Ok(s)
    }
    pub fn action(
        &self,
        action: Action,
        target: Option<&str>,
        name: Option<&str>,
    ) -> Result<(), String> {
        const CHANGED: &str = "当前状态已变化，请刷新后重试。";
        if (action == Action::Rename) != name.is_some()
            || (action.metadata()
                || matches!(action, Action::Update | Action::Delete | Action::Preview))
                != target.is_some()
        {
            return Err("锚点操作参数无效。".into());
        }
        let mut state = self.state.lock().unwrap();
        if state.disconnected
            || !state.sync.receiving()
            || !state.catalog.ready()
            || state.manual.is_some()
            || state.action.is_some()
            || state.deleting.is_some()
            || state.preview_pending()
        {
            return Err(CHANGED.into());
        }
        state.delete_error = None;
        let s = &state.status;
        if action.metadata() {
            if s.can_cancel || s.phase == "applying" {
                return Err(CHANGED.into());
            }
            let entry = state
                .catalog
                .entries
                .iter()
                .find(|e| Some(e.key.target().as_str()) == target)
                .ok_or(CHANGED)?;
            let key = entry.key;
            let data = if let Some(name) = name {
                entry.data.renamed(name)?
            } else {
                if entry.profile().is_none() {
                    return Err(CHANGED.into());
                }
                if state.current().is_some_and(|r| r.get(key).is_some()) {
                    state.invalidate_anchors();
                }
                Metadata::blank()
            };
            return state.catalog.queue(key, data);
        }
        let key = state.current().and_then(|r| {
            r.visible
                .iter()
                .find(|(k, _)| Some(k.target().as_str()) == target)
                .map(|p| p.0)
        });
        if action == Action::Delete {
            let key = key.ok_or(CHANGED)?;
            let bound = state.catalog.find(key).is_some();
            return state.delete(key, bound);
        }
        if action == Action::Preview {
            return state.queue_preview(key.ok_or(CHANGED)?);
        }
        let ok = match action {
            Action::Add | Action::Update => {
                s.can_add
                    && state.current().is_some_and(Report::ready)
                    && (action == Action::Add || key.is_some())
            }
            Action::Pause => s.can_pause,
            Action::Resume => s.can_resume,
            Action::Cancel => s.can_cancel,
            _ => false,
        };
        if !ok {
            return Err(CHANGED.into());
        }
        if action == Action::Pause {
            state.invalidate();
        }
        state.status.can_manual = false;
        state.action = Some((action, key, state.epoch));
        Ok(())
    }
    pub fn take_request(&self) -> Option<Vec<u8>> {
        let mut s = self.state.lock().unwrap();
        if let Some(packet) = s.sync.next_packet() {
            return Some(packet);
        }
        if !s.sync.receiving() {
            return None;
        }
        if let Some(b) = s.catalog.take_packet() {
            return Some(b);
        }
        if s.deleting.is_some() {
            return s.delete_packet();
        }
        if s.preview.is_some() {
            return s.preview_packet();
        }
        if !s.accepts(s.epoch) {
            return None;
        }
        let mut b = *b"XAC1\0\0\0\0";
        b[4..].copy_from_slice(&s.outbound.take()?.to_be_bytes());
        Some(b.to_vec())
    }
    // The wire's LOCAL origin never gets rewritten for a floor adjustment.
    // Keep committed transforms and live observations in the same PC frame.
    pub fn floor_update(&self, generation: u32, y: f32) {
        let mut state = self.state.lock().unwrap();
        if state.disconnected {
            return;
        }
        let dy = f64::from(y) - state.floor_y;
        state.floor_y = f64::from(y);
        if state.floor_generation.replace(generation).unwrap_or(1) != generation {
            state.invalidate();
            state.last = None;
            state.head_m = None;
        } else if dy != 0. {
            if let Some((r, _)) = &mut state.last {
                r.lift(dy);
            }
            if let Some(head) = &mut state.head_m {
                head[1] += dy;
            }
            state.pending_y += dy;
            // Do not mix samples taken across a change of reference. Discard
            // only a live edit, then roll its preview back to the shifted commit.
            state.manual = None;
            state.status.can_manual = false;
            state.status.can_add = false;
        } else {
            return;
        }
        if let Some(worker) = &state.worker {
            worker.unpark();
        }
    }
    pub fn report_at(&self, mut report: Report, position: [f32; 3]) {
        let mut state = self.state.lock().unwrap();
        if !state.sync.receiving()
            || state.disconnected
            || state
                .floor_generation
                .is_some_and(|g| g != report.generation)
        {
            return;
        }
        report.lift(state.floor_y);
        state.head_m = position
            .iter()
            .all(|v| v.is_finite())
            .then(|| position.map(f64::from));
        state.report(report);
    }

    #[cfg(test)]
    pub fn report(&self, report: Report) {
        self.state.lock().unwrap().report(report);
    }

    pub fn start(
        self: &Arc<Self>,
        source: Option<Source>,
        policy: Policy,
        preview: bool,
        enabled: bool,
    ) -> Session {
        let mut session = Session {
            control: self.clone(),
            stop: Arc::new(AtomicBool::new(false)),
            thread: None,
        };
        let mut state = self.state.lock().unwrap();
        state.sync = sync::SpatialSync::new(policy, enabled);
        let managed = policy.available();
        if !managed {
            state.status.set(
                "waiting",
                "本次连接未协商锚点同步。请使用个人 SteamVR 环境和新版头显应用。",
            );
        } else {
            state.catalog.start();
            if source.is_some() {
                state
                    .status
                    .set("waiting", "正在等待头显定位和 SteamVR 就绪。");
            } else {
                state
                    .status
                    .set("blocked", "已停用自动对齐，请检查定位代理和驱动冲突。");
            }
        }
        // Keep station monitoring alive even with no anchor-capable client.
        if managed || source.is_some() {
            let control = self.clone();
            let stop = session.stop.clone();
            match thread::Builder::new()
                .name("anchor-recovery".into())
                .spawn(move || {
                    if let Some(src) = source
                        && let Err(e) = worker(&control, &stop, src)
                    {
                        eprintln!("Alignment: {e}");
                        let mut state = control.state.lock().unwrap();
                        state.status = Status::default();
                        state
                            .status
                            .set("error", "空间对齐无法启动，请检查驱动文件。");
                    }
                    // The headset still owns its catalog even if the proxy is unavailable.
                    while !stop.load(Ordering::Acquire) {
                        control.poll_catalog();
                        control.poll_deletion();
                        thread::park_timeout(Duration::from_millis(175));
                    }
                }) {
                Ok(handle) => {
                    state.manage_anchors = managed;
                    state.preview_supported = preview;
                    state.worker = Some(handle.thread().clone());
                    session.thread = Some(handle)
                }
                Err(_) => state.status.set("error", "无法启动空间对齐线程。"),
            }
        }
        session
    }
}

pub struct Session {
    control: Arc<Control>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}
impl Session {
    // Release the lease immediately. The last confirmed inventory is only
    // visible as a read-only preview while the agent keeps polling stations.
    pub fn disconnect(&self) {
        let mut state = self.control.state.lock().unwrap();
        state.disconnected = true;
        state.invalidate();
        state.last = None;
        state.action = None;
        state.manage_anchors = false;
        state.preview_supported = false;
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.disconnect();
        if let Some(t) = self.thread.take() {
            t.thread().unpark();
            let _ = t.join();
        }
        self.control.poll_deletion();
        self.control.poll_catalog();
        let mut state = self.control.state.lock().unwrap();
        *state = State::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rooms::{ID, Station};

    pub(super) fn snapshot(n: u8) -> Report {
        let headset = [3; 16];
        Report {
            headset,
            state: if n == 0 { 2 } else { 1 },
            generation: 1,
            request: 0,
            result: 0,
            created: [0; 16],
            multi: true,
            visible: (1..=n)
                .map(|i| {
                    (
                        Key {
                            headset,
                            anchor: [i; 16],
                        },
                        ID,
                    )
                })
                .collect(),
        }
    }

    #[test]
    fn creation_accepts_only_the_requested_addition_and_no_reference_loss() {
        let c = Control::default();
        c.report(snapshot(0));
        let epoch = {
            let mut s = c.state.lock().unwrap();
            s.outbound = Some(301);
            s.creating = Some(301);
            s.epoch
        };
        assert_eq!(c.take_request(), Some(b"XAC1\0\0\x01\x2d".to_vec()));
        assert!(c.take_request().is_none());
        let mut ack = Report {
            request: 301,
            result: 2,
            created: [1; 16],
            ..snapshot(0)
        };
        c.report(ack.clone());
        ack.visible = snapshot(1).visible;
        ack.state = 1;
        c.report(ack.clone());
        assert!(c.state.lock().unwrap().accepts(epoch));
        c.report(snapshot(2));
        let mut s = c.state.lock().unwrap();
        assert!(!s.accepts(epoch));
        let epoch = s.epoch;
        s.report(Report {
            state: 0,
            ..snapshot(0)
        });
        s.report(snapshot(2));
        assert!(!s.accepts(epoch));
        let epoch = s.epoch;
        s.last.as_mut().unwrap().1 -= MAX_AGE;
        assert!(s.current().is_none());
        s.report(snapshot(2));
        assert!(!s.accepts(epoch));
        let epoch = s.epoch;
        s.report(Report {
            generation: 2,
            ..snapshot(2)
        });
        assert!(!s.accepts(epoch));
    }
    pub(super) fn file(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!("psvrp-{label}-{}.json", std::process::id()))
    }
    fn room() -> Space {
        Space::observe(
            &file("absent"),
            55,
            [4; 32],
            &[Station {
                serial: "lhb-abc".into(),
                pose: ID,
            }],
        )
        .unwrap()
    }
    pub(super) fn entry(key: Key) -> Profile {
        Profile {
            key,
            name: String::new(),
            center_m: rooms::CREATION_CENTER,
            stations: room().reported,
        }
    }

    #[test]
    fn compare_all_pairs_before_selecting_any_anchor() {
        let mut r = snapshot(4);
        // The first candidate agrees with both others. They disagree
        // with each other. The fourth is visible but has no binding.
        let profiles: Vec<_> = r.visible.iter().take(3).map(|v| entry(v.0)).collect();
        let find = |key| profiles.iter().find(|p| p.key == key);
        r.visible[1].1.0[3] = 0.04;
        r.visible[2].1.0[3] = -0.04;
        r.visible[3].1.0[3] = 1.;
        let mut view = Status::default();
        let result = selection::compare(find, &r, &room(), &mut view, None);
        assert!(result.conflict && result.candidate.is_some());
        assert_eq!(view.position_error_mm, Some(80.));
        assert_eq!(view.warnings.len(), 2);
        assert!(view.warnings.iter().all(|(_, w)| w.contains("80.0 mm")));
        r.visible[2].1 = Rigid::pose([0., 0., 0., 0., 0.04f64.sin(), 0., 0.04f64.cos()]).unwrap();
        let mut view = Status::default();
        assert!(selection::compare(find, &r, &room(), &mut view, None).conflict);
        assert!(view.angle_error_deg.unwrap() > 4.);
        r.visible[2].1 = ID;
        assert!(
            selection::compare(find, &r, &room(), &mut Status::default(), None)
                .candidate
                .is_some()
        );
        let mut moved = room();
        moved.universe = 78;
        let missing = Space::observe(&file("no-map"), 78, [4; 32], &[]).unwrap();
        assert!(
            selection::compare(find, &r, &missing, &mut Status::default(), None)
                .candidate
                .is_none()
        );
        let pending = Space::observe(&file("no-map"), 0, [4; 32], &[]).unwrap();
        assert!(!pending.same_frame(&room()));
        assert!(!room().same_frame(&moved));
    }
    #[test]
    fn adding_disagreeing_anchors_does_not_break_or_replace_the_active_lease() {
        let mut r = snapshot(2);
        let first = r.visible[0].0;
        let held = r.visible[1].0;
        let mut state = State::default();
        let mut only_active = r.clone();
        only_active.visible.remove(0);
        state.report(only_active);
        state.status.selected = Some(held);
        state.status.applied = true;
        let epoch = state.epoch;
        r.visible[0].1.0[3] = 0.1;
        state.report(r.clone());
        assert!(state.accepts(epoch));
        let profiles = [entry(first), entry(held)];
        let mut status = Status::default();
        let selected = selection::compare(
            |key| profiles.iter().find(|p| p.key == key),
            &r,
            &room(),
            &mut status,
            Some((held, ID)),
        );
        assert_eq!(selected.candidate, Some((held, ID)));
        assert!(selected.conflict && status.warnings.len() == 2);
        r.visible[0].1.0[3] = 0.2;
        state.report(r.clone());
        assert!(state.accepts(epoch));
        r.visible.pop();
        state.report(r);
        assert!(!state.accepts(epoch));
    }

    #[test]
    fn live_station_deltas_only_appear_for_the_requested_visible_anchor() {
        let c = Arc::new(Control::default());
        let session = c.start(None, Policy::Fixed, false, true);
        let report = snapshot(2);
        let key = report.visible[0].0;
        let mut p = entry(key);
        p.stations.insert(rooms::serial(12), ID);
        catalog::install_for_test(&c, &report, p.clone());
        c.report(report.clone());
        let mut current = room();
        current.reported = p.stations.clone();
        current.reported.values_mut().next().unwrap().0[3] += 0.035;
        let mut status = Status::default();
        let result = selection::compare(
            |k| (k == key).then_some(&p),
            &report,
            &current,
            &mut status,
            None,
        );
        let (chosen, delta) = result.candidate.unwrap();
        assert_eq!(chosen, key);
        assert!((delta.0[3] + 0.0175).abs() < 1e-8 && !result.conflict);
        assert_eq!(result.sources.len(), 2);
        c.state.lock().unwrap().status = status;
        let poll = c.status(true);
        assert!(poll.anchors[0].warning.contains("35.0 mm"));
        assert!(poll.anchors[1].warning.is_empty());
        assert!(
            poll.anchors[0]
                .station_summary
                .as_ref()
                .unwrap()
                .contains("35.0 mm")
        );
        assert!(poll.anchors[1].station_summary.is_none());
        assert!(poll.details.is_none());
        let details = c
            .snapshot(true, Some(&key.target()))
            .unwrap()
            .details
            .unwrap();
        let check = details.station_check.unwrap();
        assert_eq!(check.rows.len(), 2);
        assert!(check.rows.iter().all(|r| r.exceeded));
        session.disconnect();
        let cached = c.snapshot(true, Some(&key.target())).unwrap();
        assert!(cached.anchors[0].station_summary.is_none());
        assert!(cached.anchors[0].warning.is_empty());
        assert!(cached.details.unwrap().station_check.is_none());
    }

    #[test]
    fn waiting_for_room_never_compares_saved_stations_against_themselves() {
        let report = snapshot(2);
        let profiles: Vec<_> = report.visible.iter().map(|v| entry(v.0)).collect();
        let pending = Space::observe(&file("no-map"), 0, [4; 32], &[]).unwrap();
        let mut status = Status::default();
        selection::compare(
            |k| profiles.iter().find(|p| p.key == k),
            &report,
            &pending,
            &mut status,
            None,
        );
        assert_eq!(status.position_error_mm, None);
        for p in profiles {
            let check = status.check(p.key).unwrap();
            assert!(check.summary.contains("尚未识别"));
            assert!(
                check
                    .rows
                    .iter()
                    .all(|r| r.position_mm.is_none() && r.angle_deg.is_none())
            );
        }
    }

    #[test]
    fn compare_anchor_results_in_pico_after_transforming_each_saved_layout() {
        let mut report = snapshot(2);
        let mut first = entry(report.visible[0].0);
        let pico_from_anchor = Rigid([0., 0., 1., 1., 0., 1., 0., 2., -1., 0., 0., 3.]);
        report.visible[0].1 = pico_from_anchor;
        first
            .stations
            .insert(rooms::serial(0xabc), pico_from_anchor.inverse());
        let profiles = [first, entry(report.visible[1].0)];
        let find = |key| profiles.iter().find(|p| p.key == key);
        let mut view = Status::default();
        let selected = selection::compare(find, &report, &room(), &mut view, None);
        assert!(selected.candidate.unwrap().1.close(ID));
        assert_eq!(view.position_error_mm, Some(0.));
        assert_eq!(view.angle_error_deg, Some(0.));
        let mut jitter = room();
        jitter.reported.values_mut().next().unwrap().0[3] += 0.001;
        assert!(room().same_frame(&jitter));
        let next = selection::compare(find, &report, &jitter, &mut Status::default(), None);
        assert!(!next.candidate.unwrap().1.close(ID));
    }
    #[test]
    fn old_or_unavailable_clients_do_not_enable_add() {
        let c = Arc::new(Control::default());
        let session = c.start(None, Policy::Unavailable, false, true);
        c.report(snapshot(1));
        drop(session);
        assert!(c.state.lock().unwrap().last.is_none());
        let _s = c.start(None, Policy::Fixed, false, true);
        let r = snapshot(1);
        catalog::install_for_test(&c, &r, entry(r.visible[0].0));
        assert_eq!(c.status(true).phase, "blocked");
        assert!(c.action(Action::Add, None, None).is_err());
        assert_eq!(c.status(false).phase, "disabled");
    }
}
