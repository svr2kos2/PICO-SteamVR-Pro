use super::*;
#[cfg(test)]
mod lifecycle_tests;
use agent::Driver;

struct Pending {
    id: u32,
    deadline: Instant,
    space: Space,
    external: bool,
}

// All local sources share one driver correction. An external transform
// is observed separately and never enters this lease.
#[derive(Clone, Copy)]
enum Basis {
    Anchor(Key),
    Manual,
}
impl Basis {
    fn key(self) -> Option<Key> {
        match self {
            Self::Anchor(key) => Some(key),
            Self::Manual => None,
        }
    }
    fn current(self, effective: Rigid) -> Current {
        Current {
            source: match self {
                Self::Anchor(_) => "anchor",
                Self::Manual => "manual",
            },
            transform: effective,
            external: false,
        }
    }
}

#[derive(Default)]
struct Mode {
    paused: bool,
    pending: Option<Pending>,
    active: Option<Active>,
    preview: Option<Preview>,
    note: Option<String>,
}
struct Preview {
    desired: Rigid,
    // Effective proxy correction before the first preview. The underlying
    // committed transform remains unchanged throughout the survey.
    before: Rigid,
}
#[derive(Debug, PartialEq)]
struct Correction {
    fit: Rigid,
    command: Rigid,
    sources: Vec<String>,
}

struct Active {
    basis: Basis,
    initial: Space,
    delta: Rigid, // Anchor fit before levelling, or latest confirmed local correction.
    sources: Vec<String>,
    pending_fit: Option<(Vec<String>, Rigid)>,
}
impl Active {
    fn same_room(&mut self, space: &Space) -> bool {
        if !self.initial.same_driver(space) || self.initial.universe != space.universe {
            return false;
        }
        // The room publisher can identify the origin after the first
        // shared station is live. Learning its name doesn't move the room.
        if space.openhouse && self.initial.origin == 0 {
            self.initial.origin = space.origin;
        }
        self.initial.same_frame(space)
    }

    // Remove only the anchor fit, leaving all accumulated level
    // compensation. Fit all observations in that level frame. On publication
    // pair the correction with the new raw reference exactly once.
    fn trim(&self, reply: &Reply) -> Rigid {
        if self.initial.openhouse
            && let Some(effective) = reply.effective.filter(|m| m.valid())
        {
            return self.delta.inverse().compose(effective);
        }
        rooms::ID
    }

    fn update(
        &mut self,
        delta: Rigid,
        sources: &[String],
        space: &Space,
        reply: &Reply,
    ) -> Option<Correction> {
        let effective = reply.effective.filter(|m| m.valid())?;
        let missing_level = space
            .level_reference()
            .is_some_and(|(id, _)| reply.level_serial.as_ref() != Some(&id));
        let added = sources.iter().any(|id| !self.sources.contains(id));
        let (metres, angle) = self.delta.distance(delta);
        // Keep a good joint fit on transient loss. Accept a new station
        // set or a changed solution only after two consistent observations.
        if !sources.is_empty()
            && (added || sources == self.sources && (metres > 0.010 || angle > 0.3))
        {
            let stable = self.pending_fit.as_ref().is_some_and(|(ids, old)| {
                let (distance, turn) = old.distance(delta);
                ids == sources && distance <= 0.010 && turn <= 0.3
            });
            if stable {
                return Some(Correction {
                    fit: delta,
                    command: delta.compose(self.trim(reply)),
                    sources: sources.to_vec(),
                });
            }
            self.pending_fit = Some((sources.to_vec(), delta));
            return None;
        }
        self.pending_fit = None;
        missing_level.then(|| Correction {
            fit: self.delta,
            command: effective,
            sources: self.sources.clone(),
        })
    }
}
struct Recovery<'a> {
    control: &'a Control,
    source: Source,
    driver: [u8; 32],
    openhouse: bool,
    epoch: u64,
    mode: Mode,
}

pub(super) fn worker(control: &Control, stop: &AtomicBool, source: Source) -> io::Result<()> {
    let permit = Permit::new(source.pid)?;
    control.state.lock().unwrap().permit = Some(permit);
    let dll = fs::read(
        source
            .runtime
            .join(r"drivers\lighthouse\bin\win64\driver_lighthouse.dll"),
    )?;
    let driver = rooms::hash(&dll);
    let openhouse = stations::is_openhouse(&dll);
    drop(dll);
    let mut session = Recovery {
        control,
        source,
        driver,
        openhouse,
        epoch: 0,
        mode: Mode::default(),
    };
    let mut child = None;
    while !stop.load(Ordering::Acquire) {
        control.poll_deletion();
        control.poll_catalog();
        let result = (|| {
            if child.is_none() {
                child = Some(Agent::open(&session.source)?);
            }
            session.tick(child.as_mut().unwrap())
        })();
        if let Err(e) = result {
            eprintln!("Alignment agent: {e}");
            control.state.lock().unwrap().invalidate();
            child = None;
            session.mode = Mode {
                paused: session.mode.paused || e.kind() == io::ErrorKind::Interrupted,
                ..Default::default()
            };

            let mut state = control.state.lock().unwrap();
            if matches!(
                state.action.take(),
                Some((Action::Pause | Action::Cancel, _, _))
            ) {
                session.mode.paused = true;
            }
            state.status = Status {
                ..Default::default()
            };
            state
                .status
                .set("waiting", "等待 SteamVR 定位代理，未改动设备位姿。");
            drop(state);
            thread::park_timeout(Duration::from_secs(1));
        } else {
            let manual = control.state.lock().unwrap().manual.is_some();
            thread::park_timeout(Duration::from_millis(if manual { 50 } else { 100 }));
        }
    }
    Ok(())
}

impl Recovery<'_> {
    fn observe(&self, r: &Reply) -> io::Result<Space> {
        if self.openhouse {
            let mut room = r.private_room(self.driver)?;
            // The room publisher can be busy for a poll. Preserve the
            // identity only, never its last reported position or validity.
            if room.origin == 0
                && let Some(active) = &self.mode.active
                && active.initial.universe == room.universe
            {
                room.origin = active.initial.origin;
            }
            return Ok(room);
        }
        Space::observe(
            &self.source.config,
            r.universe,
            self.driver,
            &r.live_stations(),
        )
    }
    fn current(&self) -> bool {
        self.control.state.lock().unwrap().can_drive(self.epoch)
    }
    fn publish(&self, view: Status) {
        let mut s = self.control.state.lock().unwrap();
        if s.epoch == self.epoch && s.action.is_none() && s.pending_y == 0. {
            s.status = view;
        }
    }
    fn reset(&mut self, agent: &mut impl Driver, paused: bool) -> io::Result<()> {
        {
            let mut state = self.control.state.lock().unwrap();
            state.revoke();
            state.creating = None;
            state.outbound = None;
            state.manual = None;
            state.pinned = false;
            state.status.current = None;
            state.status.applied = false;
            state.status.selected = None;
            state.status.can_add = false;
            state.status.can_cancel = false;
            state.status.can_manual = false;
        }
        self.mode = Mode {
            paused,
            ..Default::default()
        };
        if !agent.request("reset")?.ok {
            return Err(io::Error::other("reset failed"));
        }
        Ok(())
    }
    fn tick(&mut self, agent: &mut impl Driver) -> io::Result<()> {
        let (report, epoch, cmd, manual, enabled, dy) = {
            let mut state = self.control.state.lock().unwrap();
            let epoch = state.epoch;
            let cmd = if state.pending_y == 0. {
                state.action.take()
            } else {
                None
            };
            (
                state
                    .current()
                    .filter(|r| r.ready() && state.accepts(epoch))
                    .cloned(),
                epoch,
                cmd,
                state.manual.as_ref().map(|m| m.serial.clone()),
                state.live(epoch),
                std::mem::take(&mut state.pending_y),
            )
        };
        let action = cmd.and_then(|(a, key, e)| (e == epoch).then_some((a, key)));
        let mut s = Status::default();
        if self.epoch != epoch {
            self.epoch = epoch;
            self.reset(agent, false)?;
        }
        if let Some((a @ (Action::Pause | Action::Resume), _)) = action {
            self.reset(agent, a == Action::Pause)?;
        }
        let lift = if dy != 0. {
            self.mode.active.as_mut().map(|active| {
                let mut shift = rooms::ID;
                shift.0[7] = dy;
                active.delta = shift.compose(active.delta);
                active.pending_fit = None;
                if let Some(preview) = &mut self.mode.preview {
                    preview.before = shift.compose(preview.before);
                }
                shift
            })
        } else {
            None
        };
        if matches!(action, Some((Action::Cancel, _)))
            || report.is_none() && self.mode.pending.is_some()
        {
            self.cancel_create();
        }
        // A lost anchor can invalidate an anchor-based correction, never
        // an independent manual correction or an in-progress edit.
        if report.is_none()
            && manual.is_none()
            && self
                .mode
                .active
                .as_ref()
                .is_some_and(|a| a.basis.key().is_some())
        {
            self.reset(agent, false)?;
        }
        let polled = Instant::now();
        let reply = match &manual {
            Some(serial) => agent.request(&format!("manual {serial}"))?,
            None => agent.request("status")?,
        };
        let observed = self.observe(&reply);
        self.openhouse |= !reply.openhouse_bases.is_empty();
        s.station_source = Some(if self.openhouse {
            "openhouse"
        } else {
            "database"
        });
        stations::describe(&mut s, &reply, observed.as_ref().ok());
        s.external_active = reply.external;
        if !enabled || !self.control.state.lock().unwrap().live(epoch) {
            self.publish(s);
            return Ok(());
        }
        s.devices = reply.devices;
        let total = reply.total.filter(|m| m.valid());
        // Never expose E*A as a usable snapshot while relinquishing A.
        // Reset also cancels any preview, local pin and physical hand lock.
        if reply.external
            && (reply.applied
                || manual.is_some()
                || self.mode.active.is_some()
                || self.mode.preview.is_some())
        {
            self.reset(agent, self.mode.paused)?;
            s.set("external", "正在撤销本地变换，等待 SteamVR 确认。");
            self.publish(s);
            return Ok(());
        }
        if matches!(action, Some((Action::Add | Action::Update, _)))
            && self.control.state.lock().unwrap().status.external_active != reply.external
            || self
                .mode
                .pending
                .as_ref()
                .is_some_and(|p| p.external != reply.external)
        {
            self.cancel_create();
            s.set("error", "校准来源已切换，未保存锚点。");
            self.publish(s);
            return Ok(());
        }
        if !reply.applied
            && let Some(active) = self.mode.active.as_mut()
            && active.basis.key().is_none()
        {
            // A changed device roster ends the native lease. Keep a local
            // commit until a fresh enumeration verifies this very same
            // room and origin. Never resend a preview or select an old anchor.
            {
                let mut state = self.control.state.lock().unwrap();
                state.revoke();
                state.manual = None;
            }
            self.mode.preview = None;
            if self.mode.pending.take().is_some() {
                let mut state = self.control.state.lock().unwrap();
                state.creating = None;
                state.outbound = None;
            }
            if let Ok(room) = &observed
                && room.universe > 1
            {
                if !active.same_room(room) {
                    self.reset(agent, false)?;
                    s.set("waiting", "Lighthouse 房间已变化，正在重新核对。");
                } else if reply.ok
                    && reply.devices > 0
                    && (room.live_count() == 0 || total.is_some())
                {
                    let correction = active.delta;
                    if !self.send_correction(agent, room, correction)? {
                        return Ok(());
                    }
                    s.set("applying", "正在恢复当前变换。");
                } else {
                    s.set("waiting", "等待 Lighthouse 设备重新定位。");
                }
            } else {
                s.set("waiting", "等待确认 Lighthouse 房间。");
            }
            self.publish(s);
            return Ok(());
        }
        if !reply.ok || reply.applied != (self.mode.active.is_some() || self.mode.preview.is_some())
        {
            self.reset(agent, false)?;
            s.set(
                "blocked",
                if reply.error.is_empty() {
                    "定位环境已变化，正在重新核对。".into()
                } else {
                    reply.error
                },
            );
            self.publish(s);
            return Ok(());
        }
        let space = match observed {
            Ok(space) => space,
            Err(err) => {
                self.reset(agent, false)?;
                s.set("blocked", err.to_string());
                self.publish(s);
                return Ok(());
            }
        };
        if self
            .mode
            .active
            .as_mut()
            .is_some_and(|a| !a.same_room(&space))
        {
            self.reset(agent, false)?;
            s.set("waiting", "Lighthouse 房间或原点已变化，正在重新核对对齐。");
            self.publish(s);
            return Ok(());
        }
        s.describe_targets(&reply, &space);
        if let Some(serial) = manual {
            return self.survey(agent, s, &space, &reply, serial, polled);
        }
        if self.mode.preview.is_some() {
            return self.restore_preview(agent, &space, &reply);
        }
        if let Some(shift) = lift.filter(|_| self.mode.active.is_some()) {
            let effective = reply
                .effective
                .filter(|v| v.valid())
                .ok_or_else(|| io::Error::other("地面变化时无法核对当前变换。"))?;
            self.send_correction(agent, &space, shift.compose(effective))?;
            return Ok(());
        }
        // Read back the effective transform exactly once per poll. Every
        // consumer, including a pending anchor capture, uses this value.
        s.current = match &mut self.mode.active {
            Some(active) => {
                s.selected = active.basis.key();
                s.applied = true;
                let Some(effective) = reply.effective.filter(|m| m.valid()) else {
                    s.set("waiting", "等待驱动确认当前变换。");
                    self.publish(s);
                    return Ok(());
                };
                if active.basis.key().is_none() {
                    // No subsequent joint solve for a local edit. Its last
                    // confirmed correction includes OpenHouse levelling.
                    active.delta = effective;
                }
                Some(active.basis.current(effective))
            }
            None => Some(Current {
                source: "identity",
                transform: rooms::ID,
                external: false,
            }),
        };
        if reply.external {
            s.current = total.map(|transform| Current {
                source: "external",
                transform,
                external: true,
            });
        } else if let (Some(current), Some(measured)) = (&mut s.current, total) {
            current.transform = measured;
        }
        s.can_manual = !reply.external
            && s.manual_start.is_some()
            && (space.live_count() == 0 || total.is_some());
        let mut leveled = space.clone();
        if let Some(active) = &self.mode.active {
            let trim = active.trim(&reply);
            for pose in leveled.reported.values_mut() {
                *pose = trim.compose(*pose);
            }
        }
        let selected = if let Some(r) = &report {
            let state = self.control.state.lock().unwrap();
            let active = self
                .mode
                .active
                .as_ref()
                .and_then(|a| a.basis.key().map(|key| (key, a.delta)));
            selection::compare(|k| state.catalog.find(k), r, &leveled, &mut s, active)
        } else {
            selection::Selection::default()
        };

        if let Some(r) = &report {
            if self.mode.pending.is_some() {
                return self.finish_create(s, &space, r, total);
            }
            s.can_add = total.is_some() && space.live_count() > 0;
            if let Some((Action::Add | Action::Update, key)) = action {
                return self.capture(s, space, r, key);
            }
            s.can_pause = !reply.external && !self.mode.paused;
            s.can_resume = !reply.external && self.mode.paused;
        }
        if reply.external {
            s.set(
                "external",
                if total.is_some() {
                    ""
                } else {
                    "正在等待基站回读一致，暂时无法保存锚点。"
                },
            );
        } else if self.mode.active.is_none() && space.live_count() > 0 && total.is_none() {
            s.current = None;
            s.set("waiting", "正在核对 SteamVR 实际变换。");
        } else if let Some(active) = &self.mode.active
            && active.basis.key().is_none()
        {
            // Keep station/anchor diagnostics above, but never let an old
            // saved fit take ownership back from an explicit user edit.
            if space
                .level_reference()
                .is_some_and(|(id, _)| reply.level_serial.as_ref() != Some(&id))
                && !self.send_correction(agent, &space, reply.effective.unwrap())?
            {
                return Ok(());
            }
            s.set("active", "");
        } else if self.mode.active.is_some() && selected.candidate.is_none() {
            self.reset(agent, false)?;
            return Ok(());
        } else if self.mode.paused {
            s.set("paused", "");
        } else if space.universe <= 1 && !s.checks.is_empty() {
            s.set("waiting", "已定位锚点，正在等待 Lighthouse 设备确认房间。");
        } else if let Some((key, delta)) = selected.candidate {
            if reply.devices == 0 {
                s.set("waiting", "已匹配锚点，等待 Lighthouse 设备上线。");
            } else if let Some(active) = &mut self.mode.active {
                if let Some(next) = active.update(delta, &selected.sources, &space, &reply) {
                    return self.activate(agent, key, space, next);
                }
                let n = active.sources.len();
                let mut message = if selected.sources.is_empty() {
                    "已保留当前对齐，暂时没有共同基站上报有效位姿。".to_owned()
                } else if n > 1 {
                    format!("已按 {n} 台基站联合对齐。")
                } else {
                    "已按 1 台基站对齐。".to_owned()
                };
                if reply.level_serial.is_some() {
                    message.push_str("已启用 OpenHouse 调平补偿。");
                }
                if selected.conflict {
                    message.push_str("可见锚点有偏差，当前对齐仍生效。");
                }
                s.set("active", message);
            } else {
                s.can_add = false;
                s.can_manual = false;
                s.set("applying", "正在应用锚点对齐。");
                self.publish(s);
                return self.activate(
                    agent,
                    key,
                    space,
                    Correction {
                        fit: delta,
                        command: delta,
                        sources: selected.sources,
                    },
                );
            }
        } else if report.is_none() {
            s.set("waiting", "可手动校准，等待头显同步锚点。");
        } else {
            s.set("ready", "尚未校准。");
        }
        if let Some(note) = self.mode.note.take() {
            s.set("error", note);
        }
        self.publish(s);
        Ok(())
    }
    fn restore_preview(
        &mut self,
        agent: &mut impl Driver,
        space: &Space,
        reply: &Reply,
    ) -> io::Result<()> {
        if let Some(preview) = self.mode.preview.take() {
            // Cancel: carry the OpenHouse level change through the rollback.
            if self.mode.active.is_some() {
                let Some(now) = reply.effective.filter(|m| m.valid()) else {
                    self.mode.preview = Some(preview);
                    return Ok(());
                };
                let rollback = preview
                    .before
                    .compose(preview.desired.inverse().compose(now));
                self.send_correction(agent, space, rollback)?;
            } else {
                self.reset(agent, false)?;
            }
        }
        Ok(())
    }

    fn same_edit(&self, id: u32) -> bool {
        let s = self.control.state.lock().unwrap();
        s.live(self.epoch) && s.manual.as_ref().is_some_and(|m| m.id == id)
    }

    fn survey(
        &mut self,
        agent: &mut impl Driver,
        mut s: Status,
        space: &Space,
        reply: &Reply,
        serial: String,
        polled: Instant,
    ) -> io::Result<()> {
        let (step, measuring, id) = {
            let mut state = self.control.state.lock().unwrap();
            if state.epoch != self.epoch {
                return Ok(());
            }
            s.current = state.status.current;
            let Some(m) = &mut state.manual else {
                return Ok(());
            };
            let step = m.step(
                reply,
                space,
                self.mode.preview.as_ref().map(|p| p.desired),
                polled,
            );
            (step, m.measuring, m.id)
        };
        match step {
            Err(message) => {
                // Release the selected hand even if the sampling device
                // vanished. A room change invalidates the preview frame.
                self.reset(agent, false)?;
                s.current = None;
                s.set("blocked", message);
            }
            Ok(manual::Step::Apply { desired, command }) => {
                let before = self
                    .mode
                    .preview
                    .as_ref()
                    .map_or_else(|| reply.effective.unwrap_or(rooms::ID), |p| p.before);
                if !self.same_edit(id) || !self.send_correction(agent, space, command)? {
                    return Ok(());
                }
                self.mode.preview = Some(Preview { before, desired });
                if !self.same_edit(id) {
                    let released = agent.request("status")?;
                    return self.restore_preview(agent, space, &released);
                }
                s.set("manual", "正在确认设备位姿。");
            }
            Ok(manual::Step::Wait) => {
                let valid = s.targets.iter().any(|t| t.serial == serial && t.valid);
                s.set(
                    "manual",
                    if !valid {
                        "等待实体设备恢复追踪。"
                    } else if measuring {
                        "请放稳设备。"
                    } else if !reply.marker {
                        "请对照 SteamVR 设备模型。"
                    } else {
                        ""
                    },
                );
            }
            Ok(manual::Step::Commit { effective }) => {
                // Renew the lease and release the controller lock *before*
                // advertising a committed transform or accepting another edit.
                let released = agent.request("status")?;
                if released.external {
                    self.reset(agent, self.mode.paused)?;
                    return Ok(());
                }
                if !released.ok || !released.applied || released.universe != space.universe {
                    return Err(io::Error::other("失去对齐许可，无法确认当前变换。"));
                }
                let mut state = self.control.state.lock().unwrap();
                if !state.live(self.epoch) || !state.manual.as_ref().is_some_and(|m| m.id == id) {
                    drop(state);
                    return self.restore_preview(agent, space, &released);
                }
                let basis = Basis::Manual;
                let proxy = reply
                    .effective
                    .expect("commit requires confirmed correction");
                self.mode = Mode {
                    active: Some(Active {
                        basis,
                        initial: space.clone(),
                        delta: proxy,
                        sources: Vec::new(),
                        pending_fit: None,
                    }),
                    ..Default::default()
                };
                state.manual = None;
                state.pinned = true;
                s.current = Some(Current {
                    transform: effective,
                    ..basis.current(proxy)
                });
                s.applied = true;
                s.can_add = released.total.is_some_and(Rigid::valid) && space.live_count() > 0;
                s.can_manual = s.manual_start.is_some();
                s.set("active", "");
                state.status = s;
                return Ok(());
            }
        }
        self.publish(s);
        Ok(())
    }

    fn cancel_create(&mut self) {
        self.mode.pending = None;
        let mut state = self.control.state.lock().unwrap();
        state.creating = None;
        state.outbound = None;
        state.status.can_cancel = false;
    }

    fn capture(
        &mut self,
        mut s: Status,
        space: Space,
        r: &Report,
        key: Option<Key>,
    ) -> io::Result<()> {
        let Some(current) = s
            .current
            .filter(|c| s.can_add && c.transform.valid() && space.live_count() > 0)
        else {
            s.set("waiting", "等待驱动确认变换和基站位姿。");
            self.publish(s);
            return Ok(());
        };
        if let Some(key) = key {
            return self.save(space, r, key, current.transform);
        }
        let id = request_id();
        let mut state = self.control.state.lock().unwrap();
        if !state.accepts(self.epoch) || state.manual.is_some() || state.pending_y != 0. {
            return Ok(());
        }
        state.outbound = Some(id);
        state.creating = Some(id);
        self.mode.pending = Some(Pending {
            id,
            deadline: Instant::now() + Duration::from_secs(25),
            space,
            external: current.external,
        });
        s.set("creating", "正在创建锚点。");
        s.can_add = false;
        s.can_cancel = true;
        s.can_manual = false;
        state.status = s;
        Ok(())
    }

    fn finish_create(
        &mut self,
        mut s: Status,
        space: &Space,
        r: &Report,
        total: Option<Rigid>,
    ) -> io::Result<()> {
        let pending = self.mode.pending.as_ref().unwrap();
        // The headset may take several frames to localize. Pair the latest
        // verified transform with the raw bases from that very same poll.
        if !pending.space.same_driver(space)
            || !pending.space.same_frame(space)
            || Instant::now() > pending.deadline
            || r.request == pending.id && r.result == 3
        {
            self.cancel_create();
            s.set("error", "锚点创建失败或房间已变化，未保存。");
        } else if r.request == pending.id
            && r.result == 2
            && r.visible.iter().any(|(k, _)| k.anchor == r.created)
        {
            let key = Key {
                headset: r.headset,
                anchor: r.created,
            };
            if let Some(transform) = total.filter(|_| space.live_count() > 0) {
                self.mode.pending = None;
                return self.save(space.clone(), r, key, transform);
            }
            s.set("creating", "正在等待 SteamVR 确认当前变换。");
            s.can_cancel = true;
        } else {
            s.set("creating", "正在等待头显定位新锚点。");
            s.can_cancel = true;
        }
        s.can_manual = false;
        self.publish(s);
        Ok(())
    }

    fn save(&mut self, space: Space, r: &Report, key: Key, transform: Rigid) -> io::Result<()> {
        let mut state = self.control.state.lock().unwrap();
        state.creating = None;
        state.outbound = None;
        state.status.can_cancel = false;
        if !state.accepts(self.epoch) || state.manual.is_some() || state.pending_y != 0. {
            return Ok(());
        }
        let Some(anchor) = r
            .get(key)
            .filter(|_| state.current().and_then(|now| now.get(key)).is_some())
        else {
            state.status.set("error", "锚点已失去定位，未保存。");
            return Ok(());
        };
        let anchor_from_pico = anchor.inverse();
        let center_m = state
            .head_m
            .map(|position| fit::point(anchor_from_pico, position))
            .unwrap_or(rooms::CREATION_CENTER);
        let name = state
            .catalog
            .entry(key)
            .map(|e| e.name().to_string())
            .unwrap_or_default();
        let profile = Profile::capture(
            key,
            name,
            center_m,
            &space,
            anchor_from_pico.compose(transform),
        );
        if let Err(message) = state.catalog.queue(key, Metadata::calibration(profile)) {
            state.status.set("error", message);
        }
        Ok(())
    }
    fn send_correction(
        &mut self,
        agent: &mut impl Driver,
        space: &Space,
        command: Rigid,
    ) -> io::Result<bool> {
        {
            let state = self.control.state.lock().unwrap();
            if !state.can_drive(self.epoch) {
                return Ok(false);
            }
            state
                .permit
                .as_ref()
                .ok_or_else(|| io::Error::other("no alignment permit"))?
                .allow()?;
        }
        let reply = agent.apply(space.universe, command, space.level_reference(), || {
            // No new packets also means a lost anchor, even if a blocking
            // verification has not yet returned to the regular tick loop.
            let state = self.control.state.lock().unwrap();
            if !state.can_drive(self.epoch) {
                state.revoke();
            }
        })?;
        if !self.current() {
            self.reset(agent, self.mode.paused)?;
            return Ok(false);
        }
        if !reply.ok || !reply.applied || reply.universe != space.universe {
            self.reset(agent, true)?;
            self.mode.note = Some(if reply.error.is_empty() {
                "参考空间已变化，已撤销接管。".into()
            } else {
                reply.error
            });
            return Ok(false);
        }
        Ok(true)
    }
    fn activate(
        &mut self,
        agent: &mut impl Driver,
        key: Key,
        space: Space,
        correction: Correction,
    ) -> io::Result<()> {
        if !self.send_correction(agent, &space, correction.command)? {
            return Ok(());
        }
        self.mode = Mode {
            active: Some(Active {
                basis: Basis::Anchor(key),
                initial: space,
                delta: correction.fit,
                sources: correction.sources,
                pending_fit: None,
            }),
            ..Default::default()
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn layout_warning_does_not_cancel_joint_fit_or_switch_origins() {
        let report = crate::alignment::tests::snapshot(1);
        let key = report.visible[0].0;
        let mut p = crate::alignment::tests::entry(key);
        let a = rooms::serial(1);
        let b = rooms::serial(2);
        let x = |m| Rigid::pose([m, 0., 0., 0., 0., 0., 1.]).unwrap();
        p.center_m = [0.; 3];
        p.stations = [(a.clone(), rooms::ID), (b.clone(), x(4.3))].into();
        let mut room = Space::from_driver(99, [4; 32], &[]).unwrap();
        room.openhouse = true;
        room.reported.insert(a.clone(), x(-4.3));
        let select = |room: &Space, active| {
            let mut status = Status::default();
            let choice = selection::compare(|_| Some(&p), &report, room, &mut status, active);
            (choice, status)
        };
        let (initial, _) = select(&room, None);
        let (_, delta) = initial.candidate.unwrap();
        assert!(delta.close(x(4.3)));
        let mut lease = Active {
            basis: Basis::Anchor(key),
            initial: room.clone(),
            delta,
            sources: initial.sources,
            pending_fit: None,
        };
        let held = Some((key, delta));
        let reply = Reply {
            applied: true,
            effective: Some(delta),
            ..Default::default()
        };
        room.origin = 2;
        assert!(lease.same_room(&room));
        let t = 0.3_f64.to_radians();
        room.reported.insert(
            b.clone(),
            Rigid::pose([0.036, 0., 0., t.sin(), 0., 0., t.cos()]).unwrap(),
        );
        for active in [None, held] {
            let (choice, status) = select(&room, active);
            assert!(!choice.conflict);
            assert!(status.warnings[0].1.contains("36.0 mm / 0.60°"));
            let (_, proposed) = choice.candidate.unwrap();
            // The two centre estimates are -4.300 and -4.264 along X.
            // Invert their mean rotation (0° and +0.6° around that same axis).
            let half = -t / 2.;
            let expected = Rigid::pose([4.282, 0., 0., half.sin(), 0., 0., half.cos()]).unwrap();
            let (metres, degrees) = proposed.distance(expected);
            assert!(metres < 1e-9 && degrees < 1e-9);
            assert_eq!(choice.sources.len(), 2);
            assert_eq!(lease.update(proposed, &choice.sources, &room, &reply), None);
            assert!(
                lease
                    .update(proposed, &choice.sources, &room, &reply)
                    .unwrap()
                    .command
                    .close(proposed)
            );
            lease.pending_fit = None;
        }
        room.reported.clear();
        let (lost, status) = select(&room, held);
        assert_eq!(lost.candidate, held);
        assert!(lost.sources.is_empty() && status.warnings.is_empty());
        assert!(
            status
                .check(key)
                .unwrap()
                .rows
                .iter()
                .all(|r| r.position_mm.is_none())
        );
        assert!(select(&room, None).0.candidate.is_none());
        room.origin = 1;
        assert!(!lease.same_room(&room));
        room.origin = 2;
        room.universe += 1;
        assert!(!lease.same_room(&room));
    }

    #[test]
    fn joint_fit_preserves_proxy_level_exactly_once() {
        let key = Key {
            headset: [3; 16],
            anchor: [4; 16],
        };
        let mut base = Space::from_driver(42, [1; 32], &[]).unwrap();
        base.openhouse = true;
        base.origin = 1;
        let a = rooms::serial(1);
        let b = rooms::serial(2);
        let offset = Rigid::pose([2., 1., 0., 0.2, -0.4, 0.8, 0.4]).unwrap();
        let tilt = Rigid::pose([0., 0., 0., 0.04_f64.sin(), 0., 0., 0.04_f64.cos()]).unwrap();
        base.reported.insert(a.clone(), tilt);
        let mut active = Active {
            basis: Basis::Anchor(key),
            initial: base.clone(),
            delta: offset,
            sources: vec![a.clone()],
            pending_fit: None,
        };
        let reply = Reply {
            level_serial: Some(a.clone()),
            effective: Some(offset.compose(tilt.inverse())),
            ..Default::default()
        };
        assert!(active.trim(&reply).compose(tilt).close(rooms::ID));
        assert_eq!(
            active.update(offset, std::slice::from_ref(&a), &base, &reply),
            None
        );
        let sources = vec![a, b];
        assert_eq!(active.update(offset, &sources, &base, &reply), None);
        let new = active.update(offset, &sources, &base, &reply).unwrap();
        assert!(new.command.compose(tilt).close(offset));
        // Republishing resets the proxy's local reference but must not
        // silently drop the first tilt from the next joint solve.
        active.sources = new.sources;
        active.delta = new.fit;
        active.pending_fit = None;
        let updated = Reply {
            effective: Some(new.command),
            ..reply
        };
        assert!(active.trim(&updated).compose(tilt).close(rooms::ID));
        assert!(active.update(offset, &sources, &base, &updated).is_none());
    }
}
