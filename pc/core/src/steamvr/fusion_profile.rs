//! Extend the selected controller profile only in the local, staged PSVRP driver.
use super::controllers::Profile;
use serde_json::{Value, json};
use std::{fmt::Write, fs, io, path::Path};

const COMPOSITOR: &str = "openvr.component.vrcompositor";

fn load(path: &Path) -> io::Result<Value> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn incompatible() -> io::Error {
    io::Error::other("SteamVR 输入配置、仪表盘绑定或手柄模型不兼容")
}

pub(super) fn binding_uri(path: &Path) -> io::Result<String> {
    let path = path.to_str().ok_or_else(incompatible)?;
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    let (drive, rest) = path.split_once(':').ok_or_else(incompatible)?;
    if drive.len() != 1
        || !drive.as_bytes()[0].is_ascii_alphabetic()
        || !rest.starts_with(['/', '\\'])
    {
        return Err(incompatible());
    }
    let mut uri = format!("file:///{drive}:");
    for b in rest.bytes() {
        match b {
            b'/' | b'\\' => uri.push('/'),
            b'-' | b'_' | b'.' | b'~' | b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' => {
                uri.push(b as char)
            }
            _ => write!(uri, "%{b:02X}").unwrap(),
        }
    }
    Ok(uri)
}

fn laser_bindings(input: &Path, side: &str) -> io::Result<Value> {
    // Both sides use the staged files, already filtered by the user's routes.
    let (file, stick) = if side == "left" {
        ("menu.json", "/user/hand/left/input/psvrp_left_move")
    } else {
        ("laser.json", "/user/hand/right/input/psvrp_move")
    };
    let mut laser = load(&input.join(file))?;
    for (action, group) in laser["bindings"].as_object_mut().ok_or_else(incompatible)? {
        for source in group["sources"].as_array_mut().ok_or_else(incompatible)? {
            if source["path"] == stick {
                // The driver produces separate smooth and stepped axes for
                // the compositor so custom sticks can drive both actions.
                let axis = match action.as_str() {
                    "/actions/scroll_smooth" => "smooth",
                    "/actions/scroll_discrete" => "steps",
                    _ => return Err(incompatible()),
                };
                let output = source["inputs"]["scroll"]["output"]
                    .as_str()
                    .ok_or_else(incompatible)?;
                *source = json!({
                    "path": format!("/user/hand/{side}/input/psvrp_{axis}"),
                    "mode": "joystick",
                    "inputs": {"position": {"output": output}}
                });
            }
        }
    }
    Ok(laser)
}

// SteamVR can discard LeftClick on the frame that changes the active laser.
// Keep the analog trigger's other actions (notably LockMousePosition) intact.
// The driver emits psvrp_claim first, then a separate digital primary click.
fn route_primary(
    bindings: &mut serde_json::Map<String, Value>,
    side: &str,
    input: &str,
) -> io::Result<()> {
    let trigger = format!("/user/hand/{side}{input}");
    for (group, action) in [
        ("/actions/lasermouse", "LeftClick"),
        ("/actions/lasermouse_secondary", "SwitchLaserHand"),
    ] {
        let output = format!("{group}/in/{action}");
        let sources = bindings
            .get_mut(group)
            .and_then(|g| g.get_mut("sources"))
            .and_then(Value::as_array_mut)
            .ok_or_else(incompatible)?;
        let mut matched = false;
        sources.retain_mut(|source| {
            if source["path"] != trigger {
                return true;
            }
            let Some(inputs) = source.get_mut("inputs").and_then(Value::as_object_mut) else {
                return true;
            };
            if !inputs
                .get("click")
                .and_then(|c| c["output"].as_str())
                .is_some_and(|o| o.eq_ignore_ascii_case(&output))
            {
                return true;
            }
            matched = true;
            inputs.remove("click");
            !inputs.is_empty()
        });
        if action == "LeftClick" {
            if !matched {
                return Err(incompatible());
            }
            sources.push(json!({
                "path":format!("/user/hand/{side}/input/psvrp_primary"),
                "mode":"button",
                "inputs":{"click":{"output":output}}
            }));
        }
    }
    Ok(())
}

fn profiles(
    runtime: &Path,
    controller: &Profile,
    input: &Path,
    fused: [bool; 2],
) -> io::Result<(Value, Value)> {
    let mut profile = load(
        &runtime
            .join(controller.resources)
            .join(controller.input_profile),
    )?;
    let mut dashboard = load(&runtime.join(controller.dashboard.bindings))?;
    if profile["controller_type"] != controller.controller_type
        || dashboard["controller_type"] != controller.controller_type
        || dashboard["app_key"] != COMPOSITOR
    {
        return Err(incompatible());
    }
    let map = profile["input_source"]
        .as_object_mut()
        .ok_or_else(incompatible)?;
    let bindings = dashboard["bindings"]
        .as_object_mut()
        .ok_or_else(incompatible)?;
    for (side, enabled) in ["left", "right"].into_iter().zip(fused) {
        // The proxy creates its own skeletal component before a physical
        // backend attaches. Expose that component even when the stock
        // profile has no skeleton. Preserve native binding metadata.
        if enabled {
            let path = format!("/skeleton/hand/{side}");
            let source = map
                .entry(format!("/input/skeleton/{side}"))
                .or_insert_with(|| json!({"type":"skeleton","skeleton":path,"side":side}));
            if source["type"] != "skeleton"
                || source["skeleton"] != path
                || source.get("side").is_some_and(|value| value != side)
            {
                return Err(incompatible());
            }
        }
        let hand = load(&input.join(format!("{side}_profile.json")))?;
        for (path, source) in hand["input_source"].as_object().ok_or_else(incompatible)? {
            if path.starts_with("/input/psvrp_") || path.starts_with("/pose/psvrp_") {
                // A shared input (raw pinches, gaze or an imported route sent
                // to both hands) must stay bindable on both sides of the Index.
                let mut merged = source.clone();
                if map.contains_key(path) {
                    merged
                        .as_object_mut()
                        .ok_or_else(incompatible)?
                        .remove("side");
                }
                map.insert(path.clone(), merged);
            }
        }
    }
    for (name, kind) in [
        (
            "primary",
            json!({"type":"button","click":true,"binding_image_point":[11,60]}),
        ),
        (
            "smooth",
            json!({"type":"joystick","binding_image_point":[31,26]}),
        ),
        (
            "steps",
            json!({"type":"joystick","binding_image_point":[31,26]}),
        ),
    ] {
        if map.insert(format!("/input/psvrp_{name}"), kind).is_some() {
            return Err(incompatible());
        }
    }
    for (side, enabled) in ["left", "right"].into_iter().zip(fused) {
        if enabled {
            route_primary(bindings, side, controller.dashboard.primary_input)?;
        }
    }
    // inputs::stage has filtered the original bindings against the user's
    // routes. Only extend the compositor, leaving game bindings untouched.
    let mut extend = |side: &str, actions: Value| -> io::Result<()> {
        let prefix = format!("/user/hand/{side}/input/psvrp_");
        for (name, group) in actions["bindings"].as_object().ok_or_else(incompatible)? {
            let sources = group["sources"].as_array().ok_or_else(incompatible)?;
            if sources.is_empty() {
                continue;
            }
            let dst = bindings
                .get_mut(name)
                .and_then(|g| g.get_mut("sources"))
                .and_then(Value::as_array_mut)
                .ok_or_else(incompatible)?;
            dst.extend(
                sources
                    .iter()
                    .filter(|s| s["path"].as_str().is_some_and(|p| p.starts_with(&prefix)))
                    .cloned(),
            );
        }
        Ok(())
    };
    if fused[1] {
        extend("right", laser_bindings(input, "right")?)?;
    }
    if fused[0] {
        extend("left", laser_bindings(input, "left")?)?;
    }
    if map
        .get("/pose/psvrp_gaze")
        .is_none_or(|s| s["type"] != "pose")
    {
        return Err(incompatible());
    }
    // Only change a fused side. The other physical controller may still be
    // using the stock driver, which only supplies the original tip pose.
    let poses = bindings
        .get_mut("/actions/lasermouse")
        .and_then(|g| g.get_mut("poses"))
        .and_then(Value::as_array_mut)
        .ok_or_else(incompatible)?;
    for (side, enabled) in ["left", "right"].into_iter().zip(fused) {
        if enabled {
            let stock_tip = format!("/user/hand/{side}{}", controller.dashboard.pointer_pose);
            let tip = poses
                .iter_mut()
                .find(|p| p["path"] == stock_tip)
                .ok_or_else(incompatible)?;
            tip["path"] = json!(format!("/user/hand/{side}/pose/psvrp_gaze"));
        }
    }
    let defaults = profile
        .as_object_mut()
        .ok_or_else(incompatible)?
        .entry("default_bindings")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(incompatible)?;
    defaults.retain(|binding| binding["app_key"] != COMPOSITOR);
    defaults.push(json!({"app_key":COMPOSITOR, "binding_url":"fusion_dashboard.json"}));
    Ok((profile, dashboard))
}

fn model<'a>(stock: &Path, controller: &Profile<'a>, side: usize) -> io::Result<(&'a str, Value)> {
    let stock_name = controller.hands[side].render_model;
    let mut model = load(
        &stock
            .join("rendermodels")
            .join(stock_name)
            .join(format!("{stock_name}.json")),
    )?;
    let components = model
        .get_mut("components")
        .and_then(Value::as_object_mut)
        .ok_or_else(incompatible)?;
    for &anchor in controller.model_anchors {
        if components
            .get(anchor)
            .is_none_or(|c| !c["component_local"].is_object())
        {
            return Err(incompatible());
        }
    }
    for component in components.values_mut() {
        component
            .as_object_mut()
            .ok_or_else(incompatible)?
            .remove("filename");
    }
    let name = controller.hands[side].hidden_model;
    components
        .get_mut(controller.model_body)
        .ok_or_else(incompatible)?["filename"] = json!(format!("{name}.obj"));
    Ok((name, json!({"components":components})))
}

pub(super) fn stage(
    runtime: &Path,
    driver: &Path,
    controller: &Profile,
    fused: [bool; 2],
) -> io::Result<()> {
    if !fused.contains(&true) {
        return Ok(());
    }
    let stock = |side: usize| {
        runtime.join(if controller.hands[side].shared_model {
            "resources"
        } else {
            controller.resources
        })
    };
    let input = driver.join("resources/input");
    let models = driver.join("resources/rendermodels");
    let hidden = models.join("psvrp_pro_hidden");
    let (profile, dashboard) = profiles(runtime, controller, &input, fused)?;
    // The compositor ships a controller binding in its action manifest, which
    // takes precedence over input_profile.default_bindings. Publish a default
    // only in the driver copy rebuilt by inputs::stage. Explicit per-user
    // settings still win; no global settings or SteamVR files are written.
    let settings = driver.join("resources/settings/default.vrsettings");
    let mut defaults = load(&settings)?;
    if defaults["driver_psvrp_pro"]["hands"] != true {
        return Err(incompatible());
    }
    let binding = input.join("fusion_dashboard.json");
    defaults
        .as_object_mut()
        .ok_or_else(incompatible)?
        .entry(COMPOSITOR)
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(incompatible)?
        .insert(
            controller.dashboard.current_binding.into(),
            Value::String(binding_uri(&binding)?),
        );
    // Validate both stock models before writing anything. Only reference the
    // new files when the entire stage succeeds, including both hidden meshes.
    for (name, data) in [
        model(&stock(0), controller, 0)?,
        model(&stock(1), controller, 1)?,
    ] {
        let dir = models.join(name);
        fs::create_dir_all(&dir)?;
        for file in ["hidden.mtl", "hidden.png"] {
            fs::copy(hidden.join(file), dir.join(file))?;
        }
        fs::copy(
            hidden.join("psvrp_pro_hidden.obj"),
            dir.join(format!("{name}.obj")),
        )?;
        fs::write(dir.join(format!("{name}.json")), serde_json::to_vec(&data)?)?;
    }
    fs::write(binding, serde_json::to_vec(&dashboard)?)?;
    fs::write(
        input.join("fusion_profile.json"),
        serde_json::to_vec(&profile)?,
    )?;
    crate::settings::persist(&defaults, &settings)
}

#[cfg(test)]
pub(super) fn fixture(runtime: &Path, driver: &Path) -> io::Result<()> {
    let stock = runtime.join("drivers/indexcontroller/resources");

    let input = driver.join("resources/input");
    let models = driver.join("resources/rendermodels");
    let hidden = models.join("psvrp_pro_hidden");
    for dir in [
        &input,
        &hidden,
        &driver.join("resources/settings"),
        &stock.join("input"),
        &runtime.join("resources/config"),
    ] {
        fs::create_dir_all(dir)?;
    }
    fs::write(
        driver.join("resources/settings/default.vrsettings"),
        br#"{"driver_psvrp_pro":{"hands":true,"enable":true}}"#,
    )?;
    let templates =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../native/driver/resources/input");
    for file in [
        "left_profile.json",
        "right_profile.json",
        "left_vrchat.json",
        "right_vrchat.json",
        "menu.json",
        "laser.json",
    ] {
        fs::copy(templates.join(file), input.join(file))?;
    }
    for file in ["hidden.mtl", "hidden.png", "psvrp_pro_hidden.obj"] {
        fs::write(hidden.join(file), file)?;
    }
    let game = json!({"app_key":"game","binding_url":"index_game.json"});
    let original = json!({
        "controller_type":"knuckles",
        "input_source":{"/input/trigger":{"type":"trigger"}, "/pose/raw":{"type":"pose","order":42}},
        "default_bindings":[game,{"app_key":COMPOSITOR,"binding_url":"old.json"}]
    });
    let profile_path = stock.join("input/index_controller_profile.json");
    fs::write(&profile_path, original.to_string())?;
    let right = "/user/hand/right/pose/tip";
    let left = "/user/hand/left/pose/tip";
    let trigger = |side: &str, group: &str, action: &str, press: &str, release: &str| {
        json!({
            "path": format!("/user/hand/{side}/input/trigger"), "mode": "button",
            "parameters":{"click_activate_threshold":press, "click_deactivate_threshold":release},
            "inputs":{"click":{"output":format!("/actions/{group}/in/{action}")}}
        })
    };
    let triggers: Vec<_> = ["right", "left"]
        .into_iter()
        .flat_map(|side| {
            [
                trigger(side, "lasermouse", "LeftClick", "0.65", "0.6"),
                trigger(side, "lasermouse", "LockMousePosition", "0.1", "0.05"),
            ]
        })
        .collect();
    let switches = ["left", "right"].map(|side| {
        trigger(
            side,
            "lasermouse_secondary",
            "SwitchLaserHand",
            "0.7",
            "0.65",
        )
    });
    let scroll =
        |mode: &str| {
            ["left", "right"]
                .into_iter()
                .flat_map(|side| {
                    ["thumbstick","trackpad"].map(|device| json!({
            "path":format!("/user/hand/{side}/input/{device}"),
            "mode":"scroll",
            "parameters":{"scroll_mode":mode},
            "inputs":{"scroll":{"output":format!("/actions/scroll_{mode}/in/scroll")}}
        }))
                })
                .collect::<Vec<_>>()
        };
    let haptics =
        ["right", "left"].map(|s| json!({"path":format!("/user/hand/{s}/output/haptic")}));
    let stock_dashboard = json!({"controller_type":"knuckles","app_key":COMPOSITOR,"bindings":{
        "/actions/system":{"sources":[]},
        "/actions/lasermouse":{"poses":[{"path":right},{"path":left}],
            "haptics":haptics,"sources":triggers},
        "/actions/lasermouse_secondary":{"sources":switches},
        "/actions/scroll_smooth":{"sources":scroll("smooth")},
        "/actions/scroll_discrete":{"sources":scroll("discrete")}
    }});
    let dashboard_path = runtime.join("resources/config/vrcompositor_bindings_knuckles.json");
    fs::write(&dashboard_path, stock_dashboard.to_string())?;
    for side in ["left", "right"] {
        let name = format!("valve_controller_knu_1_0_{side}");
        let dir = stock.join("rendermodels").join(&name);
        fs::create_dir_all(&dir)?;
        let model = json!({"components":{
            "body":{"filename":"stock.obj"},
            "tip":{"component_local":{"origin":[1,2,3]}},
            "handgrip":{"component_local":{"origin":[4,5,6]}},
            "trigger":{"filename":"trigger.obj"}
        }});
        fs::write(dir.join(format!("{name}.json")), model.to_string())?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::controllers::INDEX;
    use super::*;

    fn check_scroll(stock: &Value, dashboard: &Value, enabled: [bool; 2]) {
        for (mode, axis) in [("smooth", "smooth"), ("discrete", "steps")] {
            let group = format!("/actions/scroll_{mode}");
            let mut expected = stock["bindings"][&group]["sources"]
                .as_array()
                .unwrap()
                .clone();
            for (side, active) in [("right", enabled[1]), ("left", enabled[0])] {
                if active {
                    expected.push(json!({
                        "path":format!("/user/hand/{side}/input/psvrp_{axis}"),
                        "mode":"joystick",
                        "inputs":{"position":{"output":format!("{group}/in/scroll")}}
                    }));
                }
            }
            assert_eq!(
                dashboard["bindings"][&group]["sources"],
                Value::Array(expected)
            );
        }
    }

    fn check_trigger_bindings(stock: &Value, generated: &Value, fused: [bool; 2]) {
        let primary = "/actions/lasermouse";
        let secondary = "/actions/lasermouse_secondary";
        for (side, enabled) in ["left", "right"].into_iter().zip(fused) {
            let trigger = format!("/user/hand/{side}/input/trigger");
            for group in [primary, secondary] {
                let original = stock["bindings"][group]["sources"].as_array().unwrap();
                let expected = original.iter().filter(|s| {
                    s["path"] == trigger
                        && (!enabled
                            || s["inputs"]["click"]["output"]
                                == "/actions/lasermouse/in/LockMousePosition")
                });
                let sources = generated["bindings"][group]["sources"].as_array().unwrap();
                assert!(sources.iter().filter(|s| s["path"] == trigger).eq(expected));
            }
            let button = format!("/user/hand/{side}/input/psvrp_primary");
            let routes: Vec<_> = generated["bindings"][primary]["sources"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|s| s["path"] == button)
                .collect();
            assert_eq!(routes.len(), usize::from(enabled));
            if enabled {
                assert_eq!(
                    routes[0],
                    &json!({
                        "path":button, "mode":"button",
                        "inputs":{"click":{"output":"/actions/lasermouse/in/LeftClick"}}
                    })
                );
            }
        }
    }

    #[test]
    fn redirect_keeps_unrelated_trigger_inputs_and_other_switch_buttons() -> io::Result<()> {
        let path = "/user/hand/left/input/trigger";
        let switch = "/actions/lasermouse_secondary/in/SwitchLaserHand";
        let mut bindings = json!({
            "/actions/lasermouse": {"sources":[
                {"path":path,"inputs":{"click":{"output":"/actions/lasermouse/in/leftclick"},
                    "touch":{"output":"/actions/lasermouse/in/Touch"}}}
            ]},
            "/actions/lasermouse_secondary":{"sources":[
                {"path":path,"inputs":{"click":{"output":switch},"held":{"output":"other"}}},
                {"path":"/user/hand/left/input/b","inputs":{"click":{"output":switch}}}
            ]}
        });
        let other_button = bindings["/actions/lasermouse_secondary"]["sources"][1].clone();
        route_primary(
            bindings.as_object_mut().unwrap(),
            "left",
            INDEX.dashboard.primary_input,
        )?;
        let mouse = &bindings["/actions/lasermouse"]["sources"];
        assert_eq!(
            mouse[0]["inputs"],
            json!({"touch":{"output":"/actions/lasermouse/in/Touch"}})
        );
        assert_eq!(mouse[1]["path"], "/user/hand/left/input/psvrp_primary");
        let switches = &bindings["/actions/lasermouse_secondary"]["sources"];
        assert_eq!(switches[0]["inputs"], json!({"held":{"output":"other"}}));
        assert_eq!(switches[1], other_button);
        assert!(
            route_primary(
                bindings.as_object_mut().unwrap(),
                "right",
                INDEX.dashboard.primary_input
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn dashboard_binding_uses_local_utf8_file_urls() -> io::Result<()> {
        assert_eq!(
            binding_uri(Path::new(r"\\?\D:\VR 用户\#1% (A)\fusion_dashboard.json"))?,
            "file:///D:/VR%20%E7%94%A8%E6%88%B7/%231%25%20%28A%29/fusion_dashboard.json"
        );
        assert!(binding_uri(Path::new("relative.json")).is_err());
        assert!(binding_uri(Path::new(r"\\server\binding.json")).is_err());
        Ok(())
    }

    #[test]
    fn editor_keeps_single_hand_routes_local_and_shared_routes_on_both_sides() -> io::Result<()> {
        super::super::tests::with_user_fixture(|root| {
            let runtime = root.join("steamvr");
            let driver = root.join("driver");
            fixture(&runtime, &driver)?;
            let input = driver.join("resources/input");
            for side in ["left", "right"] {
                let file = input.join(format!("{side}_profile.json"));
                let mut hand = load(&file)?;
                for entry in hand["input_source"].as_object_mut().unwrap().values_mut() {
                    entry["side"] = json!(side);
                }
                fs::write(file, serde_json::to_vec(&hand)?)?;
            }
            let (profile, _) = profiles(&runtime, &INDEX, &input, [true; 2])?;
            let inputs = &profile["input_source"];
            assert_eq!(inputs["/input/psvrp_left_move"]["side"], "left");
            assert_eq!(inputs["/input/psvrp_move"]["side"], "right");
            for path in [
                "/input/psvrp_index_pinch",
                "/input/psvrp_middle_pinch",
                "/pose/psvrp_gaze",
            ] {
                assert!(inputs[path].is_object() && inputs[path].get("side").is_none());
            }
            Ok(())
        })
    }

    #[test]
    fn supplies_missing_skeleton_only_on_the_selected_side() -> io::Result<()> {
        super::super::tests::with_user_fixture(|root| {
            let runtime = root.join("steamvr");
            let driver = root.join("driver");
            fixture(&runtime, &driver)?;
            let input = driver.join("resources/input");
            let stock = runtime.join(INDEX.resources).join(INDEX.input_profile);
            let mut source = load(&stock)?;
            let left = "/input/skeleton/left";
            let right = "/input/skeleton/right";
            let (merged, _) = profiles(&runtime, &INDEX, &input, [true, false])?;
            assert_eq!(
                merged["input_source"][left],
                json!({
                    "type":"skeleton","skeleton":"/skeleton/hand/left","side":"left"
                })
            );
            assert!(merged["input_source"].get(right).is_none());
            assert_eq!(load(&stock)?, source);
            source["input_source"][left] = merged["input_source"][left].clone();
            source["input_source"][left]["binding_image_point"] = json!([5, 35]);
            fs::write(&stock, source.to_string())?;
            let (both, _) = profiles(&runtime, &INDEX, &input, [true; 2])?;
            assert_eq!(both["input_source"][left], source["input_source"][left]);
            assert_eq!(
                both["input_source"][right]["skeleton"],
                "/skeleton/hand/right"
            );
            source["input_source"][left]["skeleton"] = json!("/skeleton/hand/right");
            fs::write(&stock, source.to_string())?;
            assert!(profiles(&runtime, &INDEX, &input, [true; 2]).is_err());
            Ok(())
        })
    }

    #[test]
    fn stage_checks_the_selected_profile_before_writing() -> io::Result<()> {
        super::super::tests::with_user_fixture(|root| {
            let runtime = root.join("steamvr");
            let driver = root.join("driver");
            fixture(&runtime, &driver)?;
            let settings = driver.join("resources/settings/default.vrsettings");
            let previous = fs::read(&settings)?;
            let mut wrong_input = INDEX;
            wrong_input.dashboard.primary_input = "/input/other";
            let mut wrong_pose = INDEX;
            wrong_pose.dashboard.pointer_pose = "/pose/other";
            let mut wrong_model = INDEX;
            wrong_model.hands[1].render_model = "other";
            for controller in [
                Profile {
                    controller_type: "other",
                    ..INDEX
                },
                Profile {
                    model_anchors: &["other"],
                    ..INDEX
                },
                wrong_input,
                wrong_pose,
                wrong_model,
            ] {
                assert!(stage(&runtime, &driver, &controller, [true; 2]).is_err());
            }
            assert_eq!(fs::read(&settings)?, previous);
            assert!(!driver.join("resources/input/fusion_profile.json").exists());
            assert!(
                !driver
                    .join("resources/input/fusion_dashboard.json")
                    .exists()
            );
            assert!(
                !driver
                    .join("resources/rendermodels/psvrp_index_left")
                    .exists()
            );
            Ok(())
        })
    }

    #[test]
    fn stage_preserves_index_controls_and_adds_only_dashboard_routes() -> io::Result<()> {
        super::super::tests::with_user_fixture(check_index_profile)
    }

    fn check_index_profile(root: &Path) -> io::Result<()> {
        let runtime = root.join("steamvr");
        let driver = root.join("driver 手追");
        fixture(&runtime, &driver)?;
        let input = driver.join("resources/input");
        let defaults = driver.join("resources/settings/default.vrsettings");
        let original_defaults = fs::read(&defaults)?;
        let models = driver.join("resources/rendermodels");
        let profile_path =
            runtime.join("drivers/indexcontroller/resources/input/index_controller_profile.json");
        let dashboard_path = runtime.join("resources/config/vrcompositor_bindings_knuckles.json");
        let original = load(&profile_path)?;
        let stock_dashboard = load(&dashboard_path)?;
        let game = &original["default_bindings"][0];
        stage(&runtime, &driver, &INDEX, [false; 2])?;
        assert_eq!(fs::read(&defaults)?, original_defaults);
        assert!(!input.join("fusion_dashboard.json").exists());
        stage(&runtime, &driver, &INDEX, [true; 2])?;
        let settings = load(&defaults)?;
        let mut expected: Value = serde_json::from_slice(&original_defaults)?;
        expected[COMPOSITOR]["knuckles_250820_CurrentURL_steamvrinput"] =
            json!(binding_uri(&input.join("fusion_dashboard.json"))?);
        assert_eq!(settings, expected);
        let merged = load(&input.join("fusion_profile.json"))?;
        let sources = &merged["input_source"];
        assert_eq!(sources["/pose/raw"]["order"], 42);
        assert_eq!(sources["/input/trigger"]["type"], "trigger");
        assert_eq!(sources["/input/psvrp_primary"]["type"], "button");
        assert_eq!(sources["/input/psvrp_primary"]["click"], true);
        assert_eq!(sources["/pose/psvrp_gaze"]["type"], "pose");
        for key in ["optical", "held", "index_pinch", "middle_pinch"] {
            assert_eq!(sources[format!("/input/psvrp_{key}")]["click"], true);
        }
        assert_eq!(sources["/input/psvrp_swipe_up"]["type"], "button");
        assert_eq!(sources["/input/psvrp_left_pinch"]["type"], "button");
        assert_eq!(sources["/input/psvrp_left_scroll_lock"]["type"], "button");
        assert_eq!(sources["/input/psvrp_left_move"]["type"], "joystick");
        assert_eq!(sources["/input/psvrp_move"]["type"], "joystick");
        assert_eq!(sources["/input/psvrp_smooth"]["type"], "joystick");
        assert_eq!(sources["/input/psvrp_steps"]["type"], "joystick");
        assert_eq!(
            merged["default_bindings"],
            json!([game,{"app_key":COMPOSITOR,"binding_url":"fusion_dashboard.json"}])
        );
        let dashboard = load(&input.join("fusion_dashboard.json"))?;
        check_trigger_bindings(&stock_dashboard, &dashboard, [true; 2]);
        check_scroll(&stock_dashboard, &dashboard, [true; 2]);
        let actions = &dashboard["bindings"];
        let laser = &actions["/actions/lasermouse"];
        for (name, original) in stock_dashboard["bindings"].as_object().unwrap() {
            if matches!(
                name.as_str(),
                "/actions/lasermouse" | "/actions/lasermouse_secondary"
            ) {
                continue;
            }
            let preserved = original["sources"].as_array().unwrap();
            assert!(
                actions[name]["sources"]
                    .as_array()
                    .unwrap()
                    .starts_with(preserved)
            );
        }
        for (i, side) in ["right", "left"].into_iter().enumerate() {
            let hand = format!("/user/hand/{side}");
            let prefix = if side == "left" { "left_" } else { "" };
            assert_eq!(laser["poses"][i]["path"], format!("{hand}/pose/psvrp_gaze"));
            assert_eq!(
                laser["sources"][4 + 2 * i]["path"],
                format!("{hand}/input/psvrp_{prefix}pinch")
            );
            assert_eq!(
                laser["sources"][5 + 2 * i]["path"],
                format!("{hand}/input/psvrp_{prefix}scroll_lock")
            );
            let claim = &actions["/actions/lasermouse_secondary"]["sources"][i];
            assert_eq!(claim["path"], format!("{hand}/input/psvrp_claim"));
            assert_eq!(
                claim["inputs"]["click"]["output"],
                "/actions/lasermouse_secondary/in/SwitchLaserHand"
            );
        }
        assert_eq!(
            laser["haptics"],
            stock_dashboard["bindings"]["/actions/lasermouse"]["haptics"]
        );
        assert_eq!(
            actions["/actions/system"]["sources"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(load(&profile_path)?, original);
        assert_eq!(load(&dashboard_path)?, stock_dashboard);
        for side in ["left", "right"] {
            let name = format!("psvrp_index_{side}");
            let dir = models.join(&name);
            let data = load(&dir.join(format!("{name}.json")))?;
            let parts = &data["components"];
            assert_eq!(parts["tip"]["component_local"]["origin"], json!([1, 2, 3]));
            assert_eq!(
                parts["handgrip"]["component_local"]["origin"],
                json!([4, 5, 6])
            );
            assert_eq!(parts["body"]["filename"], format!("{name}.obj"));
            assert!(parts["trigger"].get("filename").is_none());
            assert_eq!(
                fs::read_to_string(dir.join(format!("{name}.obj")))?,
                "psvrp_pro_hidden.obj"
            );
        }
        for fused in [[true, false], [false, true]] {
            fs::write(&defaults, &original_defaults)?;
            stage(&runtime, &driver, &INDEX, fused)?;
            let partial = load(&input.join("fusion_dashboard.json"))?;
            check_trigger_bindings(&stock_dashboard, &partial, fused);
            check_scroll(&stock_dashboard, &partial, fused);
            let laser = &partial["bindings"]["/actions/lasermouse"];
            for (index, side) in ["right", "left"].into_iter().enumerate() {
                let pose = if fused[1 - index] {
                    "psvrp_gaze"
                } else {
                    "tip"
                };
                assert_eq!(
                    laser["poses"][index]["path"],
                    format!("/user/hand/{side}/pose/{pose}")
                );
                let prefix = format!("/user/hand/{side}/input/psvrp_");
                assert_eq!(partial.to_string().contains(&prefix), fused[1 - index]);
            }
        }
        // inputs::stage filters these sources when the user's right-hand
        // movement route has been removed. Keep the left gesture independent.
        let laser_path = input.join("laser.json");
        let mut filtered = load(&laser_path)?;
        for mode in ["smooth", "discrete"] {
            filtered["bindings"][format!("/actions/scroll_{mode}")]["sources"] = json!([]);
        }
        fs::write(&laser_path, filtered.to_string())?;
        for left in [false, true] {
            let (_, dashboard) = profiles(&runtime, &INDEX, &input, [left, true])?;
            check_scroll(&stock_dashboard, &dashboard, [left, false]);
        }
        fs::write(&defaults, &original_defaults)?;
        let previous = load(&input.join("fusion_dashboard.json"))?;
        let mut malformed = stock_dashboard;
        malformed["bindings"]["/actions/lasermouse"] = json!(0);
        fs::write(&dashboard_path, malformed.to_string())?;
        assert!(stage(&runtime, &driver, &INDEX, [true; 2]).is_err());
        assert_eq!(load(&input.join("fusion_dashboard.json"))?, previous);
        assert_eq!(fs::read(&defaults)?, original_defaults);
        Ok(())
    }
}
