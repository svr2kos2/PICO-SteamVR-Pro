//! Resolve names once when configuration changes, never in the frame loop.
use super::{Entry, Kind, Loaded, MAX_OUTPUTS, Signal};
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
        ("brightness", "串流亮度", Trigger),
        ("mic_mute", "切换麦克风静音", Button),
        ("opacity_up", "透视不透明度 +10%", Button),
        ("opacity_down", "透视不透明度 −10%", Button),
        ("volume_up", "串流音量 +10%", Button),
        ("volume_down", "串流音量 −10%", Button),
        ("brightness_up", "串流亮度 +10%", Button),
        ("brightness_down", "串流亮度 −10%", Button),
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

fn component(id: &str, key: &str, kind: Kind, device: u32) -> Component {
    // Built-ins retain recognisable paths. Imported names never become JSON
    // paths directly, and remain stable across reordering and reinstallation.
    let (name, flag) = match (id, key) {
        ("psvrp.index", "pinch") => ("psvrp_pinch".into(), 1),
        ("psvrp.index", "strength") => ("psvrp_strength".into(), 0),
        ("psvrp.index", "left_pinch") => ("psvrp_left_pinch".into(), 1),
        ("psvrp.index", "left_strength") => ("psvrp_left_strength".into(), 0),
        ("psvrp.middle", "pinch") => ("psvrp_scroll_lock".into(), 2),
        ("psvrp.middle", "movement") => ("psvrp_move".into(), 0),
        ("psvrp.middle", "left_pinch") => ("psvrp_left_scroll_lock".into(), 2),
        ("psvrp.middle", "left_movement") => ("psvrp_left_move".into(), 0),
        ("psvrp.swipes", "down") => ("psvrp_swipe_down".into(), 0),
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
            for (key, targets) in &e.bindings {
                let (j, o) = m
                    .manifest
                    .outputs
                    .iter()
                    .enumerate()
                    .find(|(_, o)| o.id == *key)
                    .ok_or("找不到指定的模块输出。")?;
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
                        .find(|d| d.id == *id && d.kinds.contains(&o.kind))
                        .ok_or("目标不可用或输入类型不匹配。")?;
                    match d.target {
                        Target::Device(device) => {
                            if g.sources.len() >= MAX_ROUTES {
                                return Err("SteamVR 最多支持 96 个输入源。".into());
                            }
                            g.sources.push(Source {
                                component: component(&e.id, key, o.kind, device),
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
        self.slots = active
            .iter()
            .map(|s| self.sources.iter().position(|x| x.component == s.component))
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
            ports[dst][k] = signals[j];
        }
    }
    pub fn route(&self, values: &[[Signal; MAX_OUTPUTS]]) -> Frame {
        let mut f = Frame::default();
        for (s, slot) in self.slots.iter().enumerate() {
            if let Some(j) = *slot {
                let (m, o) = self.origins[j];
                f.signals[s] = values[m][o];
            }
        }
        for &(m, o, c) in &self.controls {
            let s = values[m][o];
            if s.active {
                if c >= 5 {
                    f.steps[c - 5] = true;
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
    pub signals: [Signal; MAX_ROUTES],
    pub controls: [Option<f32>; 5],
    pub steps: [bool; 6],
}
impl Default for Frame {
    fn default() -> Self {
        Self {
            signals: [Signal::default(); MAX_ROUTES],
            controls: [None; 5],
            steps: [false; 6],
        }
    }
}

/// Keep button edges and the latest slider value even when video is slower
/// than hand tracking. The video writer only holds this lock for a snapshot.
pub struct Controls {
    mask: u32,
    values: [f32; 5],
    held: [bool; 5],
    initialized: bool,
    steps: [bool; 6],
}
impl Default for Controls {
    fn default() -> Self {
        Self {
            mask: 0,
            values: [0., 1., 1., 1., 0.],
            held: [false; 5],
            initialized: false,
            steps: [false; 6],
        }
    }
}
impl Controls {
    // A fresh hand sample must not synthesize a button edge after waking.
    // Keep the volume and mute toggle in sync with the resuming headset.
    pub(super) fn suspend(&mut self) {
        let [_, _, volume, _, mute] = self.values;
        *self = Self::default();
        self.values[2] = volume;
        self.values[4] = mute;
    }

    pub(super) fn update(&mut self, frame: [Option<f32>; 5], steps: [bool; 6]) {
        // Discrete adjustments act on the leading edge only. Simultaneous
        // opposite steps cancel and an active absolute input takes priority.
        if self.initialized {
            for (n, pair) in steps.as_chunks::<2>().0.iter().enumerate() {
                let channel = n + 1;
                let up = pair[0] && !self.steps[2 * n];
                let down = pair[1] && !self.steps[2 * n + 1];
                if up != down && frame[channel].is_none() {
                    let delta = if up { 0.1 } else { -0.1 };
                    self.values[channel] = (self.values[channel] + delta).clamp(0., 1.);
                    self.mask |= 1 << channel;
                }
            }
        }
        self.steps = steps;
        for (i, s) in frame.into_iter().enumerate() {
            if let Some(value) = s {
                if i == 0 || i == 4 {
                    if self.initialized && !self.held[i] {
                        self.values[i] = 1. - self.values[i];
                        self.mask |= 1 << i;
                    }
                } else if !self.held[i]
                    || (self.values[i] - value).abs() >= 0.001
                    || (self.values[i] != value && (value == 1. || value == 0.))
                {
                    self.values[i] = value;
                    self.mask |= 1 << i;
                }
            }
            self.held[i] = s.is_some();
        }
        self.initialized = true;
    }
    pub fn take(&mut self) -> Option<[u8; 28]> {
        if self.mask == 0 {
            return None;
        }
        let mut packet = [0; 28];
        packet[..4].copy_from_slice(b"CTL1");
        packet[4..8].copy_from_slice(&std::mem::take(&mut self.mask).to_le_bytes());
        for (dst, v) in packet[8..]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(self.values)
        {
            dst.copy_from_slice(&v.to_le_bytes());
        }
        Some(packet)
    }
}
