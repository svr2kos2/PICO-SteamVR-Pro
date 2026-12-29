//! Offline evidence for controller learning. Only local Lighthouse controller
//! identities and SteamVR's installed resources participate in discovery.
mod components;
#[cfg(test)]
pub(super) mod tests;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    os::windows::fs::MetadataExt,
    path::Path,
};

const COMPOSITOR: &str = "openvr.component.vrcompositor";
const SIDES: [&str; 2] = ["left", "right"];
const ROLES: [&str; 2] = ["left_hand", "right_hand"];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Component {
    pub(super) path: String,
    pub(super) kind: String,
    pub(super) threshold: f32,
    pub(super) role: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Candidate {
    pub(super) serial: String,
    pub(super) side: usize,
    pub(super) manufacturer: String,
    pub(super) model: String,
    pub(super) role: String,
    pub(super) config_render: String,
    pub(super) render: String,
    pub(super) shared_model: bool,
    pub(super) controller_type: String,
    pub(super) root: String,
    pub(super) input_profile: String,
    pub(super) registered_prefix: Option<String>,
    pub(super) dashboard: String,
    pub(super) current_binding: String,
    pub(super) primary_input: String,
    pub(super) pointer_pose: String,
    pub(super) grip: [f64; 3],
    pub(super) tip: [f64; 6],
    pub(super) axes: Vec<i32>,
    pub(super) tracking: Option<i32>,
    pub(super) haptic: Option<String>,
    pub(super) trigger_press: f32,
    pub(super) trigger_release: f32,
    pub(super) components: Vec<Component>,
    pub(super) evidence: Vec<String>,
}

fn name(s: &str) -> bool {
    (1..=127).contains(&s.len())
        && !s.starts_with('.')
        && !s.ends_with('.')
        && !s.contains("..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn label(v: &Value) -> Option<&str> {
    v.as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))
}

fn render_name(s: &str) -> Option<(Option<&str>, &str)> {
    let (prefix, model) = if let Some(rest) = s.strip_prefix('{') {
        let (prefix, model) = rest.split_once('}')?;
        name(prefix).then_some((Some(prefix), model))?
    } else {
        (None, s)
    };
    name(model).then_some((prefix, model))
}

// Never follow junctions/symlinks below either trusted root, including
// intermediate directories. All variable path segments are single names.
fn local(root: &Path, relative: &str) -> Option<std::path::PathBuf> {
    const REPARSE_POINT: u32 = 0x400;
    let mut path = root.to_path_buf();
    for part in relative.split('/') {
        if !name(part) {
            return None;
        }
        path.push(part);
        if fs::symlink_metadata(&path).ok()?.file_attributes() & REPARSE_POINT != 0 {
            return None;
        }
    }
    Some(path)
}

fn read(root: &Path, relative: &str) -> Option<Value> {
    read_limited(root, relative, 4 * 1024 * 1024)
}

fn read_limited(root: &Path, relative: &str, limit: u64) -> Option<Value> {
    let path = local(root, relative)?;
    let metadata = path.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > limit {
        return None;
    }
    super::read_json(&path).ok()
}

fn entries(root: &Path, relative: &str) -> impl Iterator<Item = String> {
    local(root, relative)
        .and_then(|path| fs::read_dir(path).ok())
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
}

fn unique<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    let first = items.next()?;
    items.next().is_none().then_some(first)
}

struct Profile {
    root: String,
    input_profile: String,
    data: Value,
}

fn preset_id(id: &str) -> bool {
    name(id)
        && !id.eq_ignore_ascii_case("off")
        && !id.eq_ignore_ascii_case("auto")
        && !id
            .split(['_', '-', '.'])
            .any(|s| s.eq_ignore_ascii_case("tracker"))
}

fn profiles(runtime: &Path, preset: Option<&str>) -> Vec<Profile> {
    let mut result = BTreeMap::new();
    for root in entries(runtime, "drivers").filter(|s| name(s)) {
        let folder = format!("drivers/{root}/resources/input");
        for file in entries(runtime, &folder) {
            let lower = file.to_ascii_lowercase();
            if !lower.ends_with(".json")
                || lower.starts_with("legacy_bindings_")
                || lower.ends_with("_remapping.json")
            {
                continue;
            }
            // The file name is conventional, not part of the input profile
            // schema. Bound the extra work for other JSON files in input/.
            let limit = if lower.ends_with("profile.json") {
                4 * 1024 * 1024
            } else {
                256 * 1024
            };
            let Some(data) = read_limited(runtime, &format!("{folder}/{file}"), limit) else {
                continue;
            };
            let sim = &data["simulation_settings"];
            let Some(id) = data["controller_type"].as_str().filter(|id| preset_id(id)) else {
                continue;
            };
            if data["jsonid"] != "input_profile"
                || data["device_class"] != "TrackedDeviceClass_Controller"
                || data["driver_name"] != "lighthouse"
                || preset.is_some_and(|selected| selected != id)
                || (data
                    .get("resource_root")
                    .is_some_and(|s| !s.is_null() && s != "" && s != &root))
                || (!sim["tracking_system_name"].is_null()
                    && sim["tracking_system_name"] != "lighthouse")
            {
                continue;
            }
            // Two different profile paths cannot both be the one native
            // input profile. Don't rely on filesystem enumeration order.
            result
                .entry(id.to_owned())
                .and_modify(|p| *p = None)
                .or_insert_with(|| {
                    Some(Profile {
                        root: root.clone(),
                        input_profile: format!("input/{file}"),
                        data,
                    })
                });
        }
    }
    result.into_values().flatten().collect()
}

impl Profile {
    fn localized_name(&self, runtime: &Path, id: &str) -> Option<String> {
        let folder = format!("drivers/{}/resources/localization", self.root);
        let data = read(runtime, &format!("{folder}/localization.json"))?;
        let prefix = format!("{{{}}}/localization/", self.root);
        for language in ["zh_CN", "en_US"] {
            // Some drivers embed the language tables, others refer to
            // separate files under their own localization directory.
            let external;
            let table = if let Some(entries) = data.as_array() {
                entries
                    .iter()
                    .find(|entry| entry["language_tag"] == language)
            } else {
                external = data[language]
                    .as_str()
                    .and_then(|p| p.strip_prefix(&prefix))
                    .filter(|file| name(file) && file.ends_with(".json"))
                    .and_then(|file| read(runtime, &format!("{folder}/{file}")));
                external.as_ref()
            };
            if let Some(title) = table.and_then(|t| label(&t[id])) {
                return Some(title.trim().to_owned());
            }
        }
        None
    }

    fn title(&self, runtime: &Path, id: &str) -> String {
        let sim = &self.data["simulation_settings"];
        let title = self
            .localized_name(runtime, id)
            .or_else(|| {
                ["display_name", "controller_type_name", "name"]
                    .into_iter()
                    .find_map(|key| {
                        label(&self.data[key])
                            .filter(|s| !s.starts_with('#'))
                            .map(str::to_owned)
                    })
            })
            .or_else(|| {
                let left = label(&sim["left_modelnumber"])?;
                let right = label(&sim["right_modelnumber"])?;
                (left == right).then(|| left.to_owned())
            })
            .unwrap_or_else(|| id.replace('_', " "));
        if let Some(maker) = label(&sim["manufacturer_name"])
            && !title
                .to_ascii_lowercase()
                .starts_with(&maker.to_ascii_lowercase())
        {
            return format!("{maker} {title}");
        }
        title
    }

    fn controls(
        &self,
        runtime: &Path,
        config: &Path,
        hand: &str,
        evidence: &mut Vec<String>,
    ) -> Option<(components::Dashboard, components::Inputs)> {
        let kind = self.data["controller_type"].as_str()?;
        let menu = components::dashboard(runtime, config, kind, hand, evidence)?;
        let pointer = &self.data["input_source"][&menu.pointer_pose];
        if pointer["type"] != "pose" || pointer.get("side").is_some_and(|side| side != hand) {
            return None;
        }
        let inputs = components::inputs(&self.data, hand, &menu.primary_input, evidence)?;
        Some((menu, inputs))
    }

    fn side(
        &self,
        device: &Value,
        prefix: Option<&str>,
        render: &str,
        role: Option<&str>,
    ) -> Option<usize> {
        let sim = &self.data["simulation_settings"];
        let kind = self.data["controller_type"].as_str()?;
        let compatible = |s: &str| s == kind || s == self.root;
        let root = device
            .get("resource_root")
            .filter(|r| !r.is_null() && *r != "");
        if prefix.is_some_and(|p| !compatible(p))
            || root.is_some_and(|r| !r.as_str().is_some_and(compatible))
            || device.get("controller_type").is_some_and(|t| t != kind)
            || sim
                .get("manufacturer_name")
                .is_some_and(|m| m != &device["manufacturer"])
        {
            return None;
        }
        unique((0..2).filter(|&side| {
            if role.is_some_and(|r| r != ROLES[side]) {
                return false;
            }
            let hand = SIDES[side];
            let model = sim.get(format!("{hand}_modelnumber"));
            let asset = sim.get(format!("{hand}_rendermodel"));
            // A missing role is inferable only from an exact model + render
            // pair unique to one side. Never use directory order or suffixes.
            if role.is_none() && (model.is_none() || asset.is_none()) {
                return false;
            }
            model.is_none_or(|m| m == &device["model_number"])
                && asset.is_none_or(|m| {
                    m.as_str()
                        .and_then(render_name)
                        .is_some_and(|(p, n)| p.is_none_or(compatible) && n == render)
                })
                && (asset.is_some() || prefix.is_some() || root.is_some())
        }))
    }
}

// No connection or pairing is required to list a preset. The selected
// device's exact side, render model and grip are resolved during discovery.
pub(super) fn presets(runtime: &Path, config: &Path) -> Vec<super::FusionPreset> {
    profiles(runtime, None)
        .into_iter()
        .filter_map(|p| {
            let id = p.data["controller_type"].as_str()?;
            SIDES
                .iter()
                .any(|hand| p.controls(runtime, config, hand, &mut Vec::new()).is_some())
                .then(|| super::FusionPreset {
                    id: id.to_owned(),
                    name: p.title(runtime, id),
                })
        })
        .collect()
}

fn registered_prefix(sim: &Value, hand: &str) -> Option<String> {
    let sample = label(&sim[format!("{hand}_serialnumber")])?;
    let registered = label(&sim[format!("{hand}_registered_device_type")])?;
    let prefix = registered.strip_suffix(sample)?;
    prefix.split('/').all(name).then(|| prefix.to_owned())
}

fn geometry(model: &Value, pose: &str) -> Option<([f64; 3], [f64; 6])> {
    fn vector(value: &Value) -> Option<[f64; 3]> {
        let v: [f64; 3] = serde_json::from_value(value.clone()).ok()?;
        v.iter().all(|x| x.is_finite()).then_some(v)
    }
    let components = &model["components"];
    let grip = vector(&components["handgrip"]["component_local"]["origin"])?;
    let anchor = pose.strip_prefix("/pose/")?;
    let point = &components[anchor]["component_local"];
    let [x, y, z] = vector(&point["origin"])?;
    let [pitch, yaw, roll] = vector(&point["rotate_xyz"])?;
    Some((grip, [x, y, z, pitch, yaw, roll]))
}

fn candidate(
    runtime: &Path,
    config: &Path,
    device: &Value,
    installed: &[Profile],
    role_hint: &impl Fn(&str) -> Option<usize>,
) -> Option<Candidate> {
    if device["device_class"] != "controller"
        || device.get("driver_name").is_some_and(|s| s != "lighthouse")
    {
        return None;
    }
    let serial = device["device_serial_number"]
        .as_str()?
        .to_ascii_uppercase();
    let suffix = serial.strip_prefix("LHR-")?;
    if !(1..=60).contains(&suffix.len()) || !suffix.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let manufacturer = label(&device["manufacturer"])?;
    let model = label(&device["model_number"])?;
    let config_render = device["render_model"].as_str()?;
    let (prefix, render) = render_name(config_render)?;
    let configured = match &device["tracked_controller_role"] {
        Value::Null => None,
        Value::String(s) if s.is_empty() => None,
        value => Some(value.as_str()?),
    };
    let role = configured.or_else(|| ROLES.get(role_hint(&serial)?).copied());
    let (profile, side) = unique(
        installed
            .iter()
            .filter_map(|profile| Some((profile, profile.side(device, prefix, render, role)?))),
    )?;
    let kind = profile.data["controller_type"].as_str()?;
    let sim = &profile.data["simulation_settings"];
    let hand = SIDES[side];
    // An unqualified model can live in SteamVR's shared resources (e.g.
    // a wand). Never fall back from a qualified driver model by basename.
    let relative = format!("resources/rendermodels/{render}/{render}.json");
    let driver_model = format!("drivers/{}/{relative}", profile.root);
    let shared_model = prefix.is_none() && local(runtime, &driver_model).is_none();
    let model_path = if shared_model { relative } else { driver_model };
    let mut evidence = vec![
        format!(
            "drivers/{}/resources/{}",
            profile.root, profile.input_profile
        ),
        format!("{model_path} · components.handgrip 与指针姿态的 component_local"),
    ];
    if configured.is_none() && role.is_some() {
        evidence.push("左右手由同一序列号的驱动角色确认".into());
    } else if device["tracked_controller_role"] != ROLES[side] {
        evidence.push(format!(
            "左右手由 simulation_settings.{hand}_modelnumber 和 {hand}_rendermodel 唯一匹配"
        ));
    }
    let (dashboard, inputs) = profile.controls(runtime, config, hand, &mut evidence)?;
    let (grip, tip) = geometry(&read(runtime, &model_path)?, &dashboard.pointer_pose)?;
    let registered_prefix = registered_prefix(sim, hand);
    if registered_prefix.is_some() {
        evidence.push(format!(
            "simulation_settings.{hand}_registered_device_type 去掉示例序列号"
        ));
    }
    Some(Candidate {
        serial,
        side,
        manufacturer: manufacturer.into(),
        model: model.into(),
        role: ROLES[side].into(),
        config_render: config_render.into(),
        render: render.into(),
        shared_model,
        controller_type: kind.into(),
        root: profile.root.clone(),
        input_profile: profile.input_profile.clone(),
        registered_prefix,
        dashboard: dashboard.path,
        current_binding: dashboard.current_binding,
        primary_input: dashboard.primary_input,
        pointer_pose: dashboard.pointer_pose,
        grip,
        tip,
        axes: inputs.axes,
        tracking: inputs.tracking,
        haptic: inputs.haptic,
        trigger_press: dashboard.press,
        trigger_release: dashboard.release,
        components: inputs.components,
        evidence,
    })
}

#[cfg(test)]
fn discover_from(runtime: &Path, config: &Path, devices: Vec<Value>) -> Vec<Candidate> {
    select(runtime, config, devices, None, |_| None)
}

fn select(
    runtime: &Path,
    config: &Path,
    devices: Vec<Value>,
    preset: Option<&str>,
    role_hint: impl Fn(&str) -> Option<usize>,
) -> Vec<Candidate> {
    let installed = profiles(runtime, preset);
    let mut known = [BTreeMap::new(), BTreeMap::new()];
    let mut conflicts = BTreeSet::new();
    for device in devices {
        if let Some(item) = candidate(runtime, config, &device, &installed, &role_hint) {
            // Collapse repeated observations of the same device, rejecting
            // contradictory assignments even when one side is ambiguous.
            if known[1 - item.side].contains_key(&item.serial)
                || known[item.side]
                    .get(&item.serial)
                    .is_some_and(|prev: &Candidate| {
                        prev.root != item.root
                            || prev.input_profile != item.input_profile
                            || prev.render != item.render
                            || prev.shared_model != item.shared_model
                            || prev.model != item.model
                            || prev.manufacturer != item.manufacturer
                    })
            {
                conflicts.insert(item.serial.clone());
            }
            known[item.side].insert(item.serial.clone(), item);
        }
    }
    known
        .into_iter()
        .filter_map(|side| unique(side.into_values()))
        .filter(|c| !conflicts.contains(&c.serial))
        .collect()
}

#[cfg(test)]
pub(super) fn discover(runtime: &Path, config: &Path) -> Vec<Candidate> {
    discover_with_roles(runtime, config, None, |_| None)
}

pub(super) fn discover_with_roles(
    runtime: &Path,
    config: &Path,
    preset: Option<&str>,
    role_hint: impl Fn(&str) -> Option<usize>,
) -> Vec<Candidate> {
    let devices = entries(config, "lighthouse")
        .filter_map(|dir| read(config, &format!("lighthouse/{dir}/config.json")))
        .collect();
    select(runtime, config, devices, preset, role_hint)
}
