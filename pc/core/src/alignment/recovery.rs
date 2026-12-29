use super::*;

struct Pending {
    id: u32,
    deadline: Instant,
    space: Space,
    calibration: Calibration,
}
struct Calibration {
    delta: Rigid,
    source: CalibrationSource,
}
#[derive(PartialEq, Debug)]
enum CalibrationSource {
    Active,
    Profile,
    Origin,
    Manual,
    ManualWithExternal,
}
impl Calibration {
    // Only called for an explicit add/update. Recovery never consults the
    // registry, and a running PSVRP correction always takes precedence.
    fn preferred(active: Option<Rigid>, read: impl FnOnce() -> Option<Rigid>) -> Option<Self> {
        if let Some(delta) = active {
            return Some(Self {
                delta,
                source: CalibrationSource::Active,
            });
        }
        read().map(|delta| Self {
            delta,
            source: CalibrationSource::Profile,
        })
    }
}
#[derive(Default)]
struct Mode {
    paused: bool,
    pending: Option<Pending>,
    active: Option<Active>,
    manual: Option<Rigid>, // Last acknowledged manual transform before OpenHouse trim.
    note: Option<String>,
}
#[derive(Debug, PartialEq)]
struct Correction {
    fit: Rigid,
    command: Rigid,
    sources: Vec<String>,
}

struct Active {
    key: Key,
    initial: Space,
    delta: Rigid, // Full rotation fit, excluding subsequent driver levelling.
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
            thread::park_timeout(Duration::from_millis(if manual { 50 } else { 175 }));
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
        self.control.state.lock().unwrap().accepts(self.epoch)
    }
    fn publish(&self, view: Status) {
        let mut s = self.control.state.lock().unwrap();
        if s.epoch == self.epoch && s.action.is_none() {
            s.status = view;
        }
    }
    fn reset(&mut self, agent: &mut Agent, paused: bool) -> io::Result<()> {
        {
            let mut state = self.control.state.lock().unwrap();
            state.revoke();
            state.creating = None;
            state.outbound = None;
            state.manual = None;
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
    fn tick(&mut self, agent: &mut Agent) -> io::Result<()> {
        let (report, epoch, cmd, manual) = {
            let mut s = self.control.state.lock().unwrap();
            (
                s.current().cloned(),
                s.epoch,
                s.action.take(),
                s.manual.as_ref().map(|m| m.serial.clone()),
            )
        };
        let action = cmd.and_then(|(a, key, e)| {
            (epoch == e || matches!(a, Action::Pause | Action::Cancel)).then_some((a, key))
        });
        let mut s = Status::default();
        if self.epoch != epoch
            || report.is_none()
                && (self.mode.pending.is_some() || self.mode.active.is_some() || manual.is_some())
        {
            let was_active = self.mode.active.is_some();
            let creating = self.mode.pending.is_some();
            self.epoch = epoch;
            self.reset(
                agent,
                self.mode.paused
                    || creating
                    || matches!(action, Some((Action::Pause | Action::Cancel, _))),
            )?;
            if creating {
                self.mode.note = Some("定位参考已变化或操作已取消，未保存新档案。".into());
            }
            if was_active {
                s.set("waiting", "正在重新核对定位。");
                self.publish(s);
                return Ok(());
            }
        }
        if let Some((a @ (Action::Pause | Action::Resume | Action::Cancel), _)) = action {
            self.reset(agent, a != Action::Resume)?;
        }
        let polled = Instant::now();
        let reply = match &manual {
            Some(serial) => agent.request(&format!("manual {serial}"))?,
            None => agent.request("status")?,
        };
        let observed = self.observe(&reply);
        // A verified publisher also identifies older builds. Never switch
        // sources on a lost heartbeat or an individual missing station.
        self.openhouse |= !reply.openhouse_bases.is_empty();
        s.station_source = Some(if self.openhouse {
            "openhouse"
        } else {
            "database"
        });
        stations::describe(&mut s, &reply, observed.as_ref().ok());
        let Some(r) = report.filter(Report::ready) else {
            let unavailable = self
                .control
                .state
                .lock()
                .unwrap()
                .current()
                .is_some_and(|r| r.state == 4);
            s.set(
                "waiting",
                if unavailable {
                    "空间数据不可用，请检查头显权限和系统支持。"
                } else {
                    "等待头显完成空间定位。"
                },
            );
            self.publish(s);
            return Ok(());
        };
        s.devices = reply.devices;
        if !reply.ok || reply.applied != (self.mode.active.is_some() || self.mode.manual.is_some())
        {
            self.reset(agent, self.mode.paused)?;
            self.mode.note = Some(reply.error.clone());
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
                self.reset(agent, self.mode.paused)?;
                s.set("blocked", err.to_string());
                self.publish(s);
                return Ok(());
            }
        };
        if self
            .mode
            .active
            .as_mut()
            .is_some_and(|active| !active.same_room(&space))
        {
            self.reset(agent, false)?;
            s.set("waiting", "Lighthouse 房间或原点已变化，正在重新核对对齐。");
            self.publish(s);
            return Ok(());
        }
        if !self.current() {
            return Ok(());
        }
        s.describe_targets(&reply, &space);
        if let Some(serial) = manual {
            let (step, measuring, external) = {
                let mut state = self.control.state.lock().unwrap();
                let Some(m) = &mut state.manual else {
                    return Ok(());
                };
                let step = m.step(&reply, &space, self.mode.manual, polled);
                (step, m.measuring, m.external)
            };
            if external {
                // Ending a live external survey must not reactivate a
                // previously selected anchor on top of the external offset.
                self.mode.paused = true;
            }
            match step {
                Err(message) => {
                    self.reset(agent, self.mode.paused)?;
                    s.set("blocked", message);
                }
                Ok(manual::Step::Apply { desired, command }) => {
                    if !self.send_correction(agent, &space, command)? {
                        return Ok(());
                    }
                    self.mode.active = None;
                    self.mode.manual = Some(desired);
                    s.set("manual", "已发送临时偏移，正在确认设备位姿。");
                }
                Ok(manual::Step::Wait) => {
                    let valid = s.targets.iter().any(|t| t.serial == serial && t.valid);
                    s.set(
                        "manual",
                        if !valid {
                            "请保持头显和所选设备可追踪，融合手柄须切换到实体手柄。"
                        } else if measuring {
                            "正在读取 SteamVR 中生效的粗校，请放稳所选设备。"
                        } else if !reply.marker {
                            "暂时无法显示追踪原点标记，请对照 SteamVR 设备模型。"
                        } else {
                            "临时偏移作用于全部 Lighthouse 设备，准星标记所选设备的追踪原点。"
                        },
                    );
                }
                Ok(manual::Step::Save {
                    key,
                    effective,
                    external,
                }) => {
                    // Do not fall through to any automatic or external source.
                    if key.is_none() {
                        self.reset(agent, true)?;
                    }
                    let calibration = Calibration {
                        delta: effective,
                        source: if external {
                            CalibrationSource::ManualWithExternal
                        } else {
                            CalibrationSource::Manual
                        },
                    };
                    return self.store(agent, s, space, &r, key, calibration);
                }
            }
            self.publish(s);
            return Ok(());
        }
        let mut leveled = space.clone();
        if let Some(active) = &self.mode.active {
            let trim = active.trim(&reply);
            for pose in leveled.reported.values_mut() {
                *pose = trim.compose(*pose);
            }
        }
        let selected = {
            let state = self.control.state.lock().unwrap();
            let active = self.mode.active.as_ref().map(|a| (a.key, a.delta));
            selection::compare(|k| state.catalog.find(k), &r, &leveled, &mut s, active)
        };
        s.applied = reply.applied;
        s.selected = selected.candidate.map(|c| c.0);
        if self.mode.active.is_some() && selected.candidate.is_none() {
            self.reset(agent, false)?;
            s.applied = false;
        }
        if self.mode.pending.is_some() {
            return self.finish_create(agent, s, &space, &r);
        }
        if let Some((Action::Add | Action::Update, key)) = action {
            let effective = self.mode.active.as_ref().map(|active| {
                reply
                    .effective
                    .filter(|m| m.valid())
                    .unwrap_or(active.delta)
            });
            return self.begin(agent, s, space, &r, key, effective);
        }
        s.can_add = space.live_count() > 0;
        s.can_manual = s.manual_start.is_some();
        s.can_pause = !self.mode.paused;
        s.can_resume = self.mode.paused;
        if self.mode.paused {
            s.set(
                "paused",
                self.mode
                    .note
                    .as_deref()
                    .unwrap_or("已暂停自动对齐，可重新校准并更新锚点。"),
            );
        } else if space.universe <= 1 && !s.checks.is_empty() {
            s.set("waiting", "已定位锚点，正在等待 Lighthouse 设备确认房间。");
        } else if let Some((key, delta)) = selected.candidate {
            if reply.devices == 0 {
                s.set(
                    "waiting",
                    "已匹配锚点，等待 Lighthouse 设备上线后核对房间并应用对齐。",
                );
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
        } else if !s.checks.is_empty() {
            s.set(
                "waiting",
                "没有可用于对齐的共同基站，请查看锚点下方的基站信息。",
            );
        } else if !s.can_add {
            s.set("waiting", "请等待至少一台基站上报有效位姿，再添加锚点。");
        } else {
            s.set("ready", "可添加新锚点，或为已定位的锚点绑定外部校准。");
        }
        self.publish(s);
        Ok(())
    }
    fn begin(
        &mut self,
        agent: &mut Agent,
        mut s: Status,
        mut space: Space,
        r: &Report,
        key: Option<Key>,
        effective: Option<Rigid>,
    ) -> io::Result<()> {
        if space.live_count() == 0 {
            s.set("waiting", "未收到有效基站位姿，未创建或改写锚点。");
            self.publish(s);
            return Ok(());
        }
        let calibration =
            if let Some(value) = Calibration::preferred(effective, space_cal::read_saved) {
                value
            } else {
                s.can_cancel = true;
                s.set(
                    "measuring",
                    "未找到匹配的静态档案，正在读取 Lighthouse 临时原点。请保持外部校准工具运行。",
                );
                self.publish(s.clone());
                if !self.current() {
                    return Ok(());
                }
                let mut result = agent.origin(|| self.current())?;
                // The first device may identify the room while the virtual origin
                // is being measured. Repeat against the resolved map once, never
                // cross two known universes or accept a changed calibration.
                if result.ok
                    && !result.applied
                    && self.current()
                    && let Ok(now) = self.observe(&result)
                    && space.newly_resolved(&now)
                {
                    let first = result.delta;
                    space = now;
                    result = agent.origin(|| self.current())?;
                    if result.ok
                        && !first
                            .zip(result.delta)
                            .is_some_and(|(a, b)| a.valid() && a.close(b))
                    {
                        result.ok = false;
                        result.error = "两次读取的校准不同，请保持静态偏移后重试。".into();
                    }
                }
                if !self.current() {
                    return Ok(());
                }
                let valid = result.ok
                    && !result.applied
                    && self.observe(&result).is_ok_and(|now| space.still(&now));
                let Some(delta) = result.delta.filter(|d| valid && d.valid()) else {
                    let message = if result.error.is_empty() {
                        "基站或定位参考已改变，请重新读取。".into()
                    } else {
                        result.error
                    };
                    self.reset(agent, true)?;
                    self.mode.note = Some(message);
                    return Ok(());
                };
                Calibration {
                    delta,
                    source: CalibrationSource::Origin,
                }
            };
        self.store(agent, s, space, r, key, calibration)
    }
    fn store(
        &mut self,
        agent: &mut Agent,
        mut s: Status,
        space: Space,
        r: &Report,
        key: Option<Key>,
        calibration: Calibration,
    ) -> io::Result<()> {
        if let Some(key) = key {
            return self.save(agent, space, r, key, calibration, false);
        }
        let id = request_id();
        let mut state = self.control.state.lock().unwrap();
        if !state.accepts(self.epoch) {
            return Ok(());
        }
        state.outbound = Some(id);
        state.creating = Some(id);
        self.mode.pending = Some(Pending {
            id,
            deadline: Instant::now() + Duration::from_secs(25),
            space,
            calibration,
        });
        s.set("creating", "正在头显上创建并定位锚点，请保持空间追踪。");
        s.can_cancel = true;
        state.status = s;
        Ok(())
    }
    fn finish_create(
        &mut self,
        agent: &mut Agent,
        mut s: Status,
        space: &Space,
        r: &Report,
    ) -> io::Result<()> {
        let pending = self.mode.pending.as_ref().unwrap();
        // The captured poses and calibration are already paired. Station
        // learning while OpenXR persists the anchor cannot invalidate them.
        if !pending.space.same_driver(space)
            || !pending.space.same_frame(space)
            || Instant::now() > pending.deadline
            || r.request == pending.id && r.result == 3
        {
            self.reset(agent, true)?;
            self.mode.note = Some(
                "头显创建或定位失败、超时或房间已变化。未保存档案，可重新绑定已创建的锚点。".into(),
            );
        } else if r.request == pending.id
            && r.result == 2
            && r.visible.iter().any(|(k, _)| k.anchor == r.created)
        {
            let key = Key {
                headset: r.headset,
                anchor: r.created,
            };
            let pending = self.mode.pending.take().unwrap();
            return self.save(agent, pending.space, r, key, pending.calibration, true);
        } else {
            s.set("creating", "正在等待头显保存锚点并完成稳定定位。");
            s.can_cancel = true;
            self.publish(s);
        }
        Ok(())
    }
    fn save(
        &mut self,
        agent: &mut Agent,
        space: Space,
        r: &Report,
        key: Key,
        calibration: Calibration,
        new: bool,
    ) -> io::Result<()> {
        let mut guard = self.control.state.lock().unwrap();
        if !guard.accepts(self.epoch) {
            return Ok(());
        }
        // A survey survives changes to unrelated anchors. Re-read the
        // destination under the write lock before consuming the survey.
        let anchor = if matches!(
            calibration.source,
            CalibrationSource::Manual | CalibrationSource::ManualWithExternal
        ) && !new
        {
            guard.current().and_then(|now| now.get(key))
        } else {
            r.get(key)
        };
        let Some(anchor) = anchor else {
            if let Some(m) = &mut guard.manual {
                m.lost_anchor();
            }
            return Ok(());
        };
        let old = guard.catalog.find(key);
        let note = if old.is_some() && (new || self.mode.active.is_some()) {
            "不能用当前对齐覆盖已有锚点，请暂停后重新校准。"
        } else if space.live_count() == 0 {
            "驱动尚未提供有效基站位姿，未写入档案。"
        } else {
            let anchor_from_pico = anchor.inverse();
            let center_m = guard
                .head_m
                .map(|position| fit::point(anchor_from_pico, position))
                .unwrap_or(rooms::CREATION_CENTER);
            let name = guard
                .catalog
                .entry(key)
                .map(|e| e.name().to_string())
                .unwrap_or_default();
            let profile = Profile::capture(
                key,
                name,
                center_m,
                &space,
                anchor_from_pico.compose(calibration.delta),
            );
            if guard
                .catalog
                .queue(key, Metadata::calibration(profile))
                .is_err()
            {
                "写入锚点档案失败，已保留原档案。"
            } else if self.mode.active.is_some() {
                guard.creating = None;
                return Ok(());
            } else if calibration.source == CalibrationSource::ManualWithExternal {
                "已保存包含外部粗校的完整拟合结果。请先撤销外部偏移，再点「恢复自动对齐」，避免重复应用。"
            } else if calibration.source == CalibrationSource::Manual {
                "已保存手动校准。点「恢复自动对齐」即可按锚点恢复。"
            } else if calibration.source == CalibrationSource::Profile {
                "已从 Space Calibrator 静态档案保存对齐。确认外部偏移未生效后，可恢复自动对齐。"
            } else {
                "已保存对齐。请先在外部工具中撤销偏移，再恢复自动对齐。"
            }
        };
        drop(guard);
        self.reset(agent, true)?;
        self.mode.note = Some(note.into());
        Ok(())
    }
    fn send_correction(
        &mut self,
        agent: &mut Agent,
        space: &Space,
        command: Rigid,
    ) -> io::Result<bool> {
        {
            let state = self.control.state.lock().unwrap();
            if !state.accepts(self.epoch) {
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
            if !state.accepts(self.epoch) {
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
        agent: &mut Agent,
        key: Key,
        space: Space,
        correction: Correction,
    ) -> io::Result<()> {
        if !self.send_correction(agent, &space, correction.command)? {
            return Ok(());
        }
        self.mode = Mode {
            active: Some(Active {
                key,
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
            key,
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
            key,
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

    #[test]
    fn active_then_profile_then_virtual_origin() {
        let mut current = rooms::ID;
        current.0[3] = 1.;
        let using = Calibration::preferred(Some(current), || {
            panic!("must not read registry during takeover")
        })
        .unwrap();
        assert_eq!(using.delta, current);
        assert_eq!(using.source, CalibrationSource::Active);
        let saved = Calibration::preferred(None, || Some(current)).unwrap();
        assert_eq!(saved.source, CalibrationSource::Profile);
        assert_eq!(saved.delta, current);
        assert!(Calibration::preferred(None, || None).is_none());
    }
}
