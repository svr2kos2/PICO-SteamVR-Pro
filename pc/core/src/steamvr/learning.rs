//! Reconcile installed Lighthouse resources with the original driver's
//! declarations. Never infer device capabilities from a PSVRP output handle.
use super::FusionState;
use super::{
    controllers::{Dashboard, Hand, Profile},
    learn_assets::{self, Candidate, Component},
};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fmt::Write,
    fs, io,
    path::{Path, PathBuf},
};

const HANDS: [&str; 2] = ["left", "right"];
const HIDDEN: [&str; 2] = ["psvrp_learned_left", "psvrp_learned_right"];

#[derive(Default, Debug, Serialize)]
struct Observation {
    properties: BTreeMap<String, String>,
    inputs: BTreeMap<String, String>,
    tracking: Option<i32>,
    haptic: Option<String>,
}

fn valid_path(path: &str) -> bool {
    path.len() <= 191
        && path.split('/').all(|s| {
            !s.is_empty()
                && s.len() <= 127
                && !s.starts_with('.')
                && !s.ends_with('.')
                && !s.contains("..")
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        })
}

fn parse(data: &str, c: &Candidate) -> Option<Observation> {
    let mut lines = data.lines();
    if data.len() > 32768 || lines.next()? != format!("PSVRP_OBS_V1\t{}", c.serial) {
        return None;
    }
    let mut o = Observation::default();
    for line in lines {
        if line.chars().any(|b| b.is_control() && b != '\t') {
            return None;
        }
        let fields: Vec<_> = line.split('\t').collect();
        match fields.as_slice() {
            ["property", name, value] if !value.is_empty() && value.len() <= 512 => {
                if o.properties
                    .insert(name.to_string(), value.to_string())
                    .is_some()
                {
                    return None;
                }
            }
            ["component", "skeleton", path, level] => {
                let level = level.parse().ok()?;
                if *path != format!("/input/skeleton/{}", HANDS[c.side])
                    || !(0..=2).contains(&level)
                    || o.tracking.replace(level).is_some()
                {
                    return None;
                }
            }
            ["component", "haptic", path] if valid_path(path.strip_prefix("/output/")?) => {
                if o.haptic.replace(path.to_string()).is_some() {
                    return None;
                }
            }
            ["component", kind @ ("button" | "scalar" | "axis"), path]
                if valid_path(path.strip_prefix("/input/")?) =>
            {
                if path.starts_with("/input/psvrp_")
                    || path.starts_with("/input/skeleton")
                    || path.bytes().any(|b| b.is_ascii_uppercase())
                    || o.inputs.len() >= 96
                    || o.inputs
                        .insert(path.to_string(), kind.to_string())
                        .is_some()
                {
                    return None;
                }
            }
            _ => return None,
        }
    }
    (!o.inputs.is_empty()).then_some(o)
}

fn render_model(c: &Candidate) -> String {
    if c.shared_model {
        c.render.clone()
    } else {
        format!("{{{}}}{}", c.root, c.render)
    }
}

fn stock(c: &Candidate) -> String {
    format!("{{{}}}/{}", c.root, c.input_profile)
}

// Never use an observation as a filesystem path. The original resource,
// input semantics and geometry must be rediscovered in this installation.
fn reconcile(c: &Candidate, o: &Observation) -> Result<Candidate, &'static str> {
    let prop = |key: &str| o.properties.get(key).map(String::as_str);
    let side = HANDS[c.side];
    if prop("type") != Some(&c.controller_type)
        || prop("model").is_some_and(|v| v != c.model)
        || prop("role").is_some_and(|v| v != if side == "left" { "1" } else { "2" })
        || prop("render").is_some_and(|v| v != c.config_render && v != render_model(c))
        || prop("profile").is_some_and(|v| v != stock(c))
    {
        return Err("device_identity_mismatch");
    }
    let mut learned = c.clone();
    if let Some(registered) = prop("registered") {
        let prefix = registered
            .strip_suffix(&c.serial)
            .ok_or("unsupported_registered_type")?;
        if !valid_path(prefix) {
            return Err("invalid_registered_prefix");
        }
        learned.registered_prefix = Some(prefix.to_owned());
    }
    if learned.registered_prefix.is_none() {
        return Err("missing_registered_type");
    }
    if let Some(v) = prop("manufacturer") {
        learned.manufacturer = v.into();
    }
    let mut axes = Vec::new();
    for i in 0..5 {
        if let Some(value) = prop(&format!("axis{i}")) {
            let n = value
                .parse::<i32>()
                .ok()
                .filter(|v| (0..=3).contains(v))
                .ok_or("invalid_axis")?;
            axes.resize(i + 1, 0);
            axes[i] = n;
        }
    }
    if !axes.is_empty() {
        learned.axes = axes
    }
    // The layout is the physical API surface, not SteamVR's synthetic
    // inputs. Unclassified extra sensors must not cause a pickup.
    learned.components.clear();
    for (path, kind) in &o.inputs {
        if let Some(spec) = c.components.iter().find(|s| s.path == *path) {
            if spec.kind != *kind {
                return Err("component_type_mismatch");
            }
            learned.components.push(spec.clone());
        } else {
            learned.components.push(Component {
                path: path.clone(),
                kind: kind.clone(),
                threshold: 1.,
                role: "none".into(),
            });
        }
    }
    if !learned.components.iter().any(|v| v.role == "trigger")
        || c.components
            .iter()
            .any(|v| v.role.starts_with("stick_") && !o.inputs.contains_key(&v.path))
    {
        return Err("missing_primary_controls");
    }
    learned.haptic = o.haptic.clone();
    // Level zero is Estimated. When there is no backend skeleton, the
    // proxy supplies a neutral controller pose until optical input resumes.
    learned.tracking = Some(o.tracking.unwrap_or(0));
    Ok(learned)
}

fn layout(c: &Candidate) -> Option<String> {
    let side = HANDS[c.side];
    let mut text = String::new();
    writeln!(text, "PSVRP_LAYOUT_V1\t{}\t{side}", c.serial).ok()?;
    writeln!(
        text,
        "identity\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{{psvrp_pro}}/rendermodels/{}",
        c.manufacturer,
        c.controller_type,
        c.registered_prefix.as_deref()?,
        c.root,
        stock(c),
        c.model,
        render_model(c),
        HIDDEN[c.side]
    )
    .ok()?;
    text.push_str("geometry");
    for n in c.grip.into_iter().chain(c.tip) {
        write!(text, "\t{n}").ok()?;
    }
    text.push_str("\naxes");
    for n in &c.axes {
        write!(text, "\t{n}").ok()?;
    }
    writeln!(
        text,
        "\ninputs\t{}\t{}\t{}\t{}",
        c.tracking?,
        c.haptic.as_deref().unwrap_or("-"),
        c.trigger_press,
        c.trigger_release
    )
    .ok()?;
    for v in &c.components {
        writeln!(
            text,
            "component\t{}\t{}\t{}\t{}",
            v.path, v.kind, v.threshold, v.role
        )
        .ok()?;
    }
    (text.len() <= 32768).then_some(text)
}

/// The cache contains evidence, not executable policy. Re-resolve the
/// original installed resources on every launch, including after updates.
pub(super) struct Plan {
    devices: [Option<Candidate>; 2],
    pub presets: [bool; 2],
    resources: String,
}
impl Plan {
    pub fn preset_serial(&self, side: usize) -> Option<&str> {
        self.devices[side]
            .as_ref()
            .filter(|_| self.presets[side])
            .map(|c| c.serial.as_str())
    }
    pub fn profile(&self) -> Profile<'_> {
        let common = self.devices.iter().flatten().next().unwrap();
        let hands = std::array::from_fn(|side| {
            let c = self.devices[side].as_ref().unwrap_or(common);
            Hand {
                model_number: &c.model,
                role: &c.role,
                render_model: &c.render,
                shared_model: c.shared_model,
                hidden_model: HIDDEN[side],
            }
        });
        Profile {
            id: "learned",
            manufacturer: &common.manufacturer,
            // Candidate selection has already checked the original device.
            canonical_serial: |_| None,
            render_prefix: "",
            hands,
            controller_type: &common.controller_type,
            resources: &self.resources,
            input_profile: &common.input_profile,
            dashboard: Dashboard {
                bindings: &common.dashboard,
                current_binding: &common.current_binding,
                primary_input: &common.primary_input,
                pointer_pose: &common.pointer_pose,
            },
            model_anchors: &["handgrip"],
            model_body: "body",
        }
    }

    pub fn stage(&self, session: &Path) -> io::Result<[Option<(String, PathBuf)>; 2]> {
        let mut result = [None, None];
        for c in self.devices.iter().flatten() {
            let path = session.join(format!("{}-controller.tsv", HANDS[c.side]));
            let data = layout(c).ok_or(io::ErrorKind::InvalidData)?;
            fs::write(&path, data)?;
            result[c.side] = Some((c.serial.clone(), path));
        }
        Ok(result)
    }
}

fn record(dir: &Path, serial: &str) -> Option<String> {
    let file = dir.join(format!("{serial}.tsv"));
    let meta = fs::symlink_metadata(&file).ok()?;
    if !meta.is_file() || meta.len() > 32768 {
        return None;
    }
    fs::read_to_string(file).ok()
}

fn observation(dir: &Path, c: &Candidate) -> Option<Observation> {
    parse(&record(dir, &c.serial)?, c)
}

fn candidates(dir: &Path, runtime: &Path, config: &Path, preset: Option<&str>) -> Vec<Candidate> {
    learn_assets::discover_with_roles(runtime, config, preset, |serial| {
        // The hint is only for discovery. Activation still requires full
        // validation of the same serial, side and registered components.
        let data = record(dir, serial)?;
        let mut lines = data
            .lines()
            .filter_map(|l| l.strip_prefix("property\trole\t"));
        let side = match lines.next()? {
            "1" => 0,
            "2" => 1,
            _ => return None,
        };
        (lines.next().is_none() && data.lines().next()? == format!("PSVRP_OBS_V1\t{serial}"))
            .then_some(side)
    })
}

#[derive(Serialize)]
struct Evidence<'a> {
    version: u8,
    assets: &'a Candidate,
    observation: Option<&'a Observation>,
    resolved: Option<&'a Candidate>,
    status: &'static str,
}

// Prefer the user's installed resources on the very first launch. The
// simulation block supplies only metadata, NEVER an identity to register.
// Identity always comes from the user's own Lighthouse pairing records.
fn ready_preset(c: &Candidate) -> Option<Candidate> {
    let prefix = c.registered_prefix.as_deref()?;
    if !valid_path(prefix) || prefix.len() + c.serial.len() >= 256 {
        return None;
    }
    let mut preset = c.clone();
    // SteamVR does not normally declare the skeleton level in the input
    // profile. Only the known Index hardware family warrants Partial.
    let index = &super::controllers::INDEX;
    let known_index = c.controller_type == index.controller_type
        && c.manufacturer == index.manufacturer
        && c.model == index.hands[c.side].model_number
        && c.render == index.hands[c.side].render_model;
    preset.tracking.get_or_insert(i32::from(known_index));
    Some(preset)
}

pub(super) fn prepare(
    dir: &Path,
    runtime: &Path,
    config: &Path,
    requested: &str,
    states: &mut [FusionState; 2],
) -> Option<Plan> {
    let available = learn_assets::presets(runtime, config);
    let filter = (requested != "auto").then_some(requested);
    if filter.is_some_and(|id| !available.iter().any(|p| p.id == id)) {
        *states = [FusionState::Unavailable; 2];
        return None;
    }
    resolve(dir, runtime, config, states, &available, filter)
}

fn resolve(
    dir: &Path,
    runtime: &Path,
    config: &Path,
    states: &mut [FusionState; 2],
    available: &[super::FusionPreset],
    filter: Option<&str>,
) -> Option<Plan> {
    let candidates = candidates(dir, runtime, config, filter);
    let mut devices = [None, None];
    let mut presets = [false; 2];
    for c in &candidates {
        if available.iter().any(|p| p.id == c.controller_type)
            && let Some(layout) = ready_preset(c)
        {
            devices[c.side] = Some(layout);
            presets[c.side] = true;
            continue;
        }
        let observed = observation(dir, c);
        let result = observed
            .as_ref()
            .ok_or("waiting_for_controller")
            .and_then(|o| reconcile(c, o));
        let report = Evidence {
            version: 1,
            assets: c,
            observation: observed.as_ref(),
            resolved: result.as_ref().ok(),
            status: result.as_ref().err().copied().unwrap_or("verified"),
        };
        if let Err(e) = crate::settings::persist(&report, &dir.join(format!("{}.json", c.serial))) {
            eprintln!("Unable to save controller observations: {e}");
        }
        if states[c.side] == FusionState::Missing {
            states[c.side] = if observed.is_some() {
                FusionState::Incompatible
            } else {
                FusionState::Learning
            };
        }
        devices[c.side] = result.ok();
    }
    let common = devices.iter().flatten().next()?;
    if candidates.iter().any(|c| {
        c.controller_type != common.controller_type
            || c.root != common.root
            || c.input_profile != common.input_profile
            || c.dashboard != common.dashboard
            || c.primary_input != common.primary_input
            || c.pointer_pose != common.pointer_pose
    }) {
        for c in &candidates {
            if matches!(
                states[c.side],
                FusionState::Incompatible | FusionState::Learning | FusionState::Missing
            ) {
                states[c.side] = FusionState::Ambiguous;
            }
        }
        return None;
    }
    let resources = format!("drivers/{}/resources", common.root);
    Some(Plan {
        devices,
        resources,
        presets,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inspect(dir: &Path, runtime: &Path, config: &Path) -> Option<Plan> {
        resolve(
            dir,
            runtime,
            config,
            &mut [FusionState::Missing; 2],
            &[],
            None,
        )
    }

    const RECORD: &str = concat!(
        "PSVRP_OBS_V1\tLHR-X7\nproperty\ttype\texample_pad\nproperty\trole\t1\n",
        "property\tmodel\tExample A\nproperty\taxis0\t2\nproperty\taxis1\t1\n",
        "component\tbutton\t/input/lever/click\ncomponent\tscalar\t/input/lever/value\n",
        "component\taxis\t/input/nub/x\ncomponent\taxis\t/input/nub/y\n",
        "component\tbutton\t/input/unknown/click\ncomponent\thaptic\t/output/buzz\n",
    );

    #[test]
    fn first_launch_uses_installed_presets_and_never_substitutes_a_different_type() -> io::Result<()>
    {
        super::super::tests::with_user_fixture(|root| {
            learn_assets::tests::fixture(root)?;
            let cache = root.join("cache");
            for id in ["auto", "example_pad"] {
                let mut states = [FusionState::Missing; 2];
                let plan = prepare(&cache, root, root, id, &mut states)
                    .expect("available on first launch");
                assert_eq!(plan.presets, [true, false]);
                let c = plan.devices[0].as_ref().unwrap();
                assert_eq!(c.serial, "LHR-X7");
                assert_eq!(c.tracking, Some(0));
                assert_eq!(c.components.len(), 10);
                assert_eq!(c.grip, [0.01, 0.02, 0.03]);
                assert!(plan.devices[1].is_none());
                assert!(!cache.exists());
            }
            let mut states = [FusionState::Missing; 2];
            assert!(prepare(&cache, root, root, "not_installed", &mut states).is_none());
            assert_eq!(states, [FusionState::Unavailable; 2]);
            assert!(!cache.exists());

            // A profile without a registration prefix cannot be reserved
            // until the real driver supplies the missing identity metadata.
            let path = root.join("drivers/example/resources/input/custom_profile.json");
            let mut profile = super::super::read_json(&path)?;
            profile["simulation_settings"]
                .as_object_mut()
                .unwrap()
                .remove("left_registered_device_type");
            fs::write(path, profile.to_string())?;
            let mut states = [FusionState::Missing; 2];
            assert!(prepare(&cache, root, root, "auto", &mut states).is_none());
            assert_eq!(states, [FusionState::Learning, FusionState::Missing]);
            fs::write(
                cache.join("LHR-X7.tsv"),
                format!("{RECORD}property\tregistered\tfixture/demoLHR-X7\n"),
            )?;
            let plan = prepare(&cache, root, root, "auto", &mut [FusionState::Missing; 2]).unwrap();
            assert_eq!(plan.presets, [false, false]);
            assert_eq!(
                plan.devices[0]
                    .as_ref()
                    .unwrap()
                    .registered_prefix
                    .as_deref(),
                Some("fixture/demo")
            );
            Ok(())
        })
    }

    #[test]
    fn first_attachment_and_cold_replay() -> io::Result<()> {
        super::super::tests::with_user_fixture(|root| {
            learn_assets::tests::fixture(root)?;
            let cache = root.join("cache");
            let session = root.join("session");
            fs::create_dir(&session)?;
            let mut selected = super::super::fusion::Selection::detect(true, true, true, root);
            assert!(resolve(&cache, root, root, &mut selected.states, &[], None).is_none());
            assert_eq!(
                selected.states,
                [FusionState::Learning, FusionState::Missing]
            );
            assert_eq!(selected.environment().count(), 0);
            let record = cache.join("LHR-X7.tsv");
            fs::write(&record, RECORD)?;
            let mut selected = super::super::fusion::Selection::detect(true, true, true, root);
            let plan = resolve(&cache, root, root, &mut selected.states, &[], None).unwrap();
            let profile = plan.profile();
            assert_eq!(profile.controller_type, "example_pad");
            assert_eq!(profile.dashboard.primary_input, "/input/lever");
            let staged = plan.stage(&session)?;
            assert!(staged[1].is_none());
            selected.apply_layout(
                &profile,
                staged
                    .each_ref()
                    .map(|s| s.as_ref().map(|(serial, _)| serial.clone())),
                plan.presets,
            );
            assert_eq!(
                selected.states,
                [FusionState::Learned, FusionState::Missing]
            );
            assert_eq!(
                selected.environment().collect::<Vec<_>>(),
                [
                    ("PSVRP_FUSION_LEFT", Path::new("LHR-X7")),
                    ("PSVRP_FUSION_LEFT_PROFILE", Path::new("learned")),
                ]
            );
            selected.reject_learned();
            assert_eq!(
                selected.states,
                [FusionState::Incompatible, FusionState::Missing]
            );
            assert_eq!(selected.environment().count(), 0);
            let (serial, file) = staged[0].as_ref().unwrap();
            assert_eq!(serial, "LHR-X7");
            let text = fs::read_to_string(file)?;
            assert!(text.contains("axes\t2\t1\ninputs\t0\t/output/buzz\t0.72\t0.41\n"));
            assert!(text.contains("component\t/input/unknown/click\tbutton\t1\tnone\n"));
            assert!(!text.contains("/input/curl/one"));
            fs::write(
                &record,
                format!("{RECORD}component\tskeleton\t/input/skeleton/left\t1\n"),
            )?;
            let updated = inspect(&cache, root, root).unwrap();
            assert_eq!(updated.devices[0].as_ref().unwrap().tracking, Some(1));
            // Reject a stale cached serial once the paired entry disappears.
            fs::remove_file(root.join("lighthouse/paired/config.json"))?;
            assert!(inspect(&cache, root, root).is_none());
            Ok(())
        })
    }

    #[test]
    fn reject_wrong_and_partial_observations() -> io::Result<()> {
        super::super::tests::with_user_fixture(|root| {
            learn_assets::tests::fixture(root)?;
            for bad in [
                RECORD.replace("LHR-X7", "LHR-X8"),
                RECORD.replace("example_pad", "other"),
                RECORD.replace("Example A", "other"),
                RECORD.replace("role\t1", "role\t2"),
                RECORD.replace("/nub/y", "/other/y"),
                RECORD.replace("/nub/x", "/psvrp_move/x"),
                RECORD.replace("button\t/input/lever", "scalar\t/input/lever"),
                RECORD.replace("unknown", ".."),
                format!("{RECORD}component\tskeleton\t/input/skeleton/right\t1\n"),
                format!("{RECORD}property\ttype\texample_pad\n"),
                format!("{RECORD}property\taxis0\t12\n"),
                "a".repeat(32769),
            ] {
                fs::write(root.join("LHR-X7.tsv"), bad)?;
                assert!(inspect(root, root, root).is_none());
            }
            Ok(())
        })
    }

    #[test]
    #[ignore = "uses locally installed Vive resources with synthetic controller declarations"]
    fn installed_shared_models() -> io::Result<()> {
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
        let (runtime, _) = super::super::read_registry(&local)?;
        super::super::tests::with_user_fixture(|root| {
            let driver = root.join("test-driver");
            super::super::fusion_profile::fixture(root, &driver)?;
            let config = root.join("config");
            for (side, hand) in HANDS.iter().enumerate() {
                let paired = config.join("lighthouse").join(hand);
                fs::create_dir_all(&paired)?;
                let serial = format!("LHR-FAKE{side}");
                let device = serde_json::json!({
                    "device_class":"controller", "manufacturer":"HTC",
                    "model_number":"VIVE Controller Pro MV", "device_serial_number":serial,
                    "render_model":"vr_controller_vive_1_5"
                });
                fs::write(paired.join("config.json"), device.to_string())?;
                let mut data = format!(
                    "PSVRP_OBS_V1\t{serial}\nproperty\ttype\tvive_controller\nproperty\trole\t{}\n",
                    side + 1
                );
                for path in [
                    "trigger/click",
                    "system/click",
                    "application_menu/click",
                    "grip/click",
                    "trackpad/click",
                    "trackpad/touch",
                ] {
                    writeln!(data, "component\tbutton\t/input/{path}").unwrap();
                }
                data.push_str("component\taxis\t/input/trackpad/x\ncomponent\taxis\t/input/trackpad/y\ncomponent\tscalar\t/input/trigger/value\ncomponent\thaptic\t/output/haptic\n");
                fs::write(root.join(format!("{serial}.tsv")), data)?;
            }
            assert!(learn_assets::discover(&runtime, &config).is_empty());
            let plan = inspect(root, &runtime, &config).expect("shared controller models");
            for c in plan.devices.iter().map(|c| c.as_ref().unwrap()) {
                assert!(c.shared_model);
                assert_eq!(render_model(c), "vr_controller_vive_1_5");
                assert_eq!(c.components.len(), 9);
                assert_eq!(c.tracking, Some(0));
                assert!(c.components.iter().all(|s| !s.role.starts_with("stick_")));
                assert!(layout(c).unwrap().contains("\tvr_controller_vive_1_5\t"));
            }
            super::super::fusion_profile::stage(
                &runtime,
                &driver,
                &plan.profile(),
                None,
                [true, true],
            )?;
            Ok(())
        })
    }

    #[test]
    #[ignore = "reads paired controllers and writes local comparisons under target"]
    fn export_comparison() -> io::Result<()> {
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
        let (runtime, paths) = super::super::read_registry(&local)?;
        let config = Path::new(paths["config"][0].as_str().unwrap());
        let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/controller-comparison");
        fs::create_dir_all(&out)?;
        let dir = std::env::var_os("PSVRP_TEST_OBSERVATIONS")
            .map(PathBuf::from)
            .unwrap_or_else(|| local.join("PSVRP-Pro/steamvr/controller-learning-v1"));
        let candidates = candidates(&dir, &runtime, config, None);
        assert!(!candidates.is_empty());
        for c in candidates {
            let side = HANDS[c.side];
            let observed = observation(&dir, &c);
            let mut preview = c.clone();
            // Parser needs a numeric level. Estimated in the offline preview
            // is only a placeholder; the JSON retains null for missing data.
            if preview.tracking.is_none() {
                println!("{side}: tracking unknown in assets");
                preview.tracking = Some(0)
            }
            fs::write(
                out.join(format!("{side}-assets.tsv")),
                layout(&preview).unwrap(),
            )?;
            let result = observed
                .as_ref()
                .ok_or("waiting_for_controller")
                .and_then(|o| reconcile(&c, o));
            let report = Evidence {
                version: 1,
                assets: &c,
                observation: observed.as_ref(),
                resolved: result.as_ref().ok(),
                status: result.as_ref().err().copied().unwrap_or("verified"),
            };
            println!("{side}: {}", report.status);
            crate::settings::persist(&report, &out.join(format!("{side}.json")))?;
            if let Ok(v) = result {
                fs::write(out.join(format!("{side}-runtime.tsv")), layout(&v).unwrap())?;
            }
        }
        Ok(())
    }
}
