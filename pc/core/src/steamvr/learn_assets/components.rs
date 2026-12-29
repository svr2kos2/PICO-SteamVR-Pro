use super::{COMPOSITOR, Component, Path, Value, name, read, unique};
use std::collections::BTreeSet;

pub(super) struct Dashboard {
    pub path: String,
    pub current_binding: String,
    pub primary_input: String,
    pub pointer_pose: String,
    pub press: f32,
    pub release: f32,
}

fn binding_key(config: &Path, kind: &str, evidence: &mut Vec<String>) -> Option<String> {
    // Only inspect the compositor's key names. Personal binding URLs are
    // neither followed nor copied into the learned profile.
    let settings = read(config, "steamvr.vrsettings").unwrap_or_default();
    let mut versions = BTreeSet::new();
    let mut own = BTreeSet::new();
    for key in settings[COMPOSITOR]
        .as_object()
        .into_iter()
        .flat_map(|m| m.keys())
    {
        if let Some((device, version)) = key
            .strip_suffix("_CurrentURL_steamvrinput")
            .and_then(|s| s.rsplit_once('_'))
            && version.len() == 6
            && version.bytes().all(|b| b.is_ascii_digit())
        {
            versions.insert(version);
            if device == kind {
                own.insert(version);
            }
        }
    }
    let version = if !own.is_empty() {
        evidence.push("绑定键来自 steamvr.vrsettings 的同型号 Dashboard 配置".into());
        unique(own.into_iter())?
    } else if !versions.is_empty() {
        evidence.push("绑定键版本由 steamvr.vrsettings 的其他 Dashboard 绑定推断".into());
        unique(versions.into_iter())?
    } else {
        evidence.push("本地没有 Dashboard 绑定键，按兼容版本 250820 推断".into());
        "250820"
    };
    Some(format!("{kind}_{version}_CurrentURL_steamvrinput"))
}

fn number(v: &Value) -> Option<f32> {
    let n = if let Some(s) = v.as_str() {
        s.parse().ok()?
    } else {
        v.as_f64()? as f32
    };
    (0.0..=1.0).contains(&n).then_some(n)
}

fn is_action(output: &Value, action: &str) -> bool {
    output
        .as_str()
        .is_some_and(|s| s.eq_ignore_ascii_case(action))
}

pub(super) fn dashboard(
    runtime: &Path,
    config: &Path,
    kind: &str,
    hand: &str,
    evidence: &mut Vec<String>,
) -> Option<Dashboard> {
    let actions = read(runtime, "resources/config/vrcompositor_actions.json")?;
    let binding = unique(
        actions["default_bindings"]
            .as_array()?
            .iter()
            .filter(|b| b["controller_type"] == kind),
    )?;
    let file = binding["binding_url"].as_str()?;
    if !name(file.strip_suffix(".json")?) {
        return None;
    }
    let path = format!("resources/config/{file}");
    let data = read(runtime, &path)?;
    if data["app_key"] != COMPOSITOR || data["controller_type"] != kind {
        return None;
    }
    let laser = &data["bindings"]["/actions/lasermouse"];
    let prefix = format!("/user/hand/{hand}");
    let input = format!("{prefix}/input/");
    let button = unique(laser["sources"].as_array()?.iter().filter(|s| {
        s["path"].as_str().is_some_and(|p| p.starts_with(&input))
            && is_action(
                &s["inputs"]["click"]["output"],
                "/actions/lasermouse/in/leftclick",
            )
    }))?;
    let primary = button["path"].as_str()?.strip_prefix(&prefix)?;
    let pointer = unique(
        laser["poses"]
            .as_array()?
            .iter()
            .filter(|p| is_action(&p["output"], "/actions/lasermouse/in/pointer"))
            .filter_map(|p| p["path"].as_str()?.strip_prefix(&prefix)),
    )?;
    if !name(pointer.strip_prefix("/pose/")?) {
        return None;
    }
    let params = &button["parameters"];
    let (press, release) = match (
        params.get("click_activate_threshold"),
        params.get("click_deactivate_threshold"),
    ) {
        (Some(a), Some(b)) => (number(a)?, number(b)?),
        (None, None) => {
            evidence.push("Dashboard 未声明点击阈值，暂取按下 0.5、释放 0.45".into());
            (0.5, 0.45)
        }
        _ => return None,
    };
    if release >= press {
        return None;
    }
    evidence.push(format!(
        "vrcompositor_actions.json → {path} · {hand} lasermouse Pointer / LeftClick"
    ));
    Some(Dashboard {
        path,
        current_binding: binding_key(config, kind, evidence)?,
        primary_input: primary.into(),
        pointer_pose: pointer.into(),
        press,
        release,
    })
}

pub(super) struct Inputs {
    pub components: Vec<Component>,
    pub axes: Vec<i32>,
    pub tracking: Option<i32>,
    pub haptic: Option<String>,
}

pub(super) fn inputs(
    profile: &Value,
    hand: &str,
    primary: &str,
    evidence: &mut Vec<String>,
) -> Option<Inputs> {
    let sources = profile["input_source"].as_object()?;
    let mut components = Vec::new();
    let mut haptic = None;
    let mut tracking = None;
    let mut stick = false;
    let mut paths = BTreeSet::new();
    for (base, source) in sources {
        if source.get("side").is_some_and(|s| s != hand) {
            continue;
        }
        if base.len() > 191
            || base.bytes().any(|b| b.is_ascii_uppercase())
            || !base.strip_prefix('/')?.split('/').all(name)
            || base.starts_with("/input/psvrp_")
        {
            return None;
        }
        let kind = source["type"].as_str()?;
        match kind {
            "pose" if base.starts_with("/pose/") => continue,
            "vibration" if base.starts_with("/output/") => {
                if haptic.replace(base.clone()).is_some() {
                    return None;
                }
                continue;
            }
            "skeleton" if base == &format!("/input/skeleton/{hand}") => {
                tracking = source["skeletal_tracking_level"]
                    .as_i64()
                    .filter(|n| (0..=2).contains(n))
                    .map(|n| n as i32);
                continue;
            }
            // Composite actions are derived by SteamVR from real controls.
            "pinch" if source["value_source"].is_string() => continue,
            "trigger" | "button" | "joystick" | "trackpad"
                if base.starts_with("/input/") && !base.starts_with("/input/skeleton") => {}
            _ => return None,
        }
        let active = source
            .get("input_activity_path")
            .map(Value::as_str)
            .unwrap_or(Some(""))?;
        let mut add = |suffix: &str, kind: &str, threshold: f32, role: &str| {
            let path = format!("{base}{suffix}");
            if paths.len() >= 96 || path.len() > 191 || !paths.insert(path.clone()) {
                return None;
            }
            let threshold = if path == active {
                number(&source["input_activity_threshold"])?
            } else {
                threshold
            };
            components.push(Component {
                path,
                kind: kind.into(),
                threshold,
                role: role.into(),
            });
            Some(())
        };
        let trigger = base == primary;
        let role = if trigger { "trigger" } else { "none" };
        let mut has_fields = false;
        for (key, suffix, ty, limit, usage) in [
            ("click", "/click", "button", 0., role),
            ("touch", "/touch", "button", 1., "none"),
            (
                "value",
                "/value",
                "scalar",
                if trigger { 0.1 } else { 1. },
                role,
            ),
            ("force", "/force", "scalar", 0.1, "none"),
        ] {
            if source.get(key).map(Value::as_bool).unwrap_or(Some(false))? {
                has_fields = true;
                add(suffix, ty, limit, usage)?;
            }
        }
        match kind {
            "trigger" if !has_fields => {
                // Hidden scalar sources (including finger curls) have no
                // value flag. Their component is the base path itself.
                add("", "scalar", if trigger { 0.1 } else { 1. }, role)?;
            }
            "button" if !has_fields => add("/click", "button", 0., role)?,
            "joystick" => {
                if stick {
                    return None;
                }
                stick = true;
                add("/x", "axis", 0.15, "stick_x")?;
                add("/y", "axis", 0.15, "stick_y")?;
            }
            "trackpad" => {
                add("/x", "axis", 1., "none")?;
                add("/y", "axis", 1., "none")?;
            }
            _ => {}
        }
    }
    if !components.iter().any(|c| c.role == "trigger") {
        return None;
    }
    let axes = match profile["simulation_settings"].get("legacy_axis") {
        Some(values) => {
            let axes: Vec<i32> = serde_json::from_value(values.clone()).ok()?;
            if axes.len() > 5 || axes.iter().any(|a| !(0..=3).contains(a)) {
                return None;
            }
            evidence.push("轴类型来自 simulation_settings.legacy_axis，等待运行时核对".into());
            axes
        }
        None => {
            evidence.push("未声明 legacy_axis，等待运行时读取".into());
            Vec::new()
        }
    };
    if tracking.is_none() {
        evidence.push("骨骼追踪等级未声明，等待运行时读取".into());
    }
    evidence.push("组件来自 input_source。优先采用 input_activity_threshold，其余接管阈值按输入类型推断，触摸和手指弯曲不触发接管".into());
    Some(Inputs {
        components,
        axes,
        tracking,
        haptic,
    })
}
