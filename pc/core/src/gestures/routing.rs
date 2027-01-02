//! Resolve names once when configuration changes, never in the frame loop.
use super::passthrough::{Environment, OverlayDetent, SPAN, Stage};
use super::{Entry, Kind, Loaded, MAX_OUTPUTS, Signal};
use crate::settings::{Dial, Press, Rotation};
use psvrp_channel::input::{Component, MAX_ROUTES};
use ring::digest::{SHA256, digest};
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub component: Component,
    pub label: String,
}

#[derive(Clone, Copy)]
enum Target {
    Device(u32),
    Control(usize),
    Port(usize, usize),
}
#[derive(Serialize)]
pub(super) struct Destination {
    id: String,
    name: String,
    kinds: Vec<Kind>,
    #[serde(skip)]
    target: Target,
}
pub(super) fn destinations(loaded: &[Loaded]) -> Vec<Destination> {
    use Kind::*;
    let mut list = Vec::new();
    for (device, (id, name)) in [("hmd", "头显"), ("left", "左手"), ("right", "右手")]
        .into_iter()
        .enumerate()
    {
        list.push(Destination {
            id: format!("steamvr.{id}"),
            name: format!("SteamVR · {name}"),
            kinds: vec![Button, Trigger, Joystick, Trackpad, Pose],
            target: Target::Device(device as u32),
        });
    }
    for (i, (id, name, kind)) in [
        ("passthrough_toggle", "切换全屏透视", Button),
        ("passthrough_opacity", "透视不透明度", Trigger),
        ("volume", "串流音量", Trigger),
        ("mic_mute", "切换麦克风静音", Button),
        ("opacity_up", "透视不透明度 +10%", Button),
        ("opacity_down", "透视不透明度 −10%", Button),
        ("volume_up", "串流音量 +10%", Button),
        ("volume_down", "串流音量 −10%", Button),
    ]
    .into_iter()
    .enumerate()
    {
        list.push(Destination {
            id: format!("psvrp.{id}"),
            name: format!("PSVRP · {name}"),
            kinds: vec![kind],
            target: Target::Control(i),
        });
    }
    for (i, m) in loaded.iter().enumerate() {
        for (j, p) in m.manifest.inputs.iter().enumerate() {
            list.push(Destination {
                id: format!("module:{}:{}", m.manifest.id, p.id),
                name: format!("{} · {}", m.manifest.name, p.name),
                kinds: vec![p.kind],
                target: Target::Port(i, j),
            });
        }
    }
    list
}

// A composite pinch acts as an ordinary edge for module/control routes.
// Only the native SteamVR hand receives all five components.
pub(super) fn button(mut signal: Signal, kind: Kind) -> Signal {
    if kind == Kind::Pinch {
        signal.active &= signal.values[0] == 1.;
        signal.values[1..].fill(0.);
    }
    signal
}

fn component(id: &str, key: &str, kind: Kind, device: u32) -> Component {
    // Built-ins retain recognisable paths. Imported names never become JSON
    // paths directly, and remain stable across reordering and reinstallation.
    let (name, flag) = match (id, key) {
        ("psvrp.pinch", "index") => ("psvrp_pinch".into(), 1),
        ("psvrp.pinch", "strength") => ("psvrp_strength".into(), 0),
        ("psvrp.pinch", "left_index") => ("psvrp_left_pinch".into(), 1),
        ("psvrp.pinch", "left_strength") => ("psvrp_left_strength".into(), 0),
        ("psvrp.pinch", "middle") => ("psvrp_scroll_lock".into(), 2),
        ("psvrp.pinch", "movement") => ("psvrp_move".into(), 0),
        ("psvrp.pinch", "left_middle") => ("psvrp_left_scroll_lock".into(), 2),
        ("psvrp.pinch", "left_movement") => ("psvrp_left_move".into(), 0),
        ("psvrp.swipes", "down") => ("psvrp_swipe_down".into(), 0),
        ("psvrp.swipes", "right_down") => ("psvrp_right_swipe_down".into(), 0),
        ("psvrp.swipes", "right_up") => ("psvrp_right_swipe_up".into(), 0),
        ("psvrp.swipes", "up") => ("psvrp_swipe_up".into(), 0),
        _ => {
            let hash = digest(&SHA256, format!("{id}:{key}:{}", kind as u32).as_bytes());
            let label = u128::from_be_bytes(hash.as_ref()[..16].try_into().unwrap());
            (format!("psvrp_{label:032x}"), 0)
        }
    };
    // Only the native hand's own Dashboard button may capture its pointer.
    let hand = if key.starts_with("left_") { 1 } else { 2 };
    Component {
        name,
        device,
        kind: kind as u32,
        flags: if device == hand { flag } else { 0 },
    }
}

#[derive(Default)]
pub(super) struct Graph {
    pub order: Vec<usize>,
    pub sources: Vec<Source>,
    pub session: Option<Vec<Source>>,
    pub destinations: Vec<Destination>,
    ports: Vec<Vec<(usize, usize, usize)>>,
    controls: Vec<(usize, usize, usize)>,
    origins: Vec<(usize, usize)>,
    clicks: Vec<(usize, usize)>,
    // Per-hand application buttons remain available when Dashboard routes change.
    pinches: Vec<(usize, usize, usize, u8)>,
    slots: Vec<Option<usize>>,
}
impl Graph {
    pub fn build(entries: &[Entry], loaded: &[Loaded]) -> Result<Self, String> {
        let mut g = Self {
            destinations: destinations(loaded),
            ports: vec![Vec::new(); loaded.len()],
            ..Self::default()
        };
        let mut deps = vec![BTreeSet::new(); loaded.len()];
        let mut taken = BTreeSet::new();
        for (i, (e, m)) in entries.iter().zip(loaded).enumerate() {
            for (j, output) in m.manifest.outputs.iter().enumerate() {
                if output.kind != Kind::Pinch {
                    continue;
                }
                g.clicks.push((i, j));
                let finger = output.id.trim_start_matches("left_");
                let side = usize::from(!output.id.starts_with("left_"));
                if matches!(finger, "index" | "middle") {
                    g.pinches
                        .push((i, j, side, if finger == "index" { 1 } else { 2 }));
                }
                let target = if side == 0 {
                    "steamvr.left"
                } else {
                    "steamvr.right"
                };
                if matches!(finger, "index" | "middle")
                    || e.bindings
                        .get(&output.id)
                        .is_some_and(|dest| dest.iter().any(|d| d == target))
                {
                    let hand = if side == 0 { "left" } else { "right" };
                    let trigger = e
                        .settings
                        .get(&format!("{hand}_{finger}_trigger"))
                        .is_some_and(|v| v == true);
                    g.sources.push(Source {
                        component: Component {
                            name: format!("psvrp_{finger}_pinch"),
                            device: side as u32 + 1,
                            kind: if trigger { 7 } else { 6 },
                            flags: 0,
                        },
                        label: output.name.clone(),
                    });
                    g.origins.push((i, j));
                }
            }
            for (key, targets) in &e.bindings {
                let (j, o) = m
                    .manifest
                    .outputs
                    .iter()
                    .enumerate()
                    .find(|(_, o)| o.id == *key)
                    .ok_or("找不到指定的模块输出。")?;
                let kind = if o.kind == Kind::Pinch {
                    Kind::Button
                } else {
                    o.kind
                };
                if targets.len() > 12 {
                    return Err("每个输出最多连接 12 个目标。".into());
                }
                for (k, id) in targets.iter().enumerate() {
                    if targets[..k].contains(id) {
                        return Err("目标重复。".into());
                    }
                    let d = g
                        .destinations
                        .iter()
                        .find(|d| d.id == *id && d.kinds.contains(&kind))
                        .ok_or("目标不可用或输入类型不匹配。")?;
                    match d.target {
                        Target::Device(device) => {
                            if o.kind == Kind::Pinch
                                && (key.ends_with("ring") || key.ends_with("little"))
                                && device == if key.starts_with("left_") { 1 } else { 2 }
                            {
                                continue;
                            }
                            if g.sources.len() >= MAX_ROUTES {
                                return Err("SteamVR 最多支持 96 个输入源。".into());
                            }
                            g.sources.push(Source {
                                component: component(&e.id, key, kind, device),
                                label: format!("{} · {}", m.manifest.name, o.name),
                            });
                            g.origins.push((i, j));
                        }
                        Target::Port(dst, port) => {
                            if !taken.insert((dst, port)) {
                                return Err("模块输入端口已有来源，请先断开旧连接。".into());
                            }
                            deps[dst].insert(i);
                            g.ports[i].push((j, dst, port));
                        }
                        Target::Control(c) => g.controls.push((i, j, c)),
                    }
                }
            }
        }
        if g.sources.len() > MAX_ROUTES {
            return Err("SteamVR 最多支持 96 个输入源。".into());
        }
        while g.order.len() < deps.len() {
            let Some(i) = (0..deps.len()).find(|i| deps[*i].is_empty() && !g.order.contains(i))
            else {
                return Err("模块之间不能循环连接。".into());
            };
            g.order.push(i);
            for d in &mut deps {
                d.remove(&i);
            }
        }
        g.attach(None);
        Ok(g)
    }
    pub fn attach(&mut self, session: Option<Vec<Source>>) {
        let active = session.as_ref().unwrap_or(&self.sources);
        // Both modes use the same signal. Continue feeding the registered
        // handles until SteamVR picks up the new component type.
        self.slots = active
            .iter()
            .map(|s| {
                self.sources.iter().position(|x| {
                    x.component == s.component
                        || (matches!(s.component.kind, 6 | 7)
                            && matches!(x.component.kind, 6 | 7)
                            && x.component.device == s.component.device
                            && x.component.name == s.component.name)
                })
            })
            .collect();
        self.session = session;
    }
    pub fn restart(&self) -> bool {
        self.session.as_ref().is_some_and(|old| {
            old.len() != self.sources.len() || self.sources.iter().any(|s| !old.contains(s))
        })
    }
    pub fn relay(
        &self,
        i: usize,
        signals: &[Signal; MAX_OUTPUTS],
        ports: &mut [[Signal; MAX_OUTPUTS]],
    ) {
        for &(j, dst, k) in &self.ports[i] {
            ports[dst][k] = self.digital(i, j, signals[j]);
        }
    }
    fn digital(&self, i: usize, j: usize, s: Signal) -> Signal {
        if self.clicks.contains(&(i, j)) {
            button(s, Kind::Pinch)
        } else {
            s
        }
    }
    pub fn route(&self, values: &[[Signal; MAX_OUTPUTS]]) -> Frame {
        let mut f = Frame::default();
        for &(m, o, side, bit) in &self.pinches {
            let s = values[m][o];
            if s.active && s.values[0] == 1. {
                f.pinches[side] |= bit;
            }
        }
        for (s, slot) in self.slots.iter().enumerate() {
            if let Some(j) = *slot {
                let (m, o) = self.origins[j];
                f.signals[s] = if self.sources[j].component.kind == Kind::Button as u32 {
                    self.digital(m, o, values[m][o])
                } else {
                    values[m][o]
                };
            }
        }
        for &(m, o, c) in &self.controls {
            let s = self.digital(m, o, values[m][o]);
            if s.active {
                if c >= f.controls.len() {
                    f.steps[c - f.controls.len()] = true;
                    continue;
                }
                let v = &mut f.controls[c];
                *v = Some(v.unwrap_or(0_f32).max(s.values[0]));
            }
        }
        f
    }
}

pub(super) struct Frame {
    pub pinches: [u8; 2],
    pub signals: [Signal; MAX_ROUTES],
    pub controls: [Option<f32>; 4],
    pub steps: [bool; 4],
}
impl Default for Frame {
    fn default() -> Self {
        Self {
            signals: [Signal::default(); MAX_ROUTES],
            pinches: [0; 2],
            controls: [None; 4],
            steps: [false; 4],
        }
    }
}

/// Keep button edges and the latest slider value even when video is slower
/// than hand tracking. The video writer only holds this lock for a snapshot.
pub struct Controls {
    environment: Environment,
    stage: Stage,
    overlay: OverlayDetent,
    extension: u32,
    mask: u32,
    sent: u32,
    room_visible: Option<bool>,
    room_opacity: Option<f32>,
    values: [f32; 5],
    absolute: [f32; 2],
    held: [bool; 5],
    initialized: bool,
    steps: [bool; 4],
}
impl Default for Controls {
    fn default() -> Self {
        Self {
            // Unfiltered signal graph. The writer applies the device and
            // user policy before every packet, also on a resumed socket.
            environment: Environment {
                enabled: true,
                ..Default::default()
            },
            stage: Stage::Off,
            overlay: OverlayDetent::default(),
            extension: 0,
            mask: 0,
            sent: 0,
            room_visible: None,
            room_opacity: None,
            values: [0., 1., 1., 1., 0.],
            absolute: [0.; 2],
            held: [false; 5],
            initialized: false,
            steps: [false; 4],
        }
    }
}
impl Controls {
    pub fn environment(&mut self, policy: Environment) {
        if self.environment == policy {
            return;
        }
        if !policy.protect_overlay {
            // The overlay bit is already clear. Republish the level so the
            // overview also leaves the extra detent when the option changes.
            if self.room_only() {
                self.mask |= 2;
            }
            self.overlay = OverlayDetent::default();
        }
        if !policy.enabled || !self.environment.enabled {
            // Discard uncommitted edges and travel. Turning a feature on
            // should never replay a gesture made while it was unavailable.
            self.mask &= !3;
            if !policy.enabled && self.sent & 3 != 0 {
                self.mask |= 1;
            }
            self.values[0] = 0.;
            self.values[1] = 1.;
            self.stage = Stage::Off;
        } else if policy.arms != self.environment.arms && self.visible_opacity() > 0. {
            let previous = self.visible_opacity();
            self.values[1] = if policy.arms {
                Stage::position_for_room(previous)
            } else {
                self.stage.update(previous)
            };
            self.values[0] = if self.values[1] > 0. { 1. } else { 0. };
            self.mask |= 3;
            self.stage = Stage::Off;
        } else if policy.segment != self.environment.segment && self.stage != Stage::Off {
            // The APK may confirm changed mask flags while the dial is still.
            // Send the same position again without rebasing the user's travel.
            self.mask |= 3;
        }
        if !policy.extended {
            // Even an extension-clear packet is invalid on an older decoder.
            self.extension = 0;
        }
        self.environment = policy;
    }

    // Before an explicit switch, an opacity-only CTL1 also reveals the room.
    // With neither field sent the headset starts in full VR.
    fn visible_opacity(&self) -> f32 {
        if self.values[0] == 1. || (self.sent | self.mask) & 3 == 2 {
            self.values[1]
        } else {
            0.
        }
    }

    fn toggle(&mut self, channel: usize) {
        if channel == 0 {
            self.overlay = OverlayDetent::default();
        }
        if channel == 0 && self.environment.arms {
            // A turn in the closed detent is still fully virtual. A short
            // press here should open the view, not toggle an invisible axis.
            let mut stage = self.stage;
            stage.update(self.visible_opacity());
            if stage == Stage::Off {
                self.values[0] = 0.;
                stage.update(self.values[1]);
                if stage == Stage::Off {
                    self.values[1] = 1.;
                }
            } else {
                self.values[0] = 1.;
            }
        }
        self.values[channel] = 1. - self.values[channel];
        self.mask |= 1 << channel;
        if channel == 0 && self.values[0] == 1. && self.values[1] == 0. {
            self.values[1] = 1.;
            self.mask |= 2;
        }
    }

    fn at_overlay_detent(&self) -> bool {
        self.environment.protect_overlay && self.visible_opacity() == 1.
    }

    pub fn dial(&mut self, mapping: Dial, turns: i64, pressed: bool) {
        if turns != 0 {
            match mapping.rotation {
                Rotation::Passthrough if !self.environment.enabled => (),
                Rotation::Passthrough => {
                    let old = self.visible_opacity();
                    let previous = self.overlay;
                    let remaining = if self.at_overlay_detent() {
                        self.overlay.turn(turns)
                    } else {
                        turns
                    };
                    let next = (old - remaining as f32 / SPAN as f32).clamp(0., 1.);
                    if next != old || previous.pure != self.overlay.pure {
                        self.values[0] = if next > 0. { 1. } else { 0. };
                        self.values[1] = next;
                        self.mask |= 3;
                    } else if previous != self.overlay {
                        // Refresh the headset label while moving within 100%.
                        self.mask |= 2;
                    }
                }
                Rotation::Volume => {
                    let delta = turns as f32 / SPAN as f32;
                    self.values[2] = (self.values[2] + delta).clamp(0., 1.);
                    self.mask |= 1 << 2;
                }
            }
        }
        if self.environment.enabled && pressed && mapping.press == Press::PassthroughToggle {
            // The switch may still be implicit following an opacity gesture.
            self.values[0] = if self.visible_opacity() > 0. { 1. } else { 0. };
            self.toggle(0);
        }
    }

    // A fresh hand sample must not synthesize a button edge after waking.
    // Keep the volume and mute toggle in sync with the resuming headset.
    pub fn suspend(&mut self) {
        let [_, _, volume, _, mute] = self.values;
        *self = Self::default();
        self.values[2] = volume;
        self.values[4] = mute;
    }

    pub(super) fn update(&mut self, frame: [Option<f32>; 4], steps: [bool; 4]) {
        // Discrete adjustments act on the leading edge only. Simultaneous
        // opposite steps cancel and an active absolute input takes priority.
        if self.initialized {
            for (n, pair) in steps.as_chunks::<2>().0.iter().enumerate() {
                let channel = n + 1;
                let up = pair[0] && !self.steps[2 * n];
                let down = pair[1] && !self.steps[2 * n + 1];
                if up == down || frame[channel].is_some() {
                    continue;
                }
                if channel == 1 {
                    if !self.environment.enabled {
                        continue;
                    }
                    if self.at_overlay_detent() {
                        let was_pure = self.overlay.pure;
                        self.overlay.step(up);
                        if was_pure != up {
                            self.values[0] = 1.;
                            self.mask |= 3;
                        }
                        if up || was_pure {
                            continue;
                        }
                    }
                }
                let delta = if up { 0.1 } else { -0.1 };
                self.values[channel] = (self.values[channel] + delta).clamp(0., 1.);
                self.mask |= 1 << channel;
            }
        }
        self.steps = steps;
        // CTL1 slot 3 is reserved for video gain. Mute stays in slot 4.
        for (i, s) in [0, 1, 2, 4].into_iter().zip(frame) {
            if !self.environment.enabled
                && i == 1
                && let Some(value) = s
            {
                self.absolute[0] = value;
            }
            if let Some(value) = s
                && (i > 1 || self.environment.enabled)
            {
                if i == 0 || i == 4 {
                    if self.initialized && !self.held[i] {
                        self.toggle(i);
                    }
                } else if !self.held[i]
                    || (self.absolute[i - 1] - value).abs() >= 0.001
                    || (self.absolute[i - 1] != value && (value == 1. || value == 0.))
                {
                    // Compare against the last gesture, not a dial-adjusted
                    // output. An unmoving slider must not undo a turn.
                    if i == 1 {
                        self.overlay = OverlayDetent::default();
                    }
                    self.absolute[i - 1] = value;
                    self.values[i] = value;
                    self.mask |= 1 << i;
                }
            }
            self.held[i] = s.is_some();
        }
        self.initialized = true;
    }
    pub fn arm_only(&self) -> bool {
        self.environment.arms && self.stage == Stage::Arms
    }

    pub fn room_only(&self) -> bool {
        self.overlay.pure
    }

    // Mirror VideoMix after the arm-only detent and partial CTL1 updates.
    pub fn room_amount(&self) -> f32 {
        match self.room_visible {
            Some(false) => 0.,
            Some(true) => self.room_opacity.unwrap_or(1.),
            None => self.room_opacity.unwrap_or(0.),
        }
    }

    pub fn passthrough_pct(&self) -> u8 {
        let amount = self.room_amount();
        if amount >= 1. {
            100
        } else if amount > 0. {
            (amount * 100.).round().clamp(1., 99.) as u8
        } else {
            0
        }
    }

    pub fn take(&mut self) -> Option<[u8; 28]> {
        let mut values = self.values;
        let mut mask = self.mask;
        if self.environment.arms && self.environment.enabled && mask & 3 != 0 {
            values[1] = self.stage.update(self.visible_opacity());
            values[0] = match self.stage {
                Stage::Room => 1.,
                Stage::Arms if self.environment.segment => 1.,
                _ => 0.,
            };
            mask |= 3;
        }
        let mut extension = 0;
        if self.environment.enabled {
            if self.environment.segment && self.stage != Stage::Off {
                extension |= 0x40;
            }
            if self.environment.protect_overlay && !self.room_only() {
                extension |= 0x80;
            }
        }
        if extension != self.extension {
            mask |= 0x20 | extension;
            self.extension = extension;
        }
        if mask == 0 {
            return None;
        }
        if mask & 1 != 0 {
            self.room_visible = Some(values[0] == 1.);
        }
        if mask & 2 != 0 {
            self.room_opacity = Some(values[1]);
        }
        let mut packet = [0; 28];
        packet[..4].copy_from_slice(b"CTL1");
        self.sent |= self.mask;
        self.mask = 0;
        packet[4..8].copy_from_slice(&mask.to_le_bytes());
        for (dst, v) in packet[8..].as_chunks_mut::<4>().0.iter_mut().zip(values) {
            dst.copy_from_slice(&v.to_le_bytes());
        }
        Some(packet)
    }
}
