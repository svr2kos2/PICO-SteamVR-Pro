//! A paired binding type for both tracked hands and the offline fusion editor.
use super::read_json;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, io, path::Path};

pub(super) const TYPE: &str = "psvrp_gestures";
pub(super) const OLD: [&str; 2] = ["psvrp_pro_left", "psvrp_pro_right"];
pub(super) const DASH: &str = "openvr.component.vrcompositor";
const VRCHAT: &str = "steam.app.438100";

fn invalid() -> io::Error {
    io::Error::other("invalid PSVRP hand profile")
}

fn write(path: &Path, value: &Value) -> io::Result<()> {
    fs::write(path, serde_json::to_vec_pretty(value)?)
}

pub(super) fn profile(input: &Path) -> io::Result<Value> {
    let mut pair = read_json(&input.join("left_profile.json"))?;
    let right = read_json(&input.join("right_profile.json"))?;
    let map = pair["input_source"].as_object_mut().ok_or_else(invalid)?;
    for info in map.values_mut() {
        info["side"] = json!("left");
    }
    for (key, source) in right["input_source"].as_object().ok_or_else(invalid)? {
        if let Some(both) = map.get_mut(key) {
            if both["type"] != source["type"] {
                return Err(invalid());
            }
            both.as_object_mut().ok_or_else(invalid)?.remove("side");
        } else {
            let mut info = source.clone();
            info["side"] = json!("right");
            map.insert(key.clone(), info);
        }
    }
    pair["controller_type"] = json!(TYPE);
    pair["device_class"] = json!("TrackedDeviceClass_Controller");
    pair["driver_name"] = json!("psvrp_pro");
    pair["resource_root"] = json!("psvrp_pro");
    pair["default_bindings"] = json!([]);
    Ok(pair)
}

// Read only the selected old personal items from the local Workshop cache.
// Never change old selections or use an autosave to seed a new binding.
fn legacy(config: &Path, app: &str, section: &Value, kind: &str) -> Option<Value> {
    let prefix = format!("{kind}_250820");
    let uri = section[format!("{prefix}_CurrentURL_steamvrinput")].as_str()?;
    if section[format!("{prefix}_AutosaveURL_steamvrinput")] == uri {
        return None;
    }
    cached(config, app, kind, uri)
}

pub(super) fn cached(config: &Path, app: &str, kind: &str, uri: &str) -> Option<Value> {
    let id = uri
        .strip_prefix("vr-input-workshop://")?
        .parse::<u64>()
        .ok()?;
    let folder = config
        .parent()?
        .join("steamapps/workshop/content/250820")
        .join(id.to_string());
    fs::read_dir(folder)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let file = e.path();
            if e.metadata().ok()?.len() > 8 * 1024 * 1024 {
                return None;
            }
            let data = read_json(&file).ok()?;
            (data["app_key"] == app
                && data["controller_type"] == kind
                && data["category"] == "steamvr_input"
                && data["bindings"].is_object())
            .then_some((e.metadata().ok()?.modified().ok()?, data))
        })
        .max_by_key(|v| v.0)
        .map(|v| v.1)
}

fn combine(app: &str, parts: &[Value; 2], profile: &Value) -> io::Result<Value> {
    let mut pair = json!({"action_manifest_version":0,"alias_info":{},"app_key":app,
        "bindings":{},"category":"steamvr_input","controller_type":TYPE,
        "description":"","name":"PSVRP gestures","options":{},"simulated_actions":[]});
    for (part, side) in parts.iter().zip(["left", "right"]) {
        if part.is_null() {
            continue;
        }
        let root = format!("/user/hand/{side}");
        if let Some(options) = part["options"].as_object() {
            pair["options"]
                .as_object_mut()
                .unwrap()
                .extend(options.clone());
        }
        for (set, group) in part["bindings"].as_object().ok_or_else(invalid)? {
            for (key, items) in group.as_object().ok_or_else(invalid)? {
                let Some(items) = items.as_array() else {
                    continue;
                };
                let list = &mut pair["bindings"][set][key];
                if list.is_null() {
                    *list = json!([]);
                }
                let list = list.as_array_mut().ok_or_else(invalid)?;
                for item in items {
                    if let Some(path) = item["path"].as_str() {
                        let Some(key) = path.strip_prefix(&root) else {
                            continue;
                        };
                        let info = &profile["input_source"][key];
                        if !info.is_object() || info["side"].as_str().is_some_and(|s| s != side) {
                            continue;
                        }
                    }
                    if !list.contains(item) {
                        list.push(item.clone());
                    }
                }
            }
        }
    }
    // A personal copy saved in fusion is also used by standalone hands.
    // Keep VRChat's Index compatibility when the old binding has no override.
    if app == VRCHAT && pair["options"]["simulated_controller_type"].is_null() {
        pair["options"]["simulated_controller_type"] = json!("knuckles");
        pair["options"]["simulate_rendermodel"] = json!("name_only");
    }
    Ok(pair)
}

// vrserver 2.19 preloads a fixed list of resource names. Only use the
// optional WMR resource slot when no installed driver owns that name. This
// directory is visible solely via this launch's private openvrpaths.vrpath.
fn offline_resources(
    runtime: &Path,
    paths: &mut Value,
    driver: &Path,
    pair: &Value,
) -> io::Result<bool> {
    let external = paths["external_drivers"]
        .as_array_mut()
        .ok_or_else(invalid)?;
    if runtime.join("drivers/holographic").try_exists()?
        || external.iter().filter_map(Value::as_str).any(|entry| {
            let path = Path::new(entry);
            path.file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("holographic"))
                || read_json(&path.join("driver.vrdrivermanifest")).is_ok_and(|m| {
                    m["name"]
                        .as_str()
                        .is_some_and(|n| n.eq_ignore_ascii_case("holographic"))
                })
        })
    {
        return Ok(false);
    }
    let dir = driver
        .with_file_name("gesture-resources")
        .join("holographic");
    let input = dir.join("resources/input");
    fs::create_dir_all(&input)?;
    write(
        &dir.join("driver.vrdrivermanifest"),
        &json!({"name":"holographic","directory":"",
        "resourceOnly":true,"alwaysActivate":false,"hmd_presence":[]}),
    )?;
    for entry in pair["default_bindings"].as_array().ok_or_else(invalid)? {
        let file = entry["binding_url"].as_str().ok_or_else(invalid)?;
        fs::copy(driver.join("resources/input").join(file), input.join(file))?;
    }
    write(&input.join("mixedreality_controller_profile.json"), pair)?;
    external.push(json!(dir));
    Ok(true)
}

pub(super) fn prepare(driver: &Path, config: &Path) -> io::Result<Value> {
    let input = driver.join("resources/input");
    let mut pair = profile(&input)?;
    let mut bindings = BTreeMap::from([
        (
            DASH.to_owned(),
            [
                read_json(&input.join("menu.json"))?,
                read_json(&input.join("laser.json"))?,
            ],
        ),
        (
            VRCHAT.to_owned(),
            [
                read_json(&input.join("left_vrchat.json"))?,
                read_json(&input.join("right_vrchat.json"))?,
            ],
        ),
    ]);
    let settings = read_json(&config.join("steamvr.vrsettings")).unwrap_or_default();
    let mut migrated = json!({});
    for (app, section) in settings.as_object().into_iter().flatten() {
        if !super::fusion_bindings::supported(app) {
            continue;
        }
        for (i, kind) in OLD.iter().enumerate() {
            if let Some(saved) = legacy(config, app, section, kind) {
                bindings.entry(app.clone()).or_default()[i] = saved;
                migrated[app] = json!(true);
            }
        }
    }
    for (app, parts) in bindings {
        // A different app's migration must not repoint a previous default URL.
        let id = ring::digest::digest(&ring::digest::SHA256, app.as_bytes());
        let file = format!(
            "gestures_{:016x}.json",
            u64::from_le_bytes(id.as_ref()[..8].try_into().unwrap())
        );
        let binding = combine(&app, &parts, &pair)?;
        write(&input.join(&file), &binding)?;
        pair["default_bindings"]
            .as_array_mut()
            .unwrap()
            .push(json!({"app_key":app,"binding_url":file}));
        if migrated[&app] == true {
            migrated[&app] = json!(file);
        }
    }
    write(&input.join("gestures_profile.json"), &pair)?;
    write(&input.join("gestures_imports.json"), &migrated)?;
    Ok(pair)
}

pub(super) fn register(
    driver: &Path,
    pair: &Value,
    runtime: &Path,
    paths: &mut Value,
    fused: bool,
) -> io::Result<bool> {
    let available = !fused || offline_resources(runtime, paths, driver, pair)?;
    let defaults = driver.join("resources/settings/default.vrsettings");
    let mut data = read_json(&defaults)?;
    data["driver_psvrp_pro"]["gestureEditor"] = json!(available);
    write(&defaults, &data)?;
    Ok(available)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn paired_resources_and_selected_old_bindings() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!(
            "psvrp-pair-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let config = root.join("config");
        let driver = root.join("psvrp_pro");
        let runtime = root.join("runtime");
        let input = driver.join("resources/input");
        let cache = root.join("steamapps/workshop/content/250820/42");
        for dir in [&input, &cache, &config, &driver.join("resources/settings")] {
            fs::create_dir_all(dir)?;
        }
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
        let settings = driver.join("resources/settings/default.vrsettings");
        write(&settings, &json!({"driver_psvrp_pro":{"hands":true}}))?;
        let url = "vr-input-workshop://42";
        let selected = json!({"psvrp_pro_left_250820_CurrentURL_steamvrinput":url});
        write(
            &config.join("steamvr.vrsettings"),
            &json!({VRCHAT:selected}),
        )?;
        let mut old = read_json(&input.join("left_vrchat.json"))?;
        old["bindings"]["/actions/global"]["sources"] = json!([{
            "path":"/user/hand/left/input/psvrp_index_pinch","mode":"button",
            "inputs":{"click":{"output":"/actions/global/in/jump"}}
        }]);
        write(&cache.join("saved.bin"), &old)?;
        let mut draft = selected.clone();
        draft["psvrp_pro_left_250820_AutosaveURL_steamvrinput"] = json!(url);
        assert!(legacy(&config, VRCHAT, &draft, OLD[0]).is_none());
        assert!(legacy(&config, VRCHAT, &selected, OLD[1]).is_none());
        let mut paths = json!({"external_drivers":[driver]});
        assert!(register(
            &driver,
            &prepare(&driver, &config)?,
            &runtime,
            &mut paths,
            false
        )?);
        assert_eq!(paths["external_drivers"], json!([driver]));
        let pair = read_json(&input.join("gestures_profile.json"))?;
        assert_eq!(pair["controller_type"], TYPE);
        assert_eq!(pair["input_bindingui_mode"], "controller_handed");
        let map = &pair["input_source"];
        assert_eq!(map["/input/skeleton/left"]["side"], "left");
        assert_eq!(map["/input/skeleton/right"]["side"], "right");
        assert_eq!(map["/input/psvrp_left_move"]["side"], "left");
        assert_eq!(map["/input/psvrp_move"]["side"], "right");
        assert_eq!(map["/input/psvrp_index_pinch"]["click"], true);
        assert!(map["/input/psvrp_index_pinch"].get("side").is_none());
        let imports = read_json(&input.join("gestures_imports.json"))?;
        let game = read_json(&input.join(imports[VRCHAT].as_str().unwrap()))?;
        assert_eq!(game["options"]["simulated_controller_type"], "knuckles");
        let global = &game["bindings"]["/actions/global"];
        assert_eq!(global["poses"].as_array().unwrap().len(), 2);
        assert_eq!(global["skeleton"].as_array().unwrap().len(), 2);
        assert_eq!(
            global["sources"][0]["inputs"]["click"]["output"],
            "/actions/global/in/jump"
        );
        assert_eq!(
            global["sources"][1]["inputs"]["position"]["output"],
            "/actions/global/in/rotate"
        );
        assert!(register(
            &driver,
            &prepare(&driver, &config)?,
            &runtime,
            &mut paths,
            true
        )?);
        let offline = Path::new(paths["external_drivers"][1].as_str().unwrap());
        assert_eq!(
            read_json(&offline.join("driver.vrdrivermanifest"))?["resourceOnly"],
            true
        );
        assert!(!offline.join("bin").exists());
        assert_eq!(
            read_json(&offline.join("resources/input/mixedreality_controller_profile.json"))?,
            pair
        );
        let mut occupied = json!({"external_drivers":[driver,root.join("Holographic")]});
        assert!(!register(
            &driver,
            &prepare(&driver, &config)?,
            &runtime,
            &mut occupied,
            true
        )?);
        assert_eq!(occupied["external_drivers"].as_array().unwrap().len(), 2);
        assert_eq!(
            read_json(&settings)?["driver_psvrp_pro"]["gestureEditor"],
            false
        );
        assert_eq!(read_json(&cache.join("saved.bin"))?, old);
        assert_eq!(
            read_json(&config.join("steamvr.vrsettings"))?[VRCHAT],
            selected
        );
        fs::remove_dir_all(root)
    }

    #[test]
    #[ignore = "stage a local test copy of generated resources without launching SteamVR"]
    fn local_paired_resources() -> io::Result<()> {
        let lab = std::path::PathBuf::from(std::env::var_os("PSVRP_PAIRED_FIXTURES").unwrap());
        let driver = lab.join("psvrp_pro");
        let mut paths = read_json(&lab.join("openvrpaths.vrpath"))?;
        paths["external_drivers"] = json!([driver]);
        let runtime = std::path::PathBuf::from(paths["runtime"][0].as_str().unwrap());
        let config = lab.join("config");
        assert!(register(
            &driver,
            &prepare(&driver, &config)?,
            &runtime,
            &mut paths,
            true
        )?);
        write(&lab.join("openvrpaths.vrpath"), &paths)
    }
}
