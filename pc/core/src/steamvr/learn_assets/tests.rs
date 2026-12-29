use super::super::tests::with_user_fixture;
use super::*;
use serde_json::json;
use std::io;

const PROFILE: &str = "drivers/example/resources/input/custom_profile.json";
const MODEL: &str = "drivers/example/resources/rendermodels/asset/asset.json";
const ACTIONS: &str = "resources/config/vrcompositor_actions.json";
const DASHBOARD: &str = "resources/config/custom_actions.json";

fn write(root: &Path, path: &str, data: &Value) -> io::Result<()> {
    let target = root.join(path);
    fs::create_dir_all(target.parent().unwrap())?;
    fs::write(target, data.to_string())
}

fn device() -> Value {
    json!({
        "device_class":"controller", "manufacturer":"Fixture", "model_number":"Example A",
        "device_serial_number":"LHR-x7", "render_model":"{example_pad}asset"
    })
}

pub(in super::super) fn fixture(root: &Path) -> io::Result<()> {
    write(root, "lighthouse/paired/config.json", &device())?;
    write(
        root,
        PROFILE,
        &json!({
            "jsonid":"input_profile", "device_class":"TrackedDeviceClass_Controller",
            "driver_name":"lighthouse", "resource_root":"example", "controller_type":"example_pad",
            "simulation_settings":{
                "manufacturer_name":"Fixture","tracking_system_name":"lighthouse",
                "left_modelnumber":"Example A", "left_rendermodel":"{example}asset",
                "left_registered_device_type":"fixture/demoABC","left_serialnumber":"ABC",
                "right_modelnumber":"Example B", "right_rendermodel":"{example}other",
                "legacy_axis":[2,3,0,0,0]
            },
            "input_source":{
                "/input/lever":{"type":"trigger", "click":true, "value":true},
                "/input/curl/one":{"type":"trigger"},
                "/input/squeeze":{"type":"trigger","force":true,
                    "input_activity_path":"/input/squeeze/force","input_activity_threshold":0.28},
                "/input/nub":{"type":"joystick","touch":true},
                "/input/pad":{"type":"trackpad","force":true},
                "/input/derived":{"type":"pinch","value_source":"/input/lever"},
                "/input/button":{"type":"button","side":"right","click":true},
                "/output/buzz":{"type":"vibration"},
                "/pose/aim":{"type":"pose"}
            }
        }),
    )?;
    write(
        root,
        MODEL,
        &json!({"components":{
            "handgrip":{"component_local":{"origin":[0.01,0.02,0.03]}},
            "aim":{"component_local":{"origin":[0.04,-0.02,0.05],"rotate_xyz":[-25,15,5]}}
        }}),
    )?;
    write(
        root,
        ACTIONS,
        &json!({"default_bindings":[
            {"controller_type":"example_pad","binding_url":"custom_actions.json"}
        ]}),
    )?;
    write(
        root,
        DASHBOARD,
        &json!({
            "app_key":COMPOSITOR, "controller_type":"example_pad",
            "bindings":{"/actions/lasermouse":{
                "poses":[{"path":"/user/hand/left/pose/aim","output":"/actions/lasermouse/in/Pointer"}],
                "sources":[{"path":"/user/hand/left/input/lever","mode":"button",
                    "inputs":{"click":{"output":"/actions/lasermouse/in/LeftClick"}},
                    "parameters":{"click_activate_threshold":"0.72","click_deactivate_threshold":0.41}}]
            }}
        }),
    )?;
    write(
        root,
        "steamvr.vrsettings",
        &json!({(COMPOSITOR):{
            "another_210103_CurrentURL_steamvrinput":"untouched"
        }}),
    )
}

#[test]
fn offline_assets_identify_hand_and_controls_without_a_named_adapter() -> io::Result<()> {
    with_user_fixture(|root| {
        fixture(root)?;
        let candidates = discover(root, root);
        let [c] = candidates.as_slice() else {
            panic!("expected one device")
        };
        assert_eq!(c.serial, "LHR-X7");
        assert_eq!(c.side, 0);
        assert_eq!(c.role, "left_hand");
        assert_eq!(c.config_render, "{example_pad}asset");
        assert_eq!(c.render, "asset");
        assert_eq!(c.root, "example");
        assert_eq!(c.input_profile, "input/custom_profile.json");
        assert_eq!(c.registered_prefix.as_deref(), Some("fixture/demo"));
        assert_eq!(c.dashboard, DASHBOARD);
        assert_eq!(
            c.current_binding,
            "example_pad_210103_CurrentURL_steamvrinput"
        );
        assert_eq!(c.primary_input, "/input/lever");
        assert_eq!(c.pointer_pose, "/pose/aim");
        assert_eq!(c.grip, [0.01, 0.02, 0.03]);
        assert_eq!(c.tip, [0.04, -0.02, 0.05, -25., 15., 5.]);
        assert_eq!(c.axes, [2, 3, 0, 0, 0]);
        assert_eq!(c.tracking, None);
        assert_eq!(c.haptic.as_deref(), Some("/output/buzz"));
        assert_eq!((c.trigger_press, c.trigger_release), (0.72, 0.41));
        assert_eq!(c.components.len(), 10);
        for (path, kind, role, threshold) in [
            ("/input/curl/one", "scalar", "none", 1.),
            ("/input/lever/value", "scalar", "trigger", 0.1),
            ("/input/lever/click", "button", "trigger", 0.),
            ("/input/nub/x", "axis", "stick_x", 0.15),
            ("/input/nub/y", "axis", "stick_y", 0.15),
            ("/input/nub/touch", "button", "none", 1.),
            ("/input/pad/x", "axis", "none", 1.),
            ("/input/squeeze/force", "scalar", "none", 0.28),
        ] {
            let found = c.components.iter().find(|s| s.path == path).unwrap();
            assert_eq!(
                (found.kind.as_str(), found.role.as_str(), found.threshold),
                (kind, role, threshold)
            );
        }
        assert!(!c.evidence.is_empty());
        assert!(!serde_json::to_string(c)?.contains("untouched"));
        Ok(())
    })
}

#[test]
fn shared_model_needs_a_trusted_side_and_unqualified_name() -> io::Result<()> {
    with_user_fixture(|root| {
        fixture(root)?;
        let mut profile = read(root, PROFILE).unwrap();
        let sim = &mut profile["simulation_settings"];
        sim["right_modelnumber"] = json!("Example A");
        sim["left_rendermodel"] = json!("asset");
        sim["right_rendermodel"] = json!("asset");
        write(root, PROFILE, &profile)?;
        write(
            root,
            "resources/rendermodels/asset/asset.json",
            &read(root, MODEL).unwrap(),
        )?;
        fs::remove_file(root.join(MODEL))?;
        let hinted = |item| {
            select(root, root, vec![item], None, |id| {
                (id == "LHR-X7").then_some(0)
            })
        };
        assert!(hinted(device()).is_empty());
        let mut item = device();
        item["render_model"] = json!("asset");
        assert!(discover_from(root, root, vec![item.clone()]).is_empty());
        let matches = hinted(item.clone());
        assert_eq!(matches.len(), 1);
        assert!(matches[0].shared_model && matches[0].side == 0);
        item["tracked_controller_role"] = json!("right_hand");
        assert!(hinted(item).is_empty());
        Ok(())
    })
}

#[test]
fn conflicting_profiles_sides_serials_and_untrusted_paths_do_not_match() -> io::Result<()> {
    with_user_fixture(|root| {
        fixture(root)?;
        let select = |items| discover_from(root, root, items);
        for (field, bad) in [
            ("device_class", "tracker"),
            ("driver_name", "other"),
            ("manufacturer", "Unexpected"),
            ("tracked_controller_role", "right_hand"),
            ("tracked_controller_role", "invalid"),
            ("resource_root", "../other"),
            ("render_model", "{example}../asset"),
            ("device_serial_number", "LHR-"),
            ("device_serial_number", "LHR-abc/.."),
        ] {
            let mut invalid = device();
            invalid[field] = json!(bad);
            assert!(select(vec![invalid]).is_empty(), "{field} = {bad}");
        }
        let mut duplicate = device();
        duplicate["device_serial_number"] = json!("LHR-X7");
        assert_eq!(select(vec![duplicate.clone(), device()]).len(), 1);
        duplicate["device_serial_number"] = json!(format!("LHR-{}", "z".repeat(60)));
        assert_eq!(select(vec![duplicate.clone()]).len(), 1);
        assert!(select(vec![duplicate.clone(), device()]).is_empty());
        duplicate["device_serial_number"] = json!(format!("LHR-{}", "z".repeat(61)));
        assert!(select(vec![duplicate]).is_empty());
        let mut profile = read(root, PROFILE).unwrap();
        profile["simulation_settings"]["right_modelnumber"] = json!("Example A");
        profile["simulation_settings"]["right_rendermodel"] = json!("{example}asset");
        write(root, PROFILE, &profile)?;
        assert!(select(vec![device()]).is_empty());
        let mut explicit = device();
        explicit["tracked_controller_role"] = json!("left_hand");
        assert_eq!(select(vec![explicit.clone()]).len(), 1);
        write(
            root,
            "drivers/example/resources/input/duplicate_profile.json",
            &profile,
        )?;
        assert!(select(vec![explicit]).is_empty());
        Ok(())
    })
}

#[test]
fn invalid_bindings_and_untrusted_components_are_rejected() -> io::Result<()> {
    with_user_fixture(|root| {
        fixture(root)?;
        let mut actions = read(root, ACTIONS).unwrap();
        actions["default_bindings"][0]["binding_url"] = json!("../external.json");
        write(root, ACTIONS, &actions)?;
        assert!(discover(root, root).is_empty());
        fixture(root)?;
        let mut menu = read(root, DASHBOARD).unwrap();
        let button = &mut menu["bindings"]["/actions/lasermouse"]["sources"][0];
        button["parameters"]["click_deactivate_threshold"] = json!(0.8);
        write(root, DASHBOARD, &menu)?;
        assert!(discover(root, root).is_empty());
        fixture(root)?;
        let valid = read(root, PROFILE).unwrap();
        for path in [
            "/input/psvrp_claim",
            "/input/skeleton/other",
            "/input/../../other",
            "/input/untrusted\n",
        ] {
            let mut profile = valid.clone();
            profile["input_source"][path] = json!({"type":"button","click":true});
            write(root, PROFILE, &profile)?;
            assert!(discover(root, root).is_empty());
        }
        Ok(())
    })
}

#[test]
fn presets_use_installed_assets_without_pairing_or_render_models() -> io::Result<()> {
    with_user_fixture(|root| {
        assert!(presets(root, root).is_empty());
        fixture(root)?;
        fs::remove_file(root.join("lighthouse/paired/config.json"))?;
        fs::remove_file(root.join(MODEL))?;
        fs::remove_file(root.join("steamvr.vrsettings"))?;
        fs::rename(
            root.join(PROFILE),
            root.join("drivers/example/resources/input/custom.json"),
        )?;
        let table = "drivers/example/resources/localization/localization.json";
        write(
            root,
            table,
            &json!([
                {"language_tag":"en_US","example_pad":"Prototype"},
                {"language_tag":"zh_CN","example_pad":"原型手柄"}
            ]),
        )?;
        let listed = presets(root, root);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "example_pad");
        assert_eq!(listed[0].name, "Fixture 原型手柄");
        write(
            root,
            table,
            &json!({
                "zh_CN":"{example}/localization/../other.json",
                "en_US":"{example}/localization/en.json"
            }),
        )?;
        write(
            root,
            "drivers/example/resources/localization/en.json",
            &json!({"language_tag":"en_US","example_pad":"Fixture Prototype"}),
        )?;
        assert_eq!(presets(root, root)[0].name, "Fixture Prototype");
        assert!(discover(root, root).is_empty());
        Ok(())
    })
}

#[test]
fn preset_requires_a_unique_lighthouse_profile_and_usable_dashboard() -> io::Result<()> {
    with_user_fixture(|root| {
        fixture(root)?;
        let original = read(root, PROFILE).unwrap();
        for (field, bad) in [
            ("device_class", "TrackedDeviceClass_GenericTracker"),
            ("driver_name", "other"),
            ("jsonid", "input_binding"),
            ("resource_root", "other"),
        ] {
            let mut profile = original.clone();
            profile[field] = json!(bad);
            write(root, PROFILE, &profile)?;
            assert!(presets(root, root).is_empty(), "{field}: {bad}");
        }
        for id in [
            "",
            "off",
            "auto",
            "AUTO",
            "vive_tracker_handed",
            "../outside",
            "a/b",
            "pad\tname",
            &"x".repeat(128),
        ] {
            assert!(!preset_id(id), "{id}");
        }
        assert!(preset_id(&"x".repeat(127)));
        for path in ["/input/lever", "/pose/aim"] {
            let mut profile = original.clone();
            profile["input_source"]
                .as_object_mut()
                .unwrap()
                .remove(path);
            write(root, PROFILE, &profile)?;
            assert!(presets(root, root).is_empty(), "missing {path}");
        }
        write(root, PROFILE, &original)?;
        fs::remove_file(root.join(DASHBOARD))?;
        assert!(presets(root, root).is_empty());
        fixture(root)?;
        let mut conflicting = original;
        conflicting["simulation_settings"]["manufacturer_name"] = json!("Another maker");
        write(
            root,
            "drivers/example/resources/input/other_profile.json",
            &conflicting,
        )?;
        assert!(presets(root, root).is_empty());
        Ok(())
    })
}

#[test]
fn preset_filters_before_both_profile_and_same_hand_ambiguity() -> io::Result<()> {
    with_user_fixture(|root| {
        fixture(root)?;
        let mut profile = read(root, PROFILE).unwrap();
        profile["controller_type"] = json!("another_pad");
        profile["display_name"] = json!("Another Pad");
        write(root, "drivers/example/resources/input/other.json", &profile)?;
        let mut menu = read(root, DASHBOARD).unwrap();
        menu["controller_type"] = json!("another_pad");
        write(root, "resources/config/other.json", &menu)?;
        let mut actions = read(root, ACTIONS).unwrap();
        actions["default_bindings"]
            .as_array_mut()
            .unwrap()
            .push(json!({"controller_type":"another_pad","binding_url":"other.json"}));
        write(root, ACTIONS, &actions)?;
        let list = presets(root, root);
        assert_eq!(
            list.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            ["another_pad", "example_pad"]
        );
        assert_eq!(list[0].name, "Fixture Another Pad");
        let selected = |id| discover_with_roles(root, root, Some(id), |_| None);

        let mut second = device();
        second["device_serial_number"] = json!("LHR-ABC9");
        second["render_model"] = json!("{another_pad}asset");
        write(root, "lighthouse/other/config.json", &second)?;
        assert!(discover(root, root).is_empty());
        assert_eq!(selected("example_pad")[0].serial, "LHR-X7");
        assert_eq!(selected("another_pad")[0].serial, "LHR-ABC9");
        assert!(selected("missing_pad").is_empty());
        fs::remove_file(root.join("lighthouse/other/config.json"))?;
        let mut common = device();
        common["render_model"] = json!("{example}asset");
        write(root, "lighthouse/paired/config.json", &common)?;
        assert!(discover(root, root).is_empty());
        assert_eq!(selected("example_pad")[0].controller_type, "example_pad");
        assert_eq!(selected("another_pad")[0].controller_type, "another_pad");
        Ok(())
    })
}

#[test]
#[ignore = "reads installed SteamVR profiles and compositor resources"]
fn installed_presets() {
    let local = std::env::var_os("LOCALAPPDATA").unwrap();
    let paths = read(Path::new(&local), "openvr/openvrpaths.vrpath").unwrap();
    let runtime = Path::new(paths["runtime"][0].as_str().unwrap());
    let config = Path::new(paths["config"][0].as_str().unwrap());
    let items = presets(runtime, config);
    assert!(!items.is_empty());
    for p in items {
        println!("{} {}", p.id, p.name);
    }
}

#[test]
#[ignore = "reads local SteamVR installation and paired controllers"]
fn installed_controllers() {
    let local = std::env::var_os("LOCALAPPDATA").unwrap();
    let paths = read(Path::new(&local), "openvr/openvrpaths.vrpath").unwrap();
    let runtime = Path::new(paths["runtime"][0].as_str().unwrap());
    let config = Path::new(paths["config"][0].as_str().unwrap());
    let candidates = discover(runtime, config);
    assert!(!candidates.is_empty());
    for mut c in candidates {
        c.serial.clear();
        println!("{}", serde_json::to_string(&c).unwrap());
    }
}
