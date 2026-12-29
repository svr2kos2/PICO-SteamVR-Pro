//! A survey lives only for one PICO LOCAL space and Lighthouse room. The UI
//! can adjust a translation, but only a fresh driver poll supplies a point.
use super::*;
use fit::point;

type Position = [f64; 3];
const CHANGED: &str = "校准状态已变化，请刷新后重试。";
const MAX_POINTS: usize = 128;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Change {
    Start {
        serial: String,
        #[serde(default)]
        saved: bool,
    },
    Offset {
        id: u32,
        offset_mm: Position,
    },
    Center {
        id: u32,
    },
    Sample {
        id: u32,
    },
    Remove {
        id: u32,
        index: usize,
    },
    Apply {
        id: u32,
    },
    Adjust {
        id: u32,
    },
    Save {
        id: u32,
        target: Option<String>,
    },
    End {
        id: u32,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Target {
    pub serial: String,
    tracker: bool,
    role: String,
    #[serde(skip_serializing)]
    pose: Option<Rigid>,
    #[serde(skip_serializing)]
    display: Option<Rigid>,
    #[serde(skip_deserializing)]
    pub valid: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Start {
    universe: u64,
    origin: u64,
    base: Rigid,
}

#[derive(Clone, Serialize)]
struct Point {
    source_m: Position,
    target_m: Position,
    #[serde(skip_serializing_if = "Option::is_none")]
    error_mm: Option<f64>,
}
#[derive(Clone, Serialize)]
struct Fit {
    transform: Rigid,
    rms_mm: f64,
    max_mm: f64,
}

#[derive(Clone, Copy)]
enum Pending {
    Center,
    Sample,
    Save(Option<Key>),
}

#[derive(Clone, Serialize)]
pub(super) struct Calibration {
    id: u32,
    pub serial: String,
    offset_mm: Position,
    ready: bool,
    fitted: bool,
    pub external: bool,
    saved: bool,
    pub measuring: bool,
    points: Vec<Point>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fit: Option<Fit>,
    message: String,
    #[serde(skip)]
    start: Start,
    #[serde(skip)]
    measurement: coarse::Measurement,
    #[serde(skip)]
    outside: Rigid,
    #[serde(skip)]
    pending: Option<(Pending, Instant)>,
}

impl Status {
    pub(super) fn describe_targets(&mut self, reply: &Reply, space: &Space) {
        self.targets = reply.targets.clone();
        for t in &mut self.targets {
            t.valid = reply.head.is_some_and(Rigid::valid) && t.pose.is_some_and(Rigid::valid);
            t.pose = None;
            t.display = None;
        }
        let base = if reply.applied {
            let Some(m) = reply.effective.filter(|m| m.valid()) else {
                return;
            };
            m
        } else {
            rooms::ID
        };
        if space.universe > 1 && self.targets.iter().any(|t| t.valid) {
            self.manual_start = Some(Start {
                universe: space.universe,
                origin: space.origin,
                base,
            });
        }
    }
}

impl State {
    pub(super) fn describe_manual(&self, s: &mut Status) {
        let available = s.enabled
            && s.catalog_ready
            && self.accepts(self.epoch)
            && self.deleting.is_none()
            && !self.preview_pending()
            && !self.disconnected;
        s.can_manual &= available;
        if !available {
            s.targets.clear();
            return;
        }
        let Some(m) = &self.manual else { return };
        s.can_manual = false;
        s.can_pause = false;
        s.can_resume = false;
        s.applied = false;
        s.selected = None;
        s.can_add = m.fitted && m.ready && s.valid_stations > 0;
        if s.phase != "manual" {
            s.set("manual", "正在准备手动校准。");
        }
        s.manual = Some(m.clone());
    }
}

impl Control {
    pub fn manual_calibration(&self, change: Change) -> Result<(), String> {
        // A saved static file is a requested starting transform, never proof
        // that a SteamVR driver is (or is not) applying that transform.
        let profile = if matches!(change, Change::Start { saved: true, .. }) {
            Some(space_cal::read_saved().ok_or("未找到匹配的 Space Calibrator 静态档案，请检查参考设备和缩放设置，或选择当前对齐。")?)
        } else {
            None
        };
        let mut s = self.state.lock().unwrap();
        if s.disconnected
            || !s.catalog.ready()
            || s.deleting.is_some()
            || s.preview_pending()
            || !s.accepts(s.epoch)
        {
            return Err(CHANGED.into());
        }
        if let Change::Start { serial, saved } = change {
            let mut start = s.status.manual_start.ok_or(CHANGED)?;
            if let Some(base) = profile {
                start.base = base;
            }
            if s.manual.is_some()
                || !s.status.can_manual
                || serial.is_empty()
                || !serial.bytes().all(|v| v.is_ascii_graphic())
                || !s
                    .status
                    .targets
                    .iter()
                    .any(|t| t.serial == serial && t.valid)
            {
                return Err("请重新选择一台已定位的 Lighthouse 设备。".into());
            }
            s.manual = Some(Calibration {
                id: request_id(),
                serial,
                start,
                offset_mm: [0.; 3],
                ready: false,
                fitted: false,
                measuring: true,
                saved,
                external: false,
                outside: rooms::ID,
                measurement: coarse::Measurement::default(),
                points: vec![],
                fit: None,
                pending: None,
                message: String::new(),
            });
            s.status.can_manual = false;
            s.delete_error = None;
            return Ok(());
        }
        let m = s.manual.as_ref().ok_or(CHANGED)?;
        if let Change::End { id } = change {
            if id != m.id {
                return Err(CHANGED.into());
            }
            // Drop the permit immediately. Recovery will restart in the
            // previous automatic/paused mode on its next epoch.
            s.invalidate();
            s.status
                .set("waiting", "已结束手动校准，正在恢复之前的对齐模式。");
            return Ok(());
        }
        if m.measuring {
            return Err("请先放稳设备，等待读取当前粗校。".into());
        }
        if m.pending.is_some() {
            return Err("正在读取设备位姿，请稍候。".into());
        }
        let key = if let Change::Save {
            target: Some(target),
            ..
        } = &change
        {
            Some(
                s.current()
                    .and_then(|r| r.visible.iter().find(|(key, _)| key.target() == *target))
                    .map(|(key, _)| *key)
                    .ok_or("该锚点尚未定位。")?,
            )
        } else {
            None
        };
        let can_save = s.status.valid_stations > 0;
        let m = s.manual.as_mut().unwrap();
        match change {
            Change::Offset { id, offset_mm } if id == m.id && !m.fitted => m.offset(offset_mm)?,
            Change::Center { id } if id == m.id && !m.fitted && m.ready => {
                m.request(Pending::Center)
            }
            Change::Sample { id } if id == m.id && !m.fitted && m.ready => {
                if m.points.len() >= MAX_POINTS {
                    return Err("已达到 128 个采样点上限。".into());
                }
                m.request(Pending::Sample);
            }
            Change::Remove { id, index } if id == m.id && !m.fitted && index < m.points.len() => {
                m.points.remove(index);
                m.solve();
            }
            Change::Apply { id } if id == m.id && m.ready && !m.fitted && m.fit.is_some() => {
                m.fitted = true;
                m.ready = false;
            }
            Change::Adjust { id } if id == m.id && m.fitted => {
                m.fitted = false;
                m.ready = false;
            }
            Change::Save { id, .. } if id == m.id && m.fitted && m.ready && can_save => {
                m.request(Pending::Save(key))
            }
            _ => return Err(CHANGED.into()),
        }
        Ok(())
    }
}

pub(super) enum Step {
    Wait,
    Apply {
        desired: Rigid,
        command: Rigid,
    },
    Save {
        key: Option<Key>,
        effective: Rigid,
        external: bool,
    },
}

impl Calibration {
    pub fn lost_anchor(&mut self) {
        self.message = "锚点已失去定位，未保存校准。请等待重新定位后重试。".into();
    }
    fn request(&mut self, op: Pending) {
        self.pending = Some((op, Instant::now()));
        self.ready = false;
    }
    fn offset(&mut self, mm: Position) -> Result<(), &'static str> {
        if !mm.iter().all(|v| v.abs() <= 50_000.) {
            return Err("每轴偏移应在 ±50000 mm 以内。");
        }
        self.offset_mm = mm;
        self.ready = false;
        Ok(())
    }
    fn desired(&self) -> Rigid {
        // The external driver acts after our proxy. User edits are in PICO
        // axes, so remove the live external transform only at dispatch.
        let total = if self.fitted {
            self.fit.as_ref().unwrap().transform
        } else {
            let mut m = self.start.base;
            for i in 0..3 {
                m.0[4 * i + 3] += self.offset_mm[i] * 0.001;
            }
            m
        };
        self.outside.inverse().compose(total)
    }
    fn solve(&mut self) {
        self.fit = None;
        let pairs = self
            .points
            .iter_mut()
            .map(|p| {
                p.error_mm = None;
                (p.source_m, p.target_m)
            })
            .collect::<Vec<_>>();
        let transform = match point_fit::solve(&pairs) {
            Ok(m) => m,
            Err(e) => {
                self.message = e.into();
                return;
            }
        };
        let (mut sum, mut max_mm) = (0., 0_f64);
        for p in &mut self.points {
            let predicted = point(transform, p.source_m);
            let mm = 1000.
                * (0..3)
                    .map(|i| (predicted[i] - p.target_m[i]).powi(2))
                    .sum::<f64>()
                    .sqrt();
            p.error_mm = Some(mm);
            sum += mm * mm;
            max_mm = max_mm.max(mm);
        }
        self.fit = Some(Fit {
            transform,
            rms_mm: (sum / pairs.len() as f64).sqrt(),
            max_mm,
        });
        self.message.clear();
    }

    // A button press is consumed at most once, on the first poll started
    // after it. Never let a failed sample fire later when tracking resumes.
    pub fn step(
        &mut self,
        reply: &Reply,
        space: &Space,
        last: Option<Rigid>,
        polled: Instant,
    ) -> Result<Step, &'static str> {
        if space.universe != self.start.universe
            || (space.origin != 0 && self.start.origin != 0 && space.origin != self.start.origin)
        {
            return Err("Lighthouse 房间或原点已改变，已结束手动校准。");
        }
        if self.start.origin == 0 {
            self.start.origin = space.origin;
        }
        let target = reply
            .targets
            .iter()
            .find(|t| t.serial == self.serial)
            .ok_or("采样设备已断开，已结束手动校准。")?;
        self.ready = false;
        let request = match self.pending {
            Some((_, time)) if time > polled => return Ok(Step::Wait),
            _ => self.pending.take(),
        };
        let effective = reply.effective.filter(|m| m.valid() && reply.applied);
        let poses = target
            .pose
            .filter(|p| p.valid())
            .zip(reply.head.filter(|p| p.valid()));
        let Some(((raw, head), display)) = poses
            .zip(target.display.filter(|p| p.valid()))
            .filter(|_| polled.elapsed() <= MAX_AGE)
        else {
            self.measurement = coarse::Measurement::default();
            if request.is_some() {
                self.message = "暂时无法核对 SteamVR 位姿，本次操作未执行。".into();
            }
            return Ok(Step::Wait);
        };
        if self.measuring {
            let current = if reply.applied {
                let Some(m) = effective else {
                    self.measurement = coarse::Measurement::default();
                    return Ok(Step::Wait);
                };
                m
            } else {
                rooms::ID
            };
            let Some(outside) = self.measurement.observe(current.compose(raw), display) else {
                return Ok(Step::Wait);
            };
            self.outside = outside;
            self.external = outside != rooms::ID;
            // A live external calibration already maps Lighthouse to PICO.
            // Do not stack the previously active anchor on top of it.
            if !self.saved {
                self.start.base = if self.external { outside } else { current };
            }
            self.measuring = false;
        }
        let desired = self.desired();
        // The proxy can level an OpenHouse room during a survey. Map raw
        // positions back into the starting frame and carry the same trim
        // exactly once when changing the requested transform.
        let trim = match (last, effective) {
            (None, _) => rooms::ID,
            (Some(previous), Some(now)) if space.openhouse => previous.inverse().compose(now),
            (Some(previous), Some(now)) if previous.close(now) => rooms::ID,
            _ => {
                if request.is_some() {
                    self.message = "驱动未确认当前偏移，本次操作未执行。".into();
                }
                return Ok(Step::Wait);
            }
        };
        let rebind = space
            .level_reference()
            .is_some_and(|(id, _)| reply.level_serial.as_ref() != Some(&id));
        if last != Some(desired) || rebind {
            if request.is_some() {
                self.message = "正在重新确认调平参考，本次操作未执行，请重试。".into();
            }
            return Ok(Step::Apply {
                desired,
                command: desired.compose(trim),
            });
        }
        let total = self.outside.compose(effective.unwrap());
        let (distance, angle) = total.compose(raw).distance(display);
        const MISMATCH: &str =
            "画面与预期偏移不一致。请放稳设备，保持外部粗校不变。若已切换外部偏移，请重新开始。";
        if distance > 0.005 || angle > 0.4 {
            self.message = MISMATCH.into();
            return Ok(Step::Wait);
        }
        if self.message == MISMATCH {
            self.message.clear();
        }
        self.ready = true;
        let Some((op, time)) = request else {
            return Ok(Step::Wait);
        };
        if time.elapsed() > MAX_AGE {
            self.message = "设备响应超时，本次操作未执行。".into();
            return Ok(Step::Wait);
        }
        let source_m = point(trim, point(raw, [0.; 3]));
        match op {
            Pending::Center => {
                let front = point(head, [0., 0., -0.5]);
                let start = point(self.start.base, source_m);
                let mm = std::array::from_fn(|i| (front[i] - start[i]) * 1000.);
                if let Err(e) = self.offset(mm) {
                    self.message = e.into();
                } else {
                    return Ok(Step::Apply {
                        desired: self.desired(),
                        command: self.desired().compose(trim),
                    });
                }
            }
            Pending::Sample => {
                // Read the actual confirmed model position. Estimation noise
                // in an external rotation must not become a calibrated tilt.
                let target_m = point(display, [0.; 3]);
                self.points.push(Point {
                    source_m,
                    target_m,
                    error_mm: None,
                });
                self.solve();
            }
            Pending::Save(key) => {
                if space.live_count() > 0 {
                    self.ready = false;
                    return Ok(Step::Save {
                        key,
                        effective: total,
                        external: self.external,
                    });
                }
                self.message = "基站位姿已失效，未保存校准。".into();
            }
        }
        Ok(Step::Wait)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{entry, snapshot};
    use super::*;
    use rooms::ID;

    fn at([x, y, z]: Position) -> Rigid {
        Rigid::pose([x, y, z, 0., 0., 0., 1.]).unwrap()
    }
    fn create(base: Rigid) -> (Control, u32, Space, Reply) {
        let control = Control::default();
        let r = snapshot(1);
        catalog::install_for_test(&control, &r, entry(r.visible[0].0));
        control.report(r);
        let mut room = Space::from_driver(42, [2; 32], &[]).unwrap();
        room.reported.insert(rooms::serial(1), ID);
        let reply: Reply = serde_json::from_value(serde_json::json!({
            "ok":true, "applied":true,"effective":base, "head":ID, "universe":42,
            "targets":[
                {"serial":"other","role":"left","tracker":false,"pose":at([4.;3])},
                {"serial":"tracker","role":"","tracker":true,"pose":ID,"display":base},
                {"serial":"lost","role":"right","tracker":false}
            ]
        }))
        .unwrap();
        {
            let mut state = control.state.lock().unwrap();
            state.status.describe_targets(&reply, &room);
            state.status.valid_stations = 1;
            state.status.can_manual = true;
        }
        let public = serde_json::to_value(control.status(true)).unwrap();
        assert!(public["targets"][0].get("pose").is_none());
        assert!(public["targets"][1].get("display").is_none());
        assert!(
            control
                .manual_calibration(Change::Start {
                    serial: "lost".into(),
                    saved: false
                })
                .is_err()
        );
        control
            .manual_calibration(Change::Start {
                serial: "tracker".into(),
                saved: false,
            })
            .unwrap();
        let id = control.status(true).manual.unwrap().id;
        (control, id, room, reply)
    }

    fn survey(base: Rigid) -> (Control, u32, Space, Reply) {
        let (c, id, room, reply) = create(base);
        for _ in 0..4 {
            poll(&c, &room, &reply, None);
        }
        let m = c.status(true).manual.unwrap();
        assert!(!m.measuring && !m.external);
        (c, id, room, reply)
    }

    fn poll(control: &Control, room: &Space, reply: &Reply, last: Option<Rigid>) -> Step {
        let mut state = control.state.lock().unwrap();
        state
            .manual
            .as_mut()
            .unwrap()
            .step(reply, room, last, Instant::now())
            .unwrap()
    }

    #[test]
    fn fine_tuning_leaves_live_coarse_in_place_and_persists_the_whole_fit() {
        // A four-metre coarse correction with a quarter turn. Our old
        // anchor must not be applied along with the external calibration.
        let previous = at([3., 0., 0.]);
        let coarse = Rigid([0., 0., 1., 4., 0., 1., 0., 0.5, -1., 0., 0., -1.]);
        let (c, id, room, mut r) = create(previous);
        r.targets[1].display = Some(coarse.compose(previous));
        assert!(c.manual_calibration(Change::Sample { id }).is_err());
        for _ in 0..3 {
            assert!(matches!(poll(&c, &room, &r, None), Step::Wait));
        }
        let Step::Apply {
            mut desired,
            command,
        } = poll(&c, &room, &r, None)
        else {
            panic!()
        };
        assert!(command.close(ID));
        let m = c.status(true).manual.unwrap();
        assert!(m.external && !m.measuring && m.offset_mm == [0.; 3]);
        let a = 0.005_f64;
        let fine = Rigid::pose([0.008, 0., 0.002, a.sin(), 0., 0., a.cos()]).unwrap();
        let actual = fine.compose(coarse);
        for p in [[1., 0., 1.], [-1., 0., 1.], [0., 1., -1.], [0., 0., 1.]] {
            let raw = at(p);
            r.targets[1].pose = Some(raw);
            r.effective = Some(desired);
            r.targets[1].display = Some(coarse.compose(desired).compose(raw));
            let goal = point(actual, p);
            let start = point(coarse, p);
            let offset_mm = std::array::from_fn(|i| 1000. * (goal[i] - start[i]));
            assert!(offset_mm.iter().all(|x| x.abs() < 50.));
            c.manual_calibration(Change::Offset { id, offset_mm })
                .unwrap();
            let Step::Apply { command, .. } = poll(&c, &room, &r, Some(desired)) else {
                panic!()
            };
            desired = command;
            r.effective = Some(command);
            let observed = coarse.compose(command).compose(raw);
            assert!(observed.distance(at(goal)).0 < 1e-9);
            r.targets[1].display = Some(observed);
            poll(&c, &room, &r, Some(desired));
            c.manual_calibration(Change::Sample { id }).unwrap();
            poll(&c, &room, &r, Some(desired));
        }
        let result = c.status(true).manual.unwrap().fit.unwrap();
        assert!(result.transform.close(actual));
        c.manual_calibration(Change::Apply { id }).unwrap();
        let Step::Apply { command, .. } = poll(&c, &room, &r, Some(desired)) else {
            panic!()
        };
        assert!(coarse.compose(command).close(actual));
        r.effective = Some(command);
        let raw = r.targets[1].pose.unwrap();
        r.targets[1].display = Some(actual.compose(raw));
        poll(&c, &room, &r, Some(command));
        c.manual_calibration(Change::Save { id, target: None })
            .unwrap();
        // External calibration vanishes between click and save.
        r.targets[1].display = Some(command.compose(raw));
        assert!(matches!(poll(&c, &room, &r, Some(command)), Step::Wait));
        assert!(!c.status(true).can_add);
        r.targets[1].display = Some(actual.compose(raw));
        poll(&c, &room, &r, Some(command));
        c.manual_calibration(Change::Save { id, target: None })
            .unwrap();
        let Step::Save {
            effective,
            external: true,
            ..
        } = poll(&c, &room, &r, Some(command))
        else {
            panic!()
        };
        assert!(effective.close(actual));
    }

    #[test]
    fn saved_profile_is_a_total_transform_whether_live_or_inactive() {
        let saved = Rigid::pose([3., 0., -1., 0., 0.6, 0., 0.8]).unwrap();
        for outside in [ID, saved, at([4., 0., 0.])] {
            let (c, _, room, mut r) = create(ID);
            {
                let mut s = c.state.lock().unwrap();
                let m = s.manual.as_mut().unwrap();
                m.saved = true;
                m.start.base = saved;
            }
            r.applied = false;
            r.effective = None;
            r.targets[1].display = Some(outside);
            for _ in 0..3 {
                poll(&c, &room, &r, None);
            }
            let Step::Apply { command, .. } = poll(&c, &room, &r, None) else {
                panic!()
            };
            assert!(outside.compose(command).close(saved));
        }
    }

    #[test]
    fn visual_pairs_fit_preview_and_explicit_save_in_a_levelled_room() {
        let base = Rigid::pose([0.4, -0.2, 1., 0., 0.6, 0., 0.8]).unwrap();
        let actual = Rigid::pose([1., 2., 3., 0.2, -0.4, 0.8, 0.4]).unwrap();
        let (c, id, mut room, mut reply) = survey(base);
        room.openhouse = true;
        let mut last = None;
        let sites = [[1., 2., 1.], [-1., 1., 1.], [0., 0., 1.], [-2., 0., 3.]];
        for (i, p) in sites.into_iter().enumerate() {
            let t = i as f64 * 0.003;
            let level = Rigid::pose([0., 0., 0., t.sin(), 0., 0., t.cos()]).unwrap();
            reply.targets[1].pose = Some(level.inverse().compose(at(p)));
            if let Some(previous) = last {
                reply.effective = Some(Rigid::compose(previous, level));
            }
            let goal = point(actual, p);
            let initial = point(base, p);
            let offset_mm = std::array::from_fn(|j| 1000. * (goal[j] - initial[j]));
            c.manual_calibration(Change::Offset { id, offset_mm })
                .unwrap();
            assert!(c.manual_calibration(Change::Sample { id }).is_err());
            let Step::Apply { desired, command } = poll(&c, &room, &reply, last) else {
                panic!()
            };
            assert!(command.close(desired.compose(level)));
            last = Some(desired);
            reply.effective = Some(command);
            reply.targets[1].display = Some(command.compose(reply.targets[1].pose.unwrap()));
            poll(&c, &room, &reply, last);
            assert_eq!(c.status(true).manual.unwrap().points.len(), i);
            c.manual_calibration(Change::Sample { id }).unwrap();
            assert!(c.manual_calibration(Change::Sample { id }).is_err());
            poll(&c, &room, &reply, last);
            let m = c.status(true).manual.unwrap();
            assert_eq!(m.points.len(), i + 1);
            assert_eq!(m.fit.is_some(), i >= 2);
            assert!(!m.fitted && !c.status(true).can_add);
        }
        let m = c.status(true).manual.unwrap();
        let result = m.fit.unwrap();
        assert!(result.transform.close(actual) && result.max_mm < 1e-8);
        let key = snapshot(1).visible[0].0;
        let save = || Change::Save {
            id,
            target: Some(key.target()),
        };
        assert!(c.manual_calibration(save()).is_err());
        assert!(c.action(Action::Add, None, None).is_err());
        c.manual_calibration(Change::Apply { id }).unwrap();
        let Step::Apply { desired, command } = poll(&c, &room, &reply, last) else {
            panic!()
        };
        assert!(desired.close(actual) && !c.status(true).can_add);
        assert!(c.take_request().is_none());
        reply.effective = Some(command);
        reply.targets[1].display = Some(command.compose(reply.targets[1].pose.unwrap()));
        poll(&c, &room, &reply, Some(desired));
        assert!(c.status(true).can_add);
        c.manual_calibration(save()).unwrap();
        let Step::Save {
            key: Some(target),
            effective,
            external: false,
        } = poll(&c, &room, &reply, Some(desired))
        else {
            panic!()
        };
        assert_eq!(target, key);
        assert_eq!(effective, command);
        let profile = Profile::capture(key, String::new(), [0.; 3], &room, effective);
        let recovered =
            fit::solve(ID, profile.center_m, &profile.stations, &room.reported).unwrap();
        assert!(recovered.delta.close(command));
        c.manual_calibration(Change::Adjust { id }).unwrap();
        c.manual_calibration(Change::Remove { id, index: 1 })
            .unwrap();
        c.manual_calibration(Change::Remove { id, index: 1 })
            .unwrap();
        let m = c.status(true).manual.unwrap();
        assert!(m.fit.is_none() && m.points.iter().all(|p| p.error_mm.is_none()));
    }

    #[test]
    fn samples_require_a_new_valid_poll_with_ack_and_reference() {
        let (c, id, mut room, mut reply) = survey(ID);
        assert!(
            c.manual_calibration(Change::Offset {
                id,
                offset_mm: [f64::NAN; 3]
            })
            .is_err()
        );
        assert!(c.manual_calibration(Change::Sample { id: id + 1 }).is_err());
        poll(&c, &room, &reply, Some(ID));
        let before = Instant::now() - Duration::from_millis(1);
        c.manual_calibration(Change::Sample { id }).unwrap();
        c.state
            .lock()
            .unwrap()
            .manual
            .as_mut()
            .unwrap()
            .step(&reply, &room, Some(ID), before)
            .unwrap();
        assert!(c.status(true).manual.unwrap().points.is_empty());
        reply.targets[1].pose = None;
        poll(&c, &room, &reply, Some(ID));
        reply.targets[1].pose = Some(ID);
        poll(&c, &room, &reply, Some(ID));
        c.manual_calibration(Change::Sample { id }).unwrap();
        reply.effective = None;
        poll(&c, &room, &reply, Some(ID));
        assert!(!c.status(true).manual.unwrap().ready);
        reply.effective = Some(ID);
        poll(&c, &room, &reply, Some(ID));
        assert!(c.status(true).manual.unwrap().points.is_empty());
        c.manual_calibration(Change::Center { id }).unwrap();
        let Step::Apply { command, .. } = poll(&c, &room, &reply, Some(ID)) else {
            panic!()
        };
        assert!(command.close(at([0., 0., -0.5])));
        room.openhouse = true;
        room.origin = 1;
        reply.effective = Some(command);
        reply.targets[1].display = Some(command);
        assert!(matches!(
            poll(&c, &room, &reply, Some(command)),
            Step::Apply { .. }
        ));
        reply.level_serial = Some(rooms::serial(1));
        poll(&c, &room, &reply, Some(command));
        c.manual_calibration(Change::Sample { id }).unwrap();
        poll(&c, &room, &reply, Some(command));
        assert_eq!(c.status(true).manual.unwrap().points.len(), 1);
        room.origin = 2;
        assert!(
            c.state
                .lock()
                .unwrap()
                .manual
                .as_mut()
                .unwrap()
                .step(&reply, &room, Some(command), Instant::now())
                .is_err()
        );
        c.report(snapshot(0));
        assert!(c.status(true).manual.is_some());
        c.report(Report {
            generation: 2,
            ..snapshot(1)
        });
        assert!(c.status(true).manual.is_none());
        assert!(c.manual_calibration(Change::Sample { id }).is_err());
        assert!(c.take_request().is_none());
    }

    #[test]
    fn end_discards_unconfirmed_operations_without_writing_an_anchor() {
        let (c, id, room, reply) = survey(ID);
        poll(&c, &room, &reply, Some(ID));
        c.manual_calibration(Change::Sample { id }).unwrap();
        c.manual_calibration(Change::End { id }).unwrap();
        assert!(c.status(true).manual.is_none());
        assert!(c.take_request().is_none());
    }
}
