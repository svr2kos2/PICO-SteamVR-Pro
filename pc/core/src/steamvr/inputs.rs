//! Build profiles in a PSVRP-owned directory. The installed driver, SteamVR
//! installation and the user's regular OpenVR configuration stay untouched.
use crate::gestures::Source;
use serde_json::{Value, json};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub(super) fn merge_settings(config: &Path, owned: Value) -> io::Result<Value> {
    let mut settings: Value = match fs::read(config.join("steamvr.vrsettings")) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(e),
    };
    let invalid = || io::Error::other("PSVRP 专用 SteamVR 设置格式无效");
    let sections = settings.as_object_mut().ok_or_else(invalid)?;
    for (section, values) in owned.as_object().unwrap() {
        let keys = sections
            .entry(section)
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(invalid)?;
        keys.extend(values.as_object().unwrap().clone());
    }
    Ok(settings)
}

fn load(dir: &Path, name: &str) -> io::Result<Value> {
    Ok(serde_json::from_slice(&fs::read(dir.join(name))?)?)
}
fn write(dir: &Path, name: &str, value: &Value) -> io::Result<()> {
    fs::write(dir.join(name), serde_json::to_vec_pretty(value)?)
}

fn profiles(from: &Path, resources: &Path, sources: &[Source], standalone: bool) -> io::Result<()> {
    let input = resources.join("input");
    fs::create_dir_all(&input)?;
    let mut labels = json!({"psvrp_pro_hmd":"PSVRP HMD","psvrp_gestures":"PSVRP Gestures","/pose/psvrp_gaze":"Gaze"});
    for (device, (side, bindings)) in [
        ("hmd", "hmd_menu.json"),
        ("left", "menu.json"),
        ("right", "laser.json"),
    ]
    .into_iter()
    .enumerate()
    {
        let name = format!("{side}_profile.json");
        let mut profile = load(from, &name)?;
        let actions = if device == 0 {
            let mut empty = load(from, "menu.json")?;
            empty["controller_type"] = profile["controller_type"].clone();
            empty["bindings"] = json!({});
            profile["default_bindings"]
                .as_array_mut()
                .ok_or_else(|| io::Error::other("missing default_bindings"))?
                .push(json!({"app_key":"openvr.component.vrcompositor","binding_url":bindings}));
            empty
        } else {
            load(from, bindings)?
        };
        let map = profile["input_source"]
            .as_object_mut()
            .ok_or_else(|| io::Error::other("missing input_source"))?;
        if device != 0 {
            let fixed = [
                ("claim", "Gaze pointer"),
                ("optical", "Optical hand active"),
                ("held", "Physical controller held"),
                ("index_pinch", "Index pinch"),
                ("middle_pinch", "Middle pinch"),
            ];
            map.retain(|path, _| {
                path.strip_prefix("/input/psvrp_")
                    .is_none_or(|name| fixed.iter().any(|(key, _)| *key == name))
            });
            for (key, label) in fixed {
                labels[format!("/input/psvrp_{key}")] = json!(label);
            }
        } else {
            for (key, label) in [
                ("ai", "AI"),
                ("crown", "Crown press"),
                ("volume_up", "Volume up"),
                ("volume_down", "Volume down"),
                ("turn", "Crown rotation"),
            ] {
                labels[format!("/input/psvrp_{key}")] = json!(label);
            }
        }
        for (n, source) in sources
            .iter()
            .filter(|s| s.component.device == device as u32)
            .enumerate()
        {
            let c = &source.component;
            let prefix = if c.kind == 5 { "pose" } else { "input" };
            let path = format!("/{prefix}/{}", c.name);
            let mut info = match c.kind {
                1 => json!({"type":"button","click":true}),
                2 => json!({"type":"trigger","value":true}),
                3 => json!({"type":"joystick"}),
                4 => json!({"type":"trackpad","touch":true}),
                5 => json!({"type":"pose"}),
                6 => json!({"type":"joystick","click":true,"touch":true,"force":true}),
                7 => json!({"type":"trigger","click":true,"touch":true,"force":true,"value":true}),
                _ => return Err(io::Error::other("unknown SteamVR input kind")),
            };
            if matches!(
                c.name.as_str(),
                "psvrp_left_pinch"
                    | "psvrp_pinch"
                    | "psvrp_left_scroll_lock"
                    | "psvrp_scroll_lock"
                    | "psvrp_left_strength"
                    | "psvrp_strength"
                    | "psvrp_left_move"
                    | "psvrp_move"
            ) {
                info["visibility"] = json!("InputValueVisibility_AvailableButHidden");
            }
            info["order"] = json!(n + 1);
            // The SteamVR handtracking illustrations use a 64 × 64 viewBox.
            info["binding_image_point"] = if device == 0 {
                json!([25 + 50 * (n % 2), 10 + 7 * ((n / 2) % 12)])
            } else {
                json!([18 + 24 * (n % 2), 10 + 4 * ((n / 2) % 12)])
            };
            if matches!(c.kind, 6 | 7) {
                // The paired editor has one schema per path, even when it
                // shows two columns. Give each hand a stable, typed source.
                let finger = c
                    .name
                    .strip_prefix("psvrp_")
                    .ok_or_else(|| io::Error::other("invalid pinch path"))?;
                map.insert(format!("/input/psvrp_{side}_{finger}"), info.clone());
                // Keep original application handles for old bindings. When
                // types differ, only the click is common to both schemas.
                if sources.iter().any(|s| {
                    s.component.device != device as u32
                        && s.component.name == c.name
                        && s.component.kind != c.kind
                }) || (matches!(finger, "index_pinch" | "middle_pinch")
                    && !sources.iter().any(|s| {
                        s.component.device == 3 - device as u32 && s.component.name == c.name
                    }))
                {
                    info = json!({"type":"button","click":true,"binding_image_point":info["binding_image_point"]});
                }
                info["visibility"] = json!("InputValueVisibility_AvailableButHidden");
            }
            map.insert(path.clone(), info);
            labels[path] = json!(source.label);
        }
        // Preserve the owner for side-specific module paths. The paired
        // profile removes this restriction for shared controls.
        if device != 0 {
            for source in map.values_mut() {
                source["side"] = json!(side);
            }
        }
        // Filter each app's shipped bindings against this device. Never bind
        // a missing stick, or a different module routed to the same hand.
        let mut apps = vec![(bindings.to_owned(), actions)];
        if device != 0 {
            let app = format!("{side}_vrchat.json");
            let mut game = load(from, &app)?;
            if standalone {
                // Only the bundled VRChat default. SteamVR owns all personal
                // hand bindings and the selection for each virtual controller.
                game["options"]["simulated_controller_type"] = json!("knuckles");
                game["options"]["simulate_rendermodel"] = json!("name_only");
            }
            apps.push((app, game));
        }
        let middle = format!("/input/psvrp_{side}_middle_pinch");
        for (file, mut app) in apps {
            for group in app["bindings"]
                .as_object_mut()
                .ok_or_else(|| io::Error::other("missing SteamVR bindings"))?
                .values_mut()
            {
                if let Some(list) = group.get_mut("sources").and_then(Value::as_array_mut) {
                    if file.ends_with("_vrchat.json")
                        && map.contains_key(&middle)
                        && matches!(map[&middle]["type"].as_str(), Some("joystick" | "trigger"))
                    {
                        // Only update our shipped defaults. Personal files keep their old paths.
                        for source in list.iter_mut() {
                            if source["path"].as_str().is_some_and(|p| {
                                p.ends_with("/psvrp_left_move") || p.ends_with("/psvrp_move")
                            }) {
                                source["path"] = if map[&middle]["type"] == "joystick" {
                                    json!(format!("/user/hand/{side}{middle}"))
                                } else {
                                    Value::Null
                                };
                            }
                        }
                    }
                    list.retain(|s| {
                        s["path"]
                            .as_str()
                            .and_then(|p| p.rfind("/input/").map(|i| &p[i..]))
                            .is_some_and(|p| map.contains_key(p))
                    });
                }
            }
            write(&input, &file, &app)?;
        }
        write(&input, &name, &profile)?;
    }
    let locale = resources.join("localization");
    fs::create_dir_all(&locale)?;
    let dicts: Vec<_> = ["en_US", "zh_CN"]
        .into_iter()
        .map(|lang| {
            let mut d = labels.clone();
            d["language_tag"] = json!(lang);
            for (finger, en, zh) in [
                ("index", "Index", "食指"),
                ("middle", "Middle", "中指"),
                ("ring", "Ring", "无名指"),
                ("little", "Little", "小指"),
            ] {
                d[format!("/input/psvrp_{finger}_pinch")] = if lang == "zh_CN" {
                    json!(format!("{zh}捏合"))
                } else {
                    json!(format!("{en} pinch"))
                };
                for side in ["left", "right"] {
                    d[format!("/input/psvrp_{side}_{finger}_pinch")] =
                        d[format!("/input/psvrp_{finger}_pinch")].clone();
                }
            }
            if lang == "zh_CN" {
                d["psvrp_gestures"] = json!("PSVRP 双手手势");
            }
            d
        })
        .collect();
    write(&locale, "localization.json", &json!(dicts))
}

pub(super) fn stage(
    root: &Path,
    driver: &Path,
    sources: &[Source],
    standalone: bool,
) -> io::Result<PathBuf> {
    let dest = root.join("drivers").join(super::DRIVER);
    for file in [
        "driver.vrdrivermanifest",
        "bin/win64/driver_psvrp_pro.dll",
        "resources/settings/default.vrsettings",
        "resources/rendermodels/psvrp_pro_hidden/hidden.mtl",
        "resources/rendermodels/psvrp_pro_hidden/hidden.png",
        "resources/rendermodels/psvrp_pro_hidden/psvrp_pro_hidden.obj",
    ] {
        let to = dest.join(file);
        fs::create_dir_all(to.parent().unwrap())?;
        fs::copy(driver.join(file), to)?;
    }
    // The staged driver only exists for sessions with tracked hands. Supply
    // its defaults here, never in the user's steamvr.vrsettings.
    let settings = dest.join("resources/settings");
    let mut defaults = load(&settings, "default.vrsettings")?;
    defaults["driver_psvrp_pro"]["hands"] = json!(true);
    write(&settings, "default.vrsettings", &defaults)?;
    profiles(
        &driver.join("resources/input"),
        &dest.join("resources"),
        sources,
        standalone,
    )?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use psvrp_channel::input::Component;
    #[test]
    fn templates_filter_missing_actions_and_do_not_auto_bind_imports() -> io::Result<()> {
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../native/driver/resources/input");
        let out = std::env::temp_dir().join(format!(
            "psvrp-profiles-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let sources = [
            (2, 3, "psvrp_move"),
            (2, 6, "psvrp_index_pinch"),
            (2, 7, "psvrp_ring_pinch"),
            (2, 6, "psvrp_middle_pinch"),
            (1, 7, "psvrp_middle_pinch"),
            (2, 4, "psvrp_pad"),
            (1, 1, "psvrp_swipe_up"),
            (2, 5, "psvrp_example"),
            (2, 3, "psvrp_stick"),
            (1, 2, "psvrp_axis"),
            (1, 3, "psvrp_left_move"),
            (1, 1, "psvrp_left_pinch"),
            (1, 1, "psvrp_left_scroll_lock"),
        ]
        .map(|(device, kind, name)| Source {
            component: Component {
                device,
                kind,
                name: name.into(),
                flags: 0,
            },
            label: format!("示例 {name}"),
        });
        profiles(&source, &out, &sources, true)?;
        let dir = out.join("input");
        let pair = super::super::paired::profile(&dir)?;
        let map = &pair["input_source"];
        for (side, kind) in [("left", "trigger"), ("right", "joystick")] {
            let src = &map[format!("/input/psvrp_{side}_middle_pinch")];
            assert_eq!(src["side"], side);
            assert_eq!(src["type"], kind);
            assert!(src.get("visibility").is_none());
        }
        assert_eq!(
            map["/input/psvrp_middle_pinch"]["visibility"],
            "InputValueVisibility_AvailableButHidden"
        );
        let hmd = load(&dir, "hmd_profile.json")?;
        assert!(hmd["input_bindingui_right"]["image"].is_string());
        assert_eq!(hmd["input_source"]["/pose/raw"]["type"], "pose");
        assert_eq!(hmd["input_source"]["/proximity"]["type"], "button");
        for key in ["ai", "crown", "volume_up", "volume_down"] {
            assert_eq!(
                hmd["input_source"][format!("/input/psvrp_{key}")]["click"],
                true
            );
        }
        assert_eq!(hmd["input_source"]["/input/psvrp_turn"]["type"], "joystick");
        for hand in ["left", "right"] {
            let profile = load(&dir, &format!("{hand}_profile.json"))?;
            for view in ["left", "right"] {
                assert_eq!(
                    profile[format!("input_bindingui_{view}")]["image"],
                    format!("{{vrlink}}/icons/handtracking_{view}.svg")
                );
            }
            for (path, info) in profile["input_source"].as_object().unwrap() {
                assert_eq!(info["side"], hand, "{path}");
                let point = info["binding_image_point"].as_array().unwrap();
                assert_eq!(point.len(), 2);
                assert!(point.iter().all(|v| v.as_u64().unwrap() < 64), "{path}");
            }
            for key in ["optical", "held", "index_pinch", "middle_pinch"] {
                assert_eq!(
                    profile["input_source"][format!("/input/psvrp_{key}")]["click"],
                    true
                );
            }
        }
        assert!(hmd["input_source"].get("/input/psvrp_pinch").is_none());
        assert_eq!(
            load(&dir, "laser.json")?["bindings"]["/actions/lasermouse"]["sources"],
            json!([])
        );
        let left = load(&dir, "menu.json")?;
        let sys = left["bindings"]["/actions/system"]["sources"]
            .as_array()
            .unwrap();
        assert_eq!(sys.len(), 1);
        assert_eq!(sys[0]["path"], "/user/hand/left/input/psvrp_swipe_up");
        assert_eq!(
            left["bindings"]["/actions/lasermouse"]["poses"][0]["path"],
            "/user/hand/left/pose/psvrp_gaze"
        );
        assert_eq!(
            left["bindings"]["/actions/lasermouse"]["sources"][0]["path"],
            "/user/hand/left/input/psvrp_left_pinch"
        );
        assert_eq!(
            left["bindings"]["/actions/scroll_smooth"]["sources"][0]["path"],
            "/user/hand/left/input/psvrp_left_move"
        );
        let right = load(&dir, "right_profile.json")?;
        assert_eq!(right["input_source"]["/pose/psvrp_example"]["type"], "pose");
        assert_eq!(
            right["input_source"]["/input/psvrp_stick"]["type"],
            "joystick"
        );
        assert_eq!(load(&dir, "hmd_menu.json")?["bindings"], json!({}));
        assert_eq!(right["input_source"]["/input/psvrp_pad"]["touch"], true);
        let stick = &right["input_source"]["/input/psvrp_move"];
        assert_eq!(stick["type"], "joystick");
        assert_eq!(
            stick["visibility"],
            "InputValueVisibility_AvailableButHidden"
        );
        for (key, kind) in [("index", "joystick"), ("ring", "trigger")] {
            let finger = &right["input_source"][format!("/input/psvrp_right_{key}_pinch")];
            assert_eq!(finger["type"], kind);
            for k in ["touch", "click", "force"] {
                assert_eq!(finger[k], true);
            }
        }
        assert!(stick.get("touch").is_none());
        assert_eq!(right["input_source"]["/pose/psvrp_gaze"]["type"], "pose");
        let laser = load(&dir, "laser.json")?;
        assert_eq!(laser["controller_type"], "psvrp_pro_right");
        assert_eq!(
            laser["bindings"]["/actions/lasermouse"]["poses"][0]["path"],
            "/user/hand/right/pose/psvrp_gaze"
        );
        for mode in ["smooth", "discrete"] {
            assert_eq!(
                laser["bindings"][format!("/actions/scroll_{mode}")]["sources"][0]["path"],
                "/user/hand/right/input/psvrp_move"
            );
            let scroll = &laser["bindings"][format!("/actions/scroll_{mode}")]["sources"][0];
            assert_eq!(scroll["parameters"], json!({"scroll_mode":mode}));
        }
        let game = load(&dir, "right_vrchat.json")?;
        assert_eq!(game["options"]["simulated_controller_type"], "knuckles");
        let movement = &game["bindings"]["/actions/global"]["sources"][0];
        assert_eq!(
            movement["path"],
            "/user/hand/right/input/psvrp_right_middle_pinch"
        );
        assert_eq!(movement["mode"], "joystick");
        assert_eq!(
            movement["inputs"]["position"]["output"],
            "/actions/global/in/rotate"
        );
        let game = load(&dir, "left_vrchat.json")?;
        assert_eq!(game["options"]["simulated_controller_type"], "knuckles");
        assert!(laser["options"].get("simulated_controller_type").is_none());
        assert_eq!(game["bindings"]["/actions/global"]["sources"], json!([]));
        assert!(!laser.to_string().contains("/user/head/"));
        let labels = load(&out, "localization/localization.json")?;
        assert_eq!(labels[1]["/pose/psvrp_example"], "示例 psvrp_example");
        profiles(&source, &out, &[], false)?;
        assert!(
            load(&dir, "left_vrchat.json")?["options"]
                .get("simulated_controller_type")
                .is_none()
        );
        assert_eq!(
            load(&dir, "left_vrchat.json")?["bindings"]["/actions/global"]["sources"],
            json!([])
        );
        assert_eq!(
            load(&dir, "menu.json")?["bindings"]["/actions/lasermouse"]["sources"],
            json!([])
        );
        let game = load(&dir, "right_vrchat.json")?;
        let global = &game["bindings"]["/actions/global"];
        assert_eq!(global["sources"], json!([]));
        assert_eq!(
            global["skeleton"][0]["output"],
            "/actions/global/in/skeletonrighthand"
        );
        let laser = load(&dir, "laser.json")?;
        assert_eq!(
            laser["bindings"]["/actions/scroll_smooth"]["sources"],
            json!([])
        );
        assert!(
            load(&dir, "right_profile.json")?["input_source"]
                .get("/pose/psvrp_example")
                .is_none()
        );
        fs::remove_dir_all(out)
    }
}
