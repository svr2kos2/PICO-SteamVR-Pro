//! Gesture declarations, input graph and SteamVR routing.
//! Only the hand worker executes recognition. Video and audio never wait on it.
mod options;
mod passthrough;
mod routing;
#[cfg(test)]
mod tests;
mod wasm;
pub use passthrough::Environment;
use routing::Graph;
pub use routing::{Controls, Source};
mod worker;
pub use worker::HandWorker;

use crate::settings;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use psvrp_channel::input::Signal;
use psvrp_protocol::{Hands, Pose};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use wasm::Processor;

const MAX_MODULES: usize = 8;
const MAX_OUTPUTS: usize = 12;
const CONFIG_VERSION: u64 = 6;
const SWIPES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/swipes.wasm"));
const PINCH: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/pinch.wasm"));

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
#[repr(u32)]
enum Kind {
    Button = 1,
    Trigger = 2,
    Joystick = 3,
    Trackpad = 4,
    Pose = 5,
    Pinch = 6,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Output {
    id: String,
    name: String,
    kind: Kind,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    api: u32,
    id: String,
    name: String,
    #[serde(default)]
    inputs: Vec<Output>,
    #[serde(default)]
    settings: Vec<options::Setting>,
    #[serde(default)]
    ui: Option<options::Layout>,
    outputs: Vec<Output>,
}

fn valid_id(id: &str) -> bool {
    (1..=48).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_.-".contains(&c))
}
fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.len() <= 96 && !name.chars().any(char::is_control)
}
impl Manifest {
    fn validate(&self) -> Result<(), String> {
        if self.api != 2
            || self.inputs.len() > MAX_OUTPUTS
            || !valid_id(&self.id)
            || !valid_name(&self.name)
            || !(1..=MAX_OUTPUTS).contains(&self.outputs.len())
        {
            return Err("手势模块需要 v2 声明、有效的标识和名称以及 1 至 12 个输出。".into());
        }
        options::resolve(&self.settings, &BTreeMap::new())?;
        if let Some(ui) = &self.ui {
            ui.validate(&self.settings)?;
        }
        if self.inputs.iter().any(|o| o.kind == Kind::Pinch)
            || (self.id != "psvrp.pinch" && self.outputs.iter().any(|o| o.kind == Kind::Pinch))
        {
            return Err("复合捏合端口仅供内置模块使用。".into());
        }
        for ports in [&self.inputs, &self.outputs] {
            for (i, o) in ports.iter().enumerate() {
                if !valid_id(&o.id)
                    || !valid_name(&o.name)
                    || ports[..i].iter().any(|p| p.id == o.id)
                {
                    return Err("端口名称无效或标识重复。".into());
                }
            }
        }
        Ok(())
    }
}

// Embedded bytes make import, removal and rebinding one atomic file replacement.
// No dependency on the original path once the user has imported a module.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: String,
    enabled: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    settings: BTreeMap<String, Value>,
    bindings: BTreeMap<String, Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    wasm: Option<String>,
}
fn defaults() -> Vec<Entry> {
    let mut swipes = Entry {
        id: "psvrp.swipes".into(),
        enabled: true,
        settings: BTreeMap::new(),
        wasm: None,
        bindings: BTreeMap::new(),
    };
    let mut pinch = Entry {
        id: "psvrp.pinch".into(),
        ..swipes.clone()
    };
    for (prefix, swipe, hand) in [
        ("left_", "", "steamvr.left"),
        ("", "right_", "steamvr.right"),
    ] {
        for key in ["up", "down"] {
            swipes
                .bindings
                .insert(format!("{swipe}{key}"), vec![hand.into()]);
        }
        for key in ["index", "middle", "ring", "little", "movement", "strength"] {
            pinch
                .bindings
                .insert(format!("{prefix}{key}"), vec![hand.into()]);
        }
    }
    vec![swipes, pinch]
}

fn migrate(entries: &mut Vec<Entry>) -> Result<(), String> {
    if entries.len() < 3
        || entries[0].id != "psvrp.swipes"
        || entries[1].id != "psvrp.middle"
        || entries[2].id != "psvrp.index"
        || entries[..3].iter().any(|e| e.wasm.is_some())
    {
        return Err("旧版手势配置无效。".into());
    }
    let mut bundled = defaults();
    let mut combined = bundled.pop().unwrap();
    for (key, to) in bundled.remove(0).bindings {
        if key.starts_with("right_") {
            entries[0].bindings.entry(key).or_insert(to);
        }
    }
    combined.enabled = entries[1].enabled || entries[2].enabled;
    for (old, finger, axis) in [
        (&entries[1], "middle", "movement"),
        (&entries[2], "index", "strength"),
    ] {
        combined
            .settings
            .insert(format!("{finger}_enabled"), json!(old.enabled));
        for side in ["left_", ""] {
            for (before, after) in [("pinch", finger), (axis, axis)] {
                let targets = old
                    .bindings
                    .get(&format!("{side}{before}"))
                    .cloned()
                    .unwrap_or_default();
                combined.bindings.insert(format!("{side}{after}"), targets);
            }
        }
    }
    entries.splice(1..3, [combined]);
    Ok(())
}

fn decode(mut json: Value) -> Result<Vec<Entry>, String> {
    let version = json["version"].as_u64();
    if !matches!(version, Some(4 | 5 | CONFIG_VERSION)) {
        return Err("手势配置版本无效。".into());
    }
    let mut entries: Vec<Entry> =
        serde_json::from_value(json["modules"].take()).map_err(|_| "手势配置无效。".to_string())?;
    if version == Some(4) {
        migrate(&mut entries)?;
    }
    if version == Some(5) {
        for entry in entries.iter_mut().filter(|e| e.id == "psvrp.pinch") {
            for finger in ["index", "middle", "ring", "little"] {
                if let Some(value) = entry.settings.remove(&format!("{finger}_trigger")) {
                    for side in ["left", "right"] {
                        entry
                            .settings
                            .insert(format!("{side}_{finger}_trigger"), value.clone());
                    }
                }
            }
        }
    }
    // Migrate saved bindings only. New edits still go through strict graph validation.
    for entry in &mut entries {
        if entry.id == "psvrp.pinch" {
            let settings = &mut entry.settings;
            for key in [
                "legacy_stick",
                "arm_ms",
                "cooldown_ms",
                "index_release_pct",
                "index_early_mm",
            ] {
                settings.remove(key);
            }
            // Keep the old absolute reset point for the shortest pinch.
            // The other fingers now use that same offset from their own trigger.
            if let Some(mm) = settings.remove("rearm_mm").and_then(|v| v.as_f64()) {
                let index = settings
                    .get("index_close_mm")
                    .and_then(Value::as_f64)
                    .unwrap_or(22.);
                let other = settings
                    .get("other_close_mm")
                    .and_then(Value::as_f64)
                    .unwrap_or(20.);
                let delta = (mm - index.min(other)).clamp(1., 33.) as u32;
                settings
                    .entry("rearm_gap_mm".to_string())
                    .or_insert(json!(delta));
            }
            if let Some(mm) = settings.remove("other_close_mm") {
                for finger in ["middle", "ring", "little"] {
                    settings
                        .entry(format!("{finger}_close_mm"))
                        .or_insert_with(|| mm.clone());
                }
            }
        }
        for targets in entry.bindings.values_mut() {
            targets.retain(|id| {
                !matches!(
                    id.as_str(),
                    "psvrp.brightness" | "psvrp.brightness_up" | "psvrp.brightness_down"
                )
            });
        }
    }
    Ok(entries)
}

#[derive(Clone, Copy, Default)]
struct Indicator {
    last: Option<Instant>,
    active: bool,
    value: f32,
}
struct Loaded {
    manifest: Manifest,
    processor: Option<Processor>,

    indicators: [Indicator; MAX_OUTPUTS],
    error: Option<&'static str>,
}
#[derive(Default)]
pub struct Pipeline {
    graph: Graph,
    last_ns: u64,
    last_at: Option<Instant>,
    loaded: Vec<Loaded>,
}

impl Pipeline {
    fn compile(entries: &[Entry]) -> Result<Self, String> {
        if !(2..=MAX_MODULES).contains(&entries.len()) {
            return Err("总共可启用或保留 8 个手势模块，请先移除不需要的模块。".into());
        }
        let mut loaded = Vec::new();
        for (i, e) in entries.iter().enumerate() {
            let bytes;
            let code = match (i, e.id.as_str(), &e.wasm) {
                (0, "psvrp.swipes", None) => SWIPES,
                (1, "psvrp.pinch", None) => PINCH,
                (2.., id, Some(source)) if !id.starts_with("psvrp.") => {
                    bytes = STANDARD.decode(source).map_err(|_| "模块数据已损坏。")?;
                    &bytes
                }
                _ => return Err("模块来源无效或使用了保留标识。".into()),
            };
            let (manifest, mut processor) = Processor::load(code)?;
            processor.configure(&options::resolve(&manifest.settings, &e.settings)?)?;
            if manifest.id != e.id || entries[..i].iter().any(|a| a.id == e.id) {
                return Err("模块标识重复或与声明不符。".into());
            }
            loaded.push(Loaded {
                manifest,
                processor: e.enabled.then_some(processor),
                indicators: [Indicator::default(); MAX_OUTPUTS],
                error: None,
            });
        }
        Ok(Self {
            graph: Graph::build(entries, &loaded)?,
            loaded,
            ..Self::default()
        })
    }

    fn reset(&mut self) {
        self.last_ns = 0;
        self.last_at = None;
        for m in &mut self.loaded {
            m.indicators.fill(Indicator::default());
        }
    }

    fn recognize(&mut self, hands: &Hands, pose: &Pose) -> routing::Frame {
        let now = Instant::now();
        let delta = hands.sample_ns.checked_sub(self.last_ns);
        let reset = self.last_ns == 0
            || !matches!(delta, Some(1..=95_000_000))
            || self
                .last_at
                .is_none_or(|t| now.duration_since(t) > Duration::from_millis(95));
        if hands.hands.iter().all(|hand| hand.valid == 0) {
            self.reset();
            return routing::Frame::default();
        }
        self.last_ns = hands.sample_ns;
        self.last_at = Some(now);
        let data = wasm::frame(hands, pose, reset);
        let mut outputs = [[Signal::default(); MAX_OUTPUTS]; MAX_MODULES];
        let mut inputs = [[Signal::default(); MAX_OUTPUTS]; MAX_MODULES];
        for &index in &self.graph.order {
            let m = &mut self.loaded[index];
            let Some(vm) = m.processor.as_mut() else {
                continue;
            };
            match vm.run(&data, &m.manifest, &inputs[index]) {
                Ok(signals) => {
                    outputs[index] = signals;
                    self.graph.relay(index, &signals, &mut inputs);
                    for (i, o) in m.manifest.outputs.iter().enumerate() {
                        let signal = routing::button(signals[i], o.kind);
                        m.indicators[i].active = signal.active;
                        if signal.active {
                            // Linger only on the panel so short pulses are visible between polls.
                            m.indicators[i] = Indicator {
                                last: Some(now),
                                active: true,
                                value: signal.values[usize::from(matches!(
                                    o.kind,
                                    Kind::Joystick | Kind::Trackpad
                                ))],
                            };
                        }
                    }
                }
                Err(reason) => {
                    m.processor = None;
                    m.error = Some(reason);
                    m.indicators.fill(Indicator::default());
                }
            }
        }
        self.graph.route(&outputs)
    }
}

pub struct Library {
    path: PathBuf,
    entries: Vec<Entry>,
    error: Option<String>,
    pub pipeline: Arc<Mutex<Pipeline>>,
}

impl Library {
    pub fn load(path: PathBuf) -> Self {
        let loaded = match fs::File::open(&path) {
            Ok(file) => serde_json::from_reader(file.take(5 * 1024 * 1024))
                .map_err(|_| "手势配置无效。".to_string())
                .and_then(decode),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(defaults()),
            Err(_) => Err("无法读取手势配置。".to_string()),
        }
        .and_then(|entries| Pipeline::compile(&entries).map(|pipeline| (entries, pipeline)));
        let (entries, pipeline, error) = match loaded {
            Ok((entries, pipeline)) => (entries, pipeline, None),
            Err(err) => {
                let entries = defaults();
                let pipeline = Pipeline::compile(&entries).unwrap_or_default();
                (entries, pipeline, Some(format!("{err} 本次使用默认手势。")))
            }
        };

        Self {
            path,
            entries,
            error,
            pipeline: Arc::new(Mutex::new(pipeline)),
        }
    }
    // Per module: current outputs and short pulses that have already ended.
    // The ID prevents attributing a pulse to a different module after edits.
    pub fn activity(&self) -> Vec<(String, u16, u16)> {
        let pipeline = self.pipeline.lock().unwrap();
        let fresh = pipeline
            .last_at
            .is_some_and(|t| t.elapsed() < Duration::from_millis(150));
        let mut result = Vec::new();
        for m in &pipeline.loaded {
            let (mut active, mut recent) = (0, 0);
            for (i, s) in m.indicators.iter().enumerate() {
                if fresh && s.active {
                    active |= 1 << i;
                } else if s
                    .last
                    .is_some_and(|t| t.elapsed() <= Duration::from_millis(420))
                {
                    recent |= 1 << i;
                }
            }
            if active | recent != 0 {
                result.push((m.manifest.id.clone(), active, recent));
            }
        }
        result
    }
    pub fn status(&self) -> Value {
        let pipeline = self.pipeline.lock().unwrap();
        let mut modules = Vec::new();
        for (m, e) in pipeline.loaded.iter().zip(&self.entries) {
            let mut outputs = Vec::new();
            for (i, o) in m.manifest.outputs.iter().enumerate() {
                let s = m.indicators[i];
                let active = s
                    .last
                    .is_some_and(|t| t.elapsed() <= Duration::from_millis(420));
                outputs.push(json!({
                    "id": o.id, "name": o.name, "kind": if o.kind==Kind::Pinch {Kind::Button} else {o.kind}, "targets": e.bindings.get(&o.id).map(Vec::as_slice).unwrap_or_default(),
                    "active": active, "value": if active { s.value } else { 0.0 }
                }));
            }
            modules.push(json!({
                "id": e.id, "name": m.manifest.name, "builtin": e.wasm.is_none(),
                "settings":m.manifest.settings,"ui":m.manifest.ui,"values": e.settings,
                "enabled": e.enabled, "error": m.error, "outputs": outputs,"inputs":m.manifest.inputs
            }));
        }
        json!({"error": self.error, "modules": modules,"destinations":pipeline.graph.destinations,"restart_required":pipeline.graph.restart()})
    }
    fn commit(&mut self, entries: Vec<Entry>) -> Result<(), String> {
        let mut next = Pipeline::compile(&entries)?;
        settings::persist(
            &json!({"version":CONFIG_VERSION,"modules":entries}),
            &self.path,
        )
        .map_err(|_| "保存手势配置失败，已保留原配置。")?;
        let old = {
            let mut pipeline = self.pipeline.lock().unwrap();
            next.graph.attach(pipeline.graph.session.take());
            std::mem::replace(&mut *pipeline, next)
        };
        drop(old);
        self.entries = entries;
        self.error = None;
        Ok(())
    }
    pub fn import(&mut self, path: &Path) -> Result<(), String> {
        if !path.is_absolute()
            || !path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("wasm"))
            || !path.is_file()
        {
            return Err("请选择本机的 .wasm 文件。".into());
        }
        let mut bytes = Vec::new();
        fs::File::open(path)
            .and_then(|file| file.take(wasm::MAX_FILE as u64 + 1).read_to_end(&mut bytes))
            .map_err(|_| "无法读取手势模块。")?;
        let (manifest, _) = Processor::load(&bytes)?;
        if self.entries.iter().any(|e| e.id == manifest.id) {
            return Err("已存在相同标识的手势模块。".into());
        }
        let mut entries = self.entries.clone();
        entries.push(Entry {
            id: manifest.id,
            settings: BTreeMap::new(),
            wasm: Some(STANDARD.encode(bytes)),
            enabled: false,
            bindings: BTreeMap::new(),
        });
        self.commit(entries)
    }
    pub fn remove(&mut self, id: &str) -> Result<(), String> {
        let mut entries = self.entries.clone();
        let i = entries
            .iter()
            .position(|e| e.id == id && e.wasm.is_some())
            .ok_or("只能移除导入的手势模块。")?;
        entries.remove(i);
        let prefix = format!("module:{id}:");
        for entry in &mut entries {
            for targets in entry.bindings.values_mut() {
                targets.retain(|t| !t.starts_with(&prefix));
            }
        }
        self.commit(entries)
    }
    pub fn enable(&mut self, id: &str, enabled: bool) -> Result<(), String> {
        let mut entries = self.entries.clone();
        entries
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or("找不到手势模块。")?
            .enabled = enabled;
        self.commit(entries)
    }
    pub fn bind(&mut self, id: &str, output: String, targets: Vec<String>) -> Result<(), String> {
        let mut entries = self.entries.clone();
        entries
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or("找不到手势模块。")?
            .bindings
            .insert(output, targets);
        self.commit(entries)
    }
    pub fn configure(&mut self, id: &str, values: BTreeMap<String, Value>) -> Result<(), String> {
        let mut entries = self.entries.clone();
        entries
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or("找不到手势模块。")?
            .settings = values;
        self.commit(entries)
    }
    pub fn reset(&mut self) -> Result<(), String> {
        let mut entries = defaults();
        for entry in self.entries.iter().filter(|e| e.wasm.is_some()) {
            entries.push(Entry {
                enabled: false,
                bindings: BTreeMap::new(),
                settings: BTreeMap::new(),
                ..entry.clone()
            });
        }
        self.commit(entries)
    }
}
