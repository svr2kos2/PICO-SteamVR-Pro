//! Run the real recovery worker state machine against a deterministic
//! Lighthouse room. No SteamVR process, registry writes or headset required.
use super::*;
use crate::alignment::{
    ManualChange as Edit,
    tests::{entry, snapshot},
};
use rooms::ID;
use serde_json::json;

fn translation(x: f64, y: f64, z: f64) -> Rigid {
    Rigid::pose([x, y, z, 0., 0., 0., 1.]).unwrap()
}

struct FakeDriver {
    raw: Rigid,
    correction: Option<Rigid>,
    locked: bool,
    outside: Rigid,
    station: bool,
    verified: bool,
    universe: u64,
}
impl FakeDriver {
    fn new() -> Self {
        Self {
            raw: ID,
            correction: None,
            locked: false,
            outside: ID,
            station: true,
            verified: true,
            universe: 42,
        }
    }
    fn reply(&self) -> Reply {
        let visible = self
            .outside
            .compose(self.correction.unwrap_or(ID))
            .compose(self.raw);
        serde_json::from_value(json!({
           "external":self.outside != ID,
           "total":(self.station && self.verified).then_some(self.outside.compose(self.correction.unwrap_or(ID))),
           "ok":true,"devices":1,"universe":self.universe,"head":ID,
           "marker":self.locked,"applied":self.correction.is_some(),"effective":self.correction,
           "online_stations":u32::from(self.station),
           "station_states":[{"serial":"LHB-00000001","connected":self.station,"valid":self.station}],
           "stations":[{"serial":"LHB-00000001","pose":ID}],
           "targets":[{"serial":"left","tracker":false,"role":"left","pose":self.raw,
                 "display":self.locked.then_some(visible)}]
        })).unwrap()
    }
}

impl Driver for FakeDriver {
    fn request(&mut self, cmd: &str) -> io::Result<Reply> {
        match cmd {
            "reset" => {
                self.correction = None;
                self.locked = false
            }
            "status" => self.locked = false,
            "manual left" => self.locked = true,
            _ => panic!("unexpected command {cmd}"),
        }
        Ok(self.reply())
    }
    fn apply(
        &mut self,
        universe: u64,
        pose: Rigid,
        _: Option<(String, Rigid)>,
        _: impl Fn(),
    ) -> io::Result<Reply> {
        assert_eq!(universe, self.universe);
        self.correction = Some(pose);
        Ok(self.reply())
    }
}

fn fixture(c: &Control) -> Recovery<'_> {
    let pid = 0x8000_0000 | request_id();
    {
        let mut state = c.state.lock().unwrap();
        state.permit = Some(Permit::new(pid).unwrap());
        state.sync = sync::SpatialSync::new(Policy::Live(true), true);
        state.manage_anchors = true;
        state.catalog.start();
    }
    Recovery {
        control: c,
        source: Source {
            module: PathBuf::new(),
            config: PathBuf::new(),
            runtime: PathBuf::new(),
            session: PathBuf::new(),
            pid,
        },
        driver: [5; 32],
        openhouse: true,
        epoch: 0,
        mode: Mode::default(),
    }
}

fn pump(worker: &mut Recovery<'_>, d: &mut FakeDriver, n: usize) {
    for _ in 0..n {
        worker.tick(d).unwrap();
    }
}
fn begin(worker: &mut Recovery<'_>, d: &mut FakeDriver) -> u32 {
    let c = worker.control;
    let state = c.status(true);
    assert!(state.can_manual, "{}", state.phase);
    c.manual_calibration(Edit::Start {
        serial: "left".into(),
    })
    .unwrap();
    pump(worker, d, 5);
    assert!(d.locked);
    c.status(true).manual.unwrap().id
}
fn edit(worker: &mut Recovery<'_>, d: &mut FakeDriver, mm: [f64; 3], id: u32) {
    worker
        .control
        .manual_calibration(Edit::Offset { id, offset_mm: mm })
        .unwrap();
    pump(worker, d, 2);
}
fn fit(worker: &mut Recovery<'_>, d: &mut FakeDriver, offset: [f64; 3]) {
    let id = begin(worker, d);
    edit(worker, d, offset, id);
    for p in [
        ID,
        translation(1., 0., 0.),
        translation(0., 1., 0.),
        translation(0., 0., 1.),
    ] {
        d.raw = p;
        worker
            .control
            .manual_calibration(Edit::Sample { id })
            .unwrap();
        pump(worker, d, 1);
    }
    worker
        .control
        .manual_calibration(Edit::Apply { id })
        .unwrap();
    pump(worker, d, 2);
    assert!(worker.control.status(true).manual.is_none() && !d.locked);
}

#[test]
fn floor_change_preserves_committed_calibration_without_spatial_permission() {
    let c = Control::default();
    let mut worker = fixture(&c);
    let mut d = FakeDriver::new();
    pump(&mut worker, &mut d, 1);
    fit(&mut worker, &mut d, [30., -60., 10.]);
    c.floor_update(1, 0.1);
    c.floor_update(1, 0.125);
    pump(&mut worker, &mut d, 2);
    let raised = translation(0.03, 0.065, 0.01);
    assert!(d.correction.unwrap().close(raised));
    c.floor_update(1, 0.125);
    pump(&mut worker, &mut d, 2);
    assert!(c.status(true).current.unwrap().transform.close(raised));
    let id = begin(&mut worker, &mut d);
    edit(&mut worker, &mut d, [100., 0., 0.], id);
    c.floor_update(1, 0.);
    pump(&mut worker, &mut d, 3);
    assert!(!d.locked && d.correction.unwrap().close(translation(0.03, -0.06, 0.01)));
    c.floor_update(2, 0.);
    pump(&mut worker, &mut d, 2);
    assert!(d.correction.is_none() && !c.state.lock().unwrap().pinned);
}

#[test]
fn external_takeover_releases_preview_and_pin_and_waits_for_verified_recovery() {
    let c = Control::default();
    let mut worker = fixture(&c);
    let mut d = FakeDriver::new();
    let r = snapshot(1);
    let key = r.visible[0].0;
    let mut profile = entry(key);
    let old = translation(0., 2., 0.);
    profile.stations = [(rooms::serial(1), old)].into();
    catalog::install_for_test(&c, &r, profile);
    c.report(r);
    d.verified = false;
    pump(&mut worker, &mut d, 2);
    assert!(d.correction.is_none() && !c.status(true).can_add);
    d.verified = true;
    pump(&mut worker, &mut d, 2);
    assert!(d.correction.unwrap().close(old));
    let id = begin(&mut worker, &mut d);
    edit(&mut worker, &mut d, [100., 0., 0.], id);
    let k = std::f64::consts::FRAC_1_SQRT_2;
    d.outside = Rigid::pose([1., -2., 0., k, 0., 0., k]).unwrap();
    pump(&mut worker, &mut d, 1);
    assert!(!d.locked && d.correction.is_none() && !c.status(true).can_add);
    c.floor_update(1, -0.25);
    pump(&mut worker, &mut d, 3);
    let s = c.status(true);
    assert!(s.external_active && s.manual.is_none() && !s.can_manual);
    assert!(s.current.unwrap().transform.close(d.outside));
    assert!(
        c.manual_calibration(Edit::Start {
            serial: "left".into()
        })
        .is_err()
    );
    d.verified = false;
    pump(&mut worker, &mut d, 2);
    assert!(d.correction.is_none() && !c.status(true).can_add);
    d.outside = ID;
    d.verified = true;
    pump(&mut worker, &mut d, 3);
    assert!(d.correction.is_some() && c.status(true).can_manual);
}

#[test]
fn floor_changes_rebase_visible_anchors_once_without_changing_their_profiles() {
    let c = Control::default();
    let mut worker = fixture(&c);
    let mut d = FakeDriver::new();
    let mut r = snapshot(1);
    let key = r.visible[0].0;
    let mut profile = entry(key);
    let old = translation(0., 2., 0.);
    profile.stations = [(rooms::serial(1), old)].into();
    catalog::install_for_test(&c, &r, profile);
    c.report_at(r.clone(), [0., 1.55, 0.]);
    pump(&mut worker, &mut d, 2);
    c.floor_update(1, 0.125);
    pump(&mut worker, &mut d, 2);
    c.report_at(r.clone(), [0., 1.675, 0.]);
    pump(&mut worker, &mut d, 4);
    assert!(d.correction.unwrap().close(translation(0., 2.125, 0.)));
    assert!(c.status(true).anchors[0].selected);
    assert_eq!(
        c.state.lock().unwrap().catalog.find(key).unwrap().stations[&rooms::serial(1)],
        old
    );
    c.floor_update(2, 0.125);
    c.report_at(r.clone(), [0., 1.675, 0.]); // prior generation arrived late
    pump(&mut worker, &mut d, 2);
    assert!(d.correction.is_none());
    r.generation = 2;
    c.report_at(r, [0., 1.675, 0.]);
    pump(&mut worker, &mut d, 2);
    assert!(d.correction.unwrap().close(translation(0., 2.125, 0.)));
}

#[test]
fn fit_without_permission_or_stations_survives_cancel_and_old_anchors() {
    let c = Control::default();
    let mut worker = fixture(&c);
    let mut d = FakeDriver::new();
    d.station = false;
    pump(&mut worker, &mut d, 1);
    assert_eq!(c.status(true).current.unwrap().source, "identity");
    assert!(!c.status(true).catalog_ready);
    fit(&mut worker, &mut d, [60., -70., 80.]);
    let wanted = translation(0.06, -0.07, 0.08);
    assert!(d.correction.unwrap().close(wanted));
    let s = c.status(true);
    assert!(!s.can_add && s.applied && s.current.unwrap().source == "manual");
    let id = begin(&mut worker, &mut d);
    edit(&mut worker, &mut d, [100., 0., 0.], id);
    assert!(!d.correction.unwrap().close(wanted));
    c.manual_calibration(Edit::End { id }).unwrap();
    pump(&mut worker, &mut d, 2);
    assert!(!d.locked && d.correction.unwrap().close(wanted));
    // Permission granted later. The now visible anchor must not preempt the edit.
    let mut r = snapshot(1);
    let key = r.visible[0].0;
    let mut profile = entry(key);
    profile.stations = [(rooms::serial(1), translation(5., 0., 0.))].into();
    catalog::install_for_test(&c, &r, profile);
    d.station = true;
    c.report(r.clone());
    pump(&mut worker, &mut d, 3);
    assert!(c.status(true).anchors[0].can_update);
    assert!(!c.status(true).anchors[0].selected);
    c.report(snapshot(0));
    pump(&mut worker, &mut d, 2);
    c.report(r.clone());
    pump(&mut worker, &mut d, 2);
    assert!(d.correction.unwrap().close(wanted));
    r.generation += 1;
    r.visible.clear();
    c.report(r);
    pump(&mut worker, &mut d, 2);
    assert!(d.correction.is_none());
}

#[test]
fn manual_fit_and_anchor_writes_keep_the_confirmed_transform_live() {
    let c = Control::default();
    let mut worker = fixture(&c);
    let mut d = FakeDriver::new();
    let mut r = snapshot(0);
    let key = snapshot(1).visible[0].0;
    catalog::install_for_test(&c, &r, entry(key));
    c.report(r.clone());
    pump(&mut worker, &mut d, 1);
    let expected = translation(2., 0.2, 1.5);
    fit(&mut worker, &mut d, [2000., 200., 1500.]);
    assert!(!d.locked);
    let current = c.status(true).current.unwrap();
    assert_eq!(current.source, "manual");
    assert!(!current.external && current.transform.close(expected));
    let proxy = d.correction.unwrap();
    assert!(d.outside.compose(proxy).close(expected));
    c.action(Action::Add, None, None).unwrap();
    pump(&mut worker, &mut d, 1);
    let request = c.take_request().unwrap();
    assert_eq!(&request[..4], b"XAC1");
    r.request = u32::from_be_bytes(request[4..].try_into().unwrap());
    r.result = 2;
    r.created = key.anchor;
    r.visible.push((key, translation(1., 0., 0.)));
    r.state = 1;
    c.report(r.clone());
    pump(&mut worker, &mut d, 1);
    for revision in [1u32, 2] {
        if revision == 2 {
            c.action(Action::Update, Some(&key.target()), None).unwrap();
            pump(&mut worker, &mut d, 1);
        }
        let packet = c.take_request().unwrap();
        assert_eq!(&packet[..4], b"XAW1");
        let bytes = [&packet[4..8], &1u32.to_be_bytes(), &revision.to_be_bytes()].concat();
        c.ack(Ack::read(&mut bytes.as_slice()).unwrap());
        pump(&mut worker, &mut d, 2);
        let state = c.state.lock().unwrap();
        let stored = state.catalog.find(key).unwrap();
        assert!(
            r.visible[0]
                .1
                .compose(stored.stations[&rooms::serial(1)])
                .close(expected)
        );
        assert_eq!(d.correction, Some(proxy));
        assert_eq!(state.status.current.unwrap().source, "manual");
    }
    c.action(Action::Add, None, None).unwrap();
    pump(&mut worker, &mut d, 1);
    c.action(Action::Cancel, None, None).unwrap();
    pump(&mut worker, &mut d, 2);
    assert_eq!(d.correction, Some(proxy));
    assert!(c.take_request().is_none());
    c.switch(false);
    pump(&mut worker, &mut d, 1);
    assert!(d.correction.is_none() && c.status(false).current.is_none());
}

#[test]
fn external_anchor_creation_and_update_use_current_verified_total_once() {
    let c = Control::default();
    let mut worker = fixture(&c);
    let mut d = FakeDriver::new();
    let mut r = snapshot(0);
    let key = snapshot(1).visible[0].0;
    catalog::install_for_test(&c, &r, entry(key));
    c.report(r.clone());
    d.outside = translation(-1., 0., 0.);
    pump(&mut worker, &mut d, 2);
    c.action(Action::Add, None, None).unwrap();
    pump(&mut worker, &mut d, 1);
    let request = c.take_request().unwrap();
    r.request = u32::from_be_bytes(request[4..].try_into().unwrap());
    r.result = 2;
    r.created = key.anchor;
    r.visible.push((key, translation(1., 0., 0.)));
    r.state = 1;
    c.report(r.clone());
    d.verified = false;
    pump(&mut worker, &mut d, 1);
    assert!(c.take_request().is_none());
    d.verified = true;
    for revision in [1u32, 2] {
        d.outside = Rigid::pose([revision as f64, 0.2, 1.5, 0., 0.6, 0., 0.8]).unwrap();
        if revision == 2 {
            c.action(Action::Update, Some(&key.target()), None).unwrap();
        }
        pump(&mut worker, &mut d, 1);
        let packet = c.take_request().unwrap();
        assert_eq!(&packet[..4], b"XAW1");
        let bytes = [&packet[4..8], &1u32.to_be_bytes(), &revision.to_be_bytes()].concat();
        c.ack(Ack::read(&mut bytes.as_slice()).unwrap());
        pump(&mut worker, &mut d, 2);
        let state = c.state.lock().unwrap();
        let stored = state.catalog.find(key).unwrap();
        assert!(
            r.visible[0]
                .1
                .compose(stored.stations[&rooms::serial(1)])
                .close(d.outside)
        );
        assert!(d.correction.is_none() && !state.status.applied);
        assert_eq!(state.status.current.unwrap().source, "external");
    }
}

#[test]
fn restored_anchor_gives_way_to_manual_fit_not_to_a_registry_fallback() {
    let c = Control::default();
    let mut worker = fixture(&c);
    let mut d = FakeDriver::new();
    let r = snapshot(1);
    let key = r.visible[0].0;
    let mut profile = entry(key);
    let old = translation(0., 2., 0.);
    profile.stations = [(rooms::serial(1), old)].into();
    catalog::install_for_test(&c, &r, profile);
    c.report(r.clone());
    pump(&mut worker, &mut d, 2);
    assert!(d.correction.unwrap().close(old) && c.status(true).anchors[0].selected);
    fit(&mut worker, &mut d, [0., 50., 0.]);
    pump(&mut worker, &mut d, 3);
    assert!(d.correction.unwrap().close(translation(0., 2.05, 0.)));
    assert!(!c.status(true).anchors[0].selected);
    assert!(c.status(true).anchors[0].can_update);
    // Controller power cycling revokes the driver's lease. Returning in
    // the same room must not replace the user's edit with the old anchor.
    d.correction = None;
    d.universe = 0;
    pump(&mut worker, &mut d, 2);
    assert!(d.correction.is_none());
    d.universe = 42;
    pump(&mut worker, &mut d, 2);
    assert!(d.correction.unwrap().close(translation(0., 2.05, 0.)));
    assert_eq!(c.status(true).current.unwrap().source, "manual");
    d.correction = None;
    d.universe = 71;
    pump(&mut worker, &mut d, 1);
    assert!(d.correction.is_none() && !c.state.lock().unwrap().pinned);
}
