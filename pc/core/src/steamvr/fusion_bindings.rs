//! Mirror selected gesture bindings onto active fused Index controllers.
//! SteamVR owns the active selection and all original bindings.
mod activity;
pub(super) mod bridge;
use super::{
    FusionState,
    fusion_profile::binding_uri,
    paired::{DASH, OLD as HANDS, TYPE},
};
use crate::settings::persist;
use activity::Saves;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, Instant, SystemTime},
};

const SIDES: [&str; 2] = ["left", "right"];
const INDEX: &str = "knuckles";
const REFERER: &str = "http://127.0.0.1:27062/dashboard/controllerbinding.html";
const INPUT: &str = "http://127.0.0.1:27062/input";

fn invalid() -> io::Error {
    io::Error::other("incompatible SteamVR gesture binding")
}

pub(super) fn supported(app: &str) -> bool {
    app == DASH
        || !app.is_empty()
            && !app.starts_with("openvr.")
            && !app.starts_with("steam.overlay.")
            && app != "steam.client"
            && app
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn checked(binding: &Value, app: &str, controller: &str) -> io::Result<()> {
    if !supported(app)
        || binding["app_key"] != app
        || binding["controller_type"] != controller
        || !binding["bindings"].is_object()
    {
        return Err(invalid());
    }
    Ok(())
}

// Both controller modes expose raw pinch edges. The older module paths
// participate in Dashboard arbitration and can lose clicks without gaze.
fn raw_pinch(side: usize, key: &str) -> Option<&'static str> {
    match (side, key) {
        (0, "/input/psvrp_left_pinch") | (1, "/input/psvrp_pinch") => {
            Some("/input/psvrp_index_pinch")
        }
        (0, "/input/psvrp_left_scroll_lock") | (1, "/input/psvrp_scroll_lock") => {
            Some("/input/psvrp_middle_pinch")
        }
        _ => None,
    }
}

fn merge(profile: &Value, actions: &Value, base: &Value, edits: &[Value; 2]) -> io::Result<Value> {
    if actions["category"] != "steamvr_input" {
        return Err(invalid());
    }
    compose(profile, Some(actions), base, edits)
}

// Before vrserver starts there is no action manifest available. The staged
// Dashboard and live drafts still use the same path translation and filtering.
fn compose(
    profile: &Value,
    actions: Option<&Value>,
    base: &Value,
    edits: &[Value; 2],
) -> io::Result<Value> {
    let app = base["app_key"].as_str().ok_or_else(invalid)?;
    let kind = profile["controller_type"].as_str().ok_or_else(invalid)?;
    checked(base, app, kind)?;
    if (actions.is_some() && kind != INDEX) || (actions.is_none() && app != DASH) {
        return Err(invalid());
    }
    let mut result = base.clone();
    if app == DASH {
        // A personal Index copy can have been saved from a previous preview.
        // Keep physical trigger routing, but take gestures only from the pair.
        for group in result["bindings"]
            .as_object_mut()
            .ok_or_else(invalid)?
            .values_mut()
        {
            if let Some(sources) = group.get_mut("sources").and_then(Value::as_array_mut) {
                sources.retain(|source| {
                    !source["path"].as_str().is_some_and(|path| {
                        path.contains("/input/psvrp_") && !path.ends_with("/input/psvrp_primary")
                    })
                });
            }
        }
    }
    for i in if app == DASH { [1, 0] } else { [0, 1] } {
        let edit = &edits[i];
        if edit.is_null() {
            continue;
        }
        checked(edit, app, HANDS[i])?;
        let side = SIDES[i];
        let root = format!("/user/hand/{side}");
        for (set, group) in edit["bindings"].as_object().ok_or_else(invalid)? {
            if !group.is_object() || group["chords"].as_array().is_some_and(|v| !v.is_empty()) {
                return Err(invalid());
            }
            let Some(sources) = group.get("sources") else {
                continue;
            };
            for source in sources.as_array().ok_or_else(invalid)? {
                if source["mode"] == "none" {
                    continue;
                }
                let inputs = source["inputs"].as_object().ok_or_else(invalid)?;
                if inputs.is_empty() {
                    continue;
                }
                let key = source["path"]
                    .as_str()
                    .and_then(|s| s.strip_prefix(&root))
                    .filter(|p| p.starts_with("/input/psvrp_"))
                    .ok_or_else(invalid)?;
                // Dashboard pinches are gated by laser ownership. Game
                // bindings use the raw edges independently of that arbitration.
                let target = if app == DASH {
                    key
                } else {
                    raw_pinch(i, key).unwrap_or(key)
                };
                if app == DASH && profile["input_source"][key].is_null() {
                    // A saved binding can reference a disabled module.
                    continue;
                }
                for path in [key, target] {
                    let input = &profile["input_source"][path];
                    if !input.is_object() || input.get("side").is_some_and(|v| v != side) {
                        return Err(invalid());
                    }
                }
                if let Some(actions) = actions {
                    let action_set = actions["action_sets"]
                        .as_array()
                        .ok_or_else(invalid)?
                        .iter()
                        .find(|v| {
                            v["name"]
                                .as_str()
                                .is_some_and(|name| name.eq_ignore_ascii_case(set))
                        })
                        .ok_or_else(invalid)?;
                    let allowed = action_set["actions"].as_array().ok_or_else(invalid)?;
                    for input in inputs.values() {
                        let out = input["output"].as_str().ok_or_else(invalid)?;
                        if !out
                            .to_ascii_lowercase()
                            .starts_with(&format!("{set}/in/").to_ascii_lowercase())
                            || !allowed.iter().any(|a| {
                                a["name"]
                                    .as_str()
                                    .is_some_and(|s| s.eq_ignore_ascii_case(out))
                            })
                        {
                            return Err(invalid());
                        }
                    }
                }
                let mut translated = source.clone();
                translated["path"] = json!(format!("{root}{target}"));
                if app == DASH
                    && source["mode"] == "scroll"
                    && key == ["/input/psvrp_left_move", "/input/psvrp_move"][i]
                {
                    // The fusion driver supplies already processed scroll axes.
                    let axis = match set.as_str() {
                        "/actions/scroll_smooth" => Some("smooth"),
                        "/actions/scroll_discrete" => Some("steps"),
                        _ => None,
                    };
                    if let (Some(axis), Some(output)) =
                        (axis, source["inputs"]["scroll"]["output"].as_str())
                    {
                        translated = json!({"path":format!("{root}/input/psvrp_{axis}"),
                            "mode":"joystick","inputs":{"position":{"output":output}}});
                    }
                }
                let list = result["bindings"]
                    .as_object_mut()
                    .ok_or_else(invalid)?
                    .entry(set)
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
                    .ok_or_else(invalid)?
                    .entry("sources")
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
                    .ok_or_else(invalid)?;
                if !list.contains(&translated) {
                    list.push(translated);
                }
            }
        }
    }
    Ok(result)
}

struct Steam {
    agent: ureq::Agent,
    input: String,
}

impl Steam {
    fn local() -> Self {
        let config = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(2)))
            .build();
        Self {
            agent: config.into(),
            input: INPUT.into(),
        }
    }

    fn get(&self, path: &str, params: &[(&str, &str)]) -> io::Result<Value> {
        let mut res = self
            .agent
            .get(format!("{}/{path}.json", self.input))
            .header("Referer", REFERER)
            .query_pairs(params.iter().copied())
            .call()
            .map_err(io::Error::other)?;
        let bytes = res
            .body_mut()
            .with_config()
            .limit(8 * 1024 * 1024)
            .read_to_vec()
            .map_err(io::Error::other)?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    fn actions(&self, app: &str) -> io::Result<Value> {
        self.get("getactions", &[("app_key", app)])
    }

    fn load(&self, app: &str, kind: &str, uri: &str) -> io::Result<Value> {
        let mut response = self.get(
            "loadbindingfromurl",
            &[
                ("app_key", app),
                ("controller_type", kind),
                ("binding_url", uri),
            ],
        )?;
        if response["success"] != true
            || response["app_key"] != app
            || response["controller_type"] != kind
        {
            return Err(invalid());
        }
        if kind == TYPE && response["save_type"] == "autosave" {
            return Err(io::Error::other(
                "SteamVR hand binding is still an autosave",
            ));
        }
        let binding = response["binding_config"].take();
        checked(&binding, app, kind)?;
        Ok(binding)
    }

    fn select_index(&self, app: &str, uri: &str) -> io::Result<()> {
        let data = json!({"app_key":app,"controller_type":INDEX,"url":uri});
        self.agent
            .post(format!("{}/selectconfig.action", self.input))
            .header("Referer", REFERER)
            .header("Content-Type", "application/json")
            .send(data.to_string())
            .map_err(io::Error::other)?;
        // The web helper acknowledges before vrserver switches the action map.
        for delay in [200, 400, 800] {
            thread::sleep(Duration::from_millis(delay));
            if self.actions(app)?["current_binding_url"][INDEX] == uri {
                return Ok(());
            }
        }
        Err(io::Error::other(
            "SteamVR did not confirm the selected binding",
        ))
    }
}

// Only CurrentURL counts. An inactive AutosaveURL may be months old.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Selection {
    #[default]
    Default,
    Reconcile,
    Live(Value),
    Draft(String, Option<SystemTime>),
    Imported,
    Saved(String, Option<SystemTime>),
}

type Choices = BTreeMap<String, Selection>;

fn choices(settings: &Value, imports: &Value) -> Choices {
    let mut result = Choices::new();
    for (app, section) in settings.as_object().into_iter().flatten() {
        if !supported(app) {
            continue;
        }
        if imports[app].is_string() {
            result.insert(app.clone(), Selection::Imported);
        }
        for (key, value) in section.as_object().into_iter().flatten() {
            let Some(prefix) = key.strip_suffix("_CurrentURL_steamvrinput") else {
                continue;
            };
            if !prefix
                .rsplit_once('_')
                .is_some_and(|(kind, _)| kind == TYPE)
            {
                continue;
            }
            let Some(uri) = value.as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let selection = if section[format!("{prefix}_AutosaveURL_steamvrinput")] == uri {
                Selection::Draft(uri.to_owned(), None)
            } else {
                Selection::Saved(uri.to_owned(), None)
            };
            result.insert(app.clone(), selection);
        }
    }
    result
}

// The editor now saves one file. Keep per-hand snapshots in the existing
// cache so a partial fusion session never writes the other hand onto Index.
fn split_edit(app: &str, binding: &Value, fused: [bool; 2]) -> io::Result<[Value; 2]> {
    checked(binding, app, TYPE)?;
    let mut edits = [Value::Null, Value::Null];
    for (set, group) in binding["bindings"].as_object().ok_or_else(invalid)? {
        if !group.is_object() || group["chords"].as_array().is_some_and(|v| !v.is_empty()) {
            return Err(invalid());
        }
        let Some(sources) = group.get("sources") else {
            continue;
        };
        for source in sources.as_array().ok_or_else(invalid)? {
            if source["mode"] == "none"
                || source["inputs"].as_object().is_some_and(|v| v.is_empty())
            {
                continue;
            }
            let path = source["path"].as_str().ok_or_else(invalid)?;
            let side = path
                .strip_prefix("/user/hand/")
                .and_then(|p| p.split_once('/'))
                .ok_or_else(invalid)?
                .0;
            let i = SIDES.iter().position(|s| *s == side).ok_or_else(invalid)?;
            if !fused[i] {
                continue;
            }
            if edits[i].is_null() {
                edits[i] = json!({"app_key":app,"controller_type":HANDS[i],"bindings":{}});
            }
            let list = &mut edits[i]["bindings"][set]["sources"];
            if list.is_null() {
                *list = json!([]);
            }
            list.as_array_mut().unwrap().push(source.clone());
        }
    }
    Ok(edits)
}

fn dashboard_file(input: &Path) -> io::Result<PathBuf> {
    let profile = read(&input.join("gestures_profile.json"))?;
    let file = profile["default_bindings"]
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .find(|v| v["app_key"] == DASH)
        .and_then(|v| v["binding_url"].as_str())
        .filter(|s| s.starts_with("gestures_") && !s.contains(['/', '\\', ':']))
        .ok_or_else(invalid)?;
    Ok(input.join(file))
}

fn dashboard_default(input: &Path) -> io::Result<Value> {
    read(&dashboard_file(input)?)
}

pub(super) fn stage_dashboard(
    input: &Path,
    config: Option<&Path>,
    profile: &Value,
    base: &Value,
    fused: [bool; 2],
) -> io::Result<Value> {
    if let Some(config) = config.filter(|_| profile["controller_type"] == INDEX) {
        let settings = match read(&config.join("steamvr.vrsettings")) {
            Ok(data) => data,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Value::Null,
            Err(_) => return Ok(base.clone()),
        };
        let selected = choices(&settings, &Value::Null).remove(DASH);
        let pair = match selected {
            Some(Selection::Saved(ref uri, _))
                if uri.starts_with("file:")
                    && uri.rsplit('/').next()
                        == dashboard_file(input)?.file_name().and_then(|n| n.to_str()) =>
            {
                Some(dashboard_default(input)?)
            }
            Some(Selection::Saved(uri, _) | Selection::Draft(uri, _)) => {
                // Never fill holes in a personal binding with template actions.
                // An uncached selection can be resolved after SteamVR starts.
                super::paired::cached(config, DASH, TYPE, &uri)
            }
            _ => Some(dashboard_default(input)?),
        };
        let Some(pair) = pair else {
            return Ok(base.clone());
        };
        // A stale personal item must not disable the entire fused controller.
        return Ok(split_edit(DASH, &pair, fused)
            .and_then(|edits| compose(profile, None, base, &edits))
            .unwrap_or_else(|_| base.clone()));
    }
    let mut edits = [Value::Null, Value::Null];
    for (i, file) in ["menu.json", "laser.json"].into_iter().enumerate() {
        if fused[i] {
            edits[i] = read(&input.join(file))?;
        }
    }
    compose(profile, None, base, &edits)
}

// Saved Workshop items can be updated under an unchanged URL. Observe the
// local cache only; never poll SteamVR's web service for unchanged bindings.
fn workshop_stamp(config: &Path, uri: &str) -> Option<SystemTime> {
    let id = uri
        .strip_prefix("vr-input-workshop://")?
        .parse::<u64>()
        .ok()?;
    let dir = config
        .parent()?
        .join("steamapps/workshop/content/250820")
        .join(id.to_string());
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            meta.is_file().then(|| meta.modified().ok()).flatten()
        })
        .max()
}

fn refresh_stamp(config: &Path, upload: Option<&Path>, selection: &mut Selection) {
    match selection {
        Selection::Saved(uri, stamp) => *stamp = workshop_stamp(config, uri),
        Selection::Draft(_, stamp) => {
            *stamp = upload.and_then(|p| fs::metadata(p).ok()?.modified().ok())
        }
        _ => {}
    }
}

// A confirmed upload plus a fresh local file needs only a short settling
// period. On startup or without positive evidence, retain the old delay.
const FALLBACK: Duration = Duration::from_secs(10);
const SETTLE: Duration = Duration::from_millis(200);
const POLL: Duration = Duration::from_millis(100);

#[derive(Default)]
struct Pending {
    observed: Choices,
    applied: Choices,
    changed: Option<Instant>,
}

impl Pending {
    fn observe(&mut self, current: Choices, wrote_settings: bool, now: Instant) {
        if wrote_settings || self.observed != current {
            self.observed = current;
            self.changed = Some(now);
        }
    }

    fn ready(&mut self, now: Instant, saves: &Saves) -> Option<(String, Selection)> {
        let quiet = now.duration_since(self.changed?);
        if quiet < SETTLE || saves.busy() {
            return None;
        }
        let mut waiting = false;
        for app in self.observed.keys().chain(self.applied.keys()) {
            let selection = self.observed.get(app).cloned().unwrap_or_default();
            let previous = self.applied.get(app).cloned().unwrap_or_default();
            if selection != previous {
                // Never fall back to the Workshop cache for an autosave:
                // rapid edits can leave it one or more revisions behind.
                if (quiet < FALLBACK || matches!(selection, Selection::Draft(..)))
                    && !saves.confirmed(app, &selection, now)
                {
                    // An unconfirmed draft needs a new signal, not a timer.
                    waiting |= !matches!(selection, Selection::Draft(..));
                    continue;
                }
                return Some((app.clone(), selection));
            }
        }
        if !waiting {
            self.changed = None;
        }
        None
    }

    fn finish(&mut self, app: String, selection: Selection) {
        self.applied.insert(app, selection);
    }
}

fn read(path: &Path) -> io::Result<Value> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

struct Mirror {
    steam: Steam,
    config: PathBuf,
    upload: Option<PathBuf>,
    input: PathBuf,
    fused: [bool; 2],
}

impl Mirror {
    fn preview(&self, app: &str, binding: &Value, live: bool) -> io::Result<(String, String)> {
        // New content invalidates SteamVR's URL cache. Retries reuse the
        // same file and never overwrite an existing selection.
        let hash = ring::digest::digest(&ring::digest::SHA256, &serde_json::to_vec(binding)?);
        let revision: String = hash.as_ref()[..16]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let file = format!("fusion_game_{revision}.json");
        let path = self.input.join(&file);
        if !path.try_exists()? {
            persist(binding, &path)?;
        }
        let uri = binding_uri(&path)?;
        let preview = if live {
            read(&path)?
        } else {
            self.steam.load(app, INDEX, &uri)?
        };
        checked(&preview, app, INDEX)?;
        if preview["bindings"] != binding["bindings"] {
            return Err(invalid());
        }
        Ok((uri, file))
    }

    fn profile(&self, app: &str, file: Option<&str>) -> io::Result<()> {
        let path = self.input.join("fusion_profile.json");
        let mut profile = read(&path)?;
        let defaults = profile["default_bindings"]
            .as_array_mut()
            .ok_or_else(invalid)?;
        if defaults
            .iter()
            .find(|v| v["app_key"] == app)
            .and_then(|v| v["binding_url"].as_str())
            == file
        {
            return Ok(());
        }
        defaults.retain(|v| v["app_key"] != app);
        if let Some(file) = file {
            defaults.push(json!({"app_key":app,"binding_url":file}));
        }
        persist(&profile, &path)
    }

    fn sync(
        &self,
        app: &str,
        selection: &Selection,
        previous: &Value,
        stable: &impl Fn() -> bool,
    ) -> io::Result<Option<Value>> {
        let ensure_stable = || {
            if stable() {
                Ok(())
            } else {
                Err(io::Error::other("SteamVR binding changed during sync"))
            }
        };
        ensure_stable()?;
        let actions = self.steam.actions(app)?;
        let current = &actions["current_binding_url"];
        let selected = current[INDEX]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(invalid)?;
        if !supported(app) || actions["category"] != "steamvr_input" {
            return Err(invalid());
        }
        let dashboard = app == DASH;
        let live = matches!(selection, Selection::Live(_));
        let edits = match selection {
            Selection::Live(draft) => split_edit(app, draft, self.fused)?,
            Selection::Reconcile => return Err(invalid()),
            Selection::Draft(uri, stamp) => {
                if current[TYPE] != *uri || stamp.is_none() {
                    return Err(invalid());
                }
                let path = self.upload.as_deref().ok_or_else(invalid)?;
                let meta = fs::metadata(path)?;
                if meta.len() > 8 * 1024 * 1024 || Some(meta.modified()?) != *stamp {
                    return Err(invalid());
                }
                let draft = read(path)?;
                if draft["category"] != "steamvr_input" {
                    return Err(invalid());
                }
                split_edit(app, &draft, self.fused)?
            }
            Selection::Default if dashboard => {
                split_edit(app, &dashboard_default(&self.input)?, self.fused)?
            }
            Selection::Default => [Value::Null, Value::Null],
            Selection::Saved(uri, _) => {
                if current[TYPE] != *uri {
                    return Err(invalid());
                }
                ensure_stable()?;
                let local = dashboard
                    .then(|| super::paired::cached(&self.config, app, TYPE, uri))
                    .flatten();
                let binding = match local {
                    Some(value) => value,
                    None => self.steam.load(app, TYPE, uri)?,
                };
                split_edit(app, &binding, self.fused)?
            }
            Selection::Imported => {
                let imports = read(&self.input.join("gestures_imports.json"))?;
                let file = imports[app].as_str().ok_or_else(invalid)?;
                if !file.starts_with("gestures_")
                    || file.contains(['/', '\\', ':'])
                    || current[TYPE]
                        .as_str()
                        .and_then(|uri| uri.rsplit('/').next())
                        != Some(file)
                {
                    return Err(invalid());
                }
                split_edit(app, &read(&self.input.join(file))?, self.fused)?
            }
        };
        ensure_stable()?;
        let ours = previous["uri"] == selected;
        let unchanged = previous["edits"].as_array().is_some_and(|v| *v == edits);
        // Old merged files omitted explicit palm axes. Refresh our own
        // cached selection once, leaving manual Index selections alone.
        if !dashboard && unchanged && (!ours || previous["gesture_axes"] == true) {
            // Respect an explicit switch back to a stock or personal Index
            // binding. Do not continuously force our selection on the user.
            self.profile(
                app,
                if ours {
                    previous["file"].as_str()
                } else {
                    None
                },
            )?;
            return Ok(None);
        }
        if !dashboard && !ours && edits.iter().all(Value::is_null) {
            self.profile(app, None)?;
            return Ok(Some(Value::Null));
        }
        let base_uri = if ours {
            previous["base_uri"].as_str().ok_or_else(invalid)?
        } else {
            selected
        };
        // Avoid requesting a Workshop reload on every edit when the local
        // file still matches the last verified Index base.
        let staged =
            dashboard && base_uri == binding_uri(&self.input.join("fusion_dashboard.json"))?;
        if dashboard
            && base_uri
                .rsplit('/')
                .next()
                .is_some_and(|name| name.starts_with("fusion_game_"))
        {
            // A lost cache must never turn a generated preview into the physical base.
            return Err(invalid());
        }
        let cached = (ours || live || dashboard)
            .then(|| super::paired::cached(&self.config, app, INDEX, base_uri))
            .flatten()
            .filter(|b| dashboard || !ours || *b == previous["base"]);
        let mut base = match cached {
            _ if staged => read(&self.input.join("fusion_dashboard_base.json"))?,
            Some(base) => base,
            // Never start a Workshop load while the editor is saving.
            None if live && ours && !base_uri.starts_with("vr-input-workshop://") => {
                previous["base"].clone()
            }
            None if live => return Err(io::Error::other("no verified local Index base")),
            None => {
                ensure_stable()?;
                self.steam.load(app, INDEX, base_uri)?
            }
        };
        let profile = read(&self.input.join("fusion_profile.json"))?;
        if dashboard && !staged {
            super::fusion_profile::adapt_pointer(
                &mut base,
                &super::controllers::INDEX,
                self.fused,
                false,
            )?;
        }
        let mut merged = merge(&profile, &actions, &base, &edits)?;
        // Reuse the boot file only when it exactly matches this selection.
        // An empty Dashboard gesture map still needs the physical pointer.
        let (uri, file) = if staged
            && read(&self.input.join("fusion_dashboard.json"))?["bindings"] == merged["bindings"]
        {
            if selected == base_uri {
                return Ok(None);
            }
            (
                base_uri.to_owned(),
                Some("fusion_dashboard.json".to_owned()),
            )
        } else if !dashboard && merged == base {
            if live && base_uri.starts_with("vr-input-workshop://") {
                return Err(io::Error::other("defer Workshop restore until saved"));
            }
            (base_uri.to_owned(), None)
        } else {
            merged["name"] = json!(format!(
                "PSVRP + {}",
                base["name"].as_str().unwrap_or("Index")
            ));
            ensure_stable()?;
            let (uri, file) = self.preview(app, &merged, live || dashboard)?;
            (uri, Some(file))
        };
        if uri != selected {
            // Require a live PSVRP session and the raw pinch component on
            // every affected Index. A failed proxy can fall back to hand mode.
            ensure_stable()?;
            let devices = self.steam.get("getstate", &[])?;
            let list = devices["devices"].as_array().ok_or_else(invalid)?;
            if !list.iter().any(|v| v["controller_type"] == "psvrp_pro_hmd")
                || SIDES.iter().enumerate().any(|(i, side)| {
                    self.fused[i]
                        && !list.iter().any(|v| {
                            v["controller_type"] == INDEX
                                && v["side"] == *side
                                && v["components"].as_array().is_some_and(|c| {
                                    c.iter()
                                        .any(|x| x["path"] == "/input/psvrp_index_pinch/click")
                                })
                        })
                })
            {
                return Err(io::Error::other("Index fusion unavailable"));
            }
            ensure_stable()?;
            let fresh = self.steam.actions(app)?;
            for kind in [INDEX, TYPE] {
                // A first autosave can change the gesture URL before the
                // editor finishes uploading. The Index selection must match.
                if fresh["current_binding_url"][kind] != current[kind] && !(live && kind == TYPE) {
                    return Err(invalid());
                }
            }
            ensure_stable()?;
            let result = self
                .steam
                .select_index(app, &uri)
                .and_then(|()| self.profile(app, file.as_deref()));
            if let Err(e) = result {
                // Never undo a concurrent user selection.
                if stable()
                    && self
                        .steam
                        .actions(app)
                        .is_ok_and(|a| a["current_binding_url"][INDEX] == uri)
                    && stable()
                {
                    self.steam.select_index(app, selected)?;
                }
                return Err(e);
            }
        }
        Ok(Some(if file.is_some() {
            json!({"base_uri":base_uri,"base":base,"uri":uri,"file":file,"edits":edits,"gesture_axes":true})
        } else {
            Value::Null
        }))
    }
}

pub(super) struct Worker(Option<mpsc::Sender<()>>, Option<thread::JoinHandle<()>>);

impl Worker {
    pub(super) fn start(
        config: &Path,
        driver: &Path,
        states: [FusionState; 2],
        logs: PathBuf,
        mut inbox: Option<bridge::Inbox>,
    ) -> Option<Self> {
        let config = config.to_owned();
        let settings = config.join("steamvr.vrsettings");
        let input = driver.join("resources/input");
        let cache = driver.join("fusion_bindings.json");

        let fused = states.map(|s| {
            matches!(
                s,
                FusionState::Matched | FusionState::Preset | FusionState::Learned
            )
        });
        if !fused.contains(&true) {
            return None;
        }
        let (tx, rx) = mpsc::channel();
        let handle = thread::Builder::new()
            .name("fusion-bindings".into())
            .spawn(move || {
                let mirror = Mirror {
                    steam: Steam::local(),
                    config: config.clone(),
                    upload: activity::upload_file(&config),
                    input,
                    fused,
                };
                let mut saved = match read(&cache) {
                    Ok(data) if data.is_object() => data,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => json!({}),
                    _ => {
                        eprintln!("Invalid fusion binding cache");
                        return;
                    }
                };
                let mut pending = Pending::default();
                // Also reconcile a binding cleared while PSVRP was stopped.
                let imports = read(&mirror.input.join("gestures_imports.json")).unwrap_or_default();
                for app in saved
                    .as_object()
                    .unwrap()
                    .keys()
                    .filter(|app| supported(app))
                {
                    pending.applied.insert(app.clone(), Selection::Reconcile);
                }
                let mut last = None;
                let mut current = Choices::new();
                let mut dashboard_index = Value::Null;
                // The managed core has no stderr. Keep timing and outcomes
                // in the private session directory, never the body or URL.
                let trace = logs.join("psvrp_gesture_preview.txt");
                let report = |event: &str| {
                    use std::io::Write;
                    if let Ok(mut f) = fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&trace)
                    {
                        let ms = SystemTime::now()
                            .duration_since(SystemTime::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_millis();
                        let _ = writeln!(f, "{ms} {event}");
                    }
                };
                report(if inbox.is_some() {
                    "preview enabled"
                } else {
                    "preview unavailable"
                });
                let mut saves = Saves::new(logs, &config);
                let mut next_scan = Instant::now();
                while rx.recv_timeout(POLL) == Err(mpsc::RecvTimeoutError::Timeout) {
                    let now = Instant::now();
                    if inbox.as_mut().is_some_and(bridge::Inbox::poll) {
                        report("received gesture draft");
                    }
                    let activity = saves.poll(now);
                    let modified = || fs::metadata(&settings).and_then(|m| m.modified()).ok();
                    let Some(stamp) = modified() else {
                        last = None;
                        continue;
                    };
                    let wrote = last != Some(stamp);
                    // Watch new saves at full speed, but avoid walking every
                    // game's Workshop directory ten times per second at idle.
                    if !inbox.as_ref().is_some_and(bridge::Inbox::waiting)
                        && !wrote
                        && !activity
                        && pending.changed.is_none()
                        && now < next_scan
                    {
                        continue;
                    }
                    next_scan = now + Duration::from_secs(1);
                    if wrote {
                        let Ok(data) = read(&settings) else { continue };
                        if !data.is_object() || modified() != Some(stamp) {
                            continue;
                        }
                        current = choices(&data, &imports);
                        let index =
                            &data[DASH][super::controllers::INDEX.dashboard.current_binding];
                        if *index != dashboard_index {
                            dashboard_index = index.clone();
                            if *index != saved[DASH]["uri"] {
                                pending.applied.insert(DASH.into(), Selection::Reconcile);
                            }
                        }
                        last = Some(stamp);
                    }
                    for hands in current.values_mut() {
                        refresh_stamp(&config, mirror.upload.as_deref(), hands);
                    }
                    pending.observe(current.clone(), wrote || activity, now);
                    let preview = inbox.as_mut().and_then(bridge::Inbox::take);
                    if preview.is_none() && inbox.as_ref().is_some_and(bridge::Inbox::waiting) {
                        continue;
                    }
                    let live = preview.is_some();
                    let Some((app, hands)) = preview
                        .map(|v| {
                            (
                                v["app_key"].as_str().unwrap().to_owned(),
                                Selection::Live(v),
                            )
                        })
                        .or_else(|| pending.ready(now, &saves))
                    else {
                        continue;
                    };
                    let monitor = std::cell::RefCell::new(&mut saves);
                    let incoming = std::cell::RefCell::new(inbox.as_mut());
                    let interrupted = std::cell::Cell::new(false);
                    let stable = || {
                        // Latch interruption: a complete new save can arrive
                        // during one HTTP request and drain before the next.
                        if interrupted.get()
                            || incoming
                                .borrow_mut()
                                .as_deref_mut()
                                .is_some_and(bridge::Inbox::poll)
                            || (!live && monitor.borrow_mut().poll(Instant::now()))
                        {
                            interrupted.set(true);
                            return false;
                        }
                        if live {
                            return rx.try_recv() == Err(mpsc::TryRecvError::Empty);
                        }
                        let mut fresh = hands.clone();
                        refresh_stamp(&config, mirror.upload.as_deref(), &mut fresh);
                        fresh == hands
                            && modified() == Some(stamp)
                            && rx.try_recv() == Err(mpsc::TryRecvError::Empty)
                    };
                    // One attempt per stable revision. Do not race a new edit,
                    // retry in a tight loop, or resubmit after a lost reply.
                    match mirror.sync(&app, &hands, &saved[&app], &stable) {
                        Ok(Some(value)) => {
                            if value.is_null() {
                                saved.as_object_mut().unwrap().remove(&app);
                            } else {
                                saved[&app] = value;
                            }
                            if let Err(e) = persist(&saved, &cache) {
                                eprintln!("Saving fusion binding state: {e}");
                            }
                            let source = match hands {
                                Selection::Live(_) => "live preview",
                                Selection::Draft(..) => "autosave",
                                Selection::Saved(..) => "personal",
                                _ => "default",
                            };
                            report(&format!(
                                "applied {app} ({source}, {} ms)",
                                now.elapsed().as_millis()
                            ));
                        }
                        Ok(None) => report(&format!("unchanged {app}")),
                        Err(_) if !stable() => {
                            report(&format!("superseded {app}"));
                            last = None;
                            continue;
                        }
                        Err(e) if live => {
                            report(&format!("deferred {app}: {e}"));
                            continue;
                        }
                        Err(e) => report(&format!("failed {app}: {e}")),
                    }
                    if live {
                        // A preview never counts as a confirmed save. Reconcile
                        // against SteamVR even when the user reverts an edit.
                        pending.finish(app, Selection::Reconcile);
                        pending.changed = Some(Instant::now());
                    } else {
                        pending.finish(app, hands);
                    }
                }
            })
            .inspect_err(|e| eprintln!("Starting gesture binding monitor: {e}"))
            .ok()?;
        Some(Self(Some(tx), Some(handle)))
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.0.take();
        if let Some(handle) = self.1.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    const APP: &str = "steam.app.12345";
    const CLICK: &str = "/actions/main/in/grab";

    fn source(path: &str) -> Value {
        json!({"path":format!("/user/hand/left/input/{path}"),"mode":"button",
               "inputs":{"click":{"output":CLICK}}})
    }
    fn binding(kind: &str, sources: Value) -> Value {
        json!({"app_key":APP,"controller_type":kind,"bindings":{
            "/actions/main":{"sources":sources,"poses":[{"path":"/user/hand/left/pose/raw"}]}}})
    }
    fn actions() -> Value {
        json!({"category":"steamvr_input","action_sets":[{"name":"/actions/main",
            "actions":[{"name":CLICK},{"name":"/actions/main/in/drop"}]}]})
    }
    fn profile() -> Value {
        json!({"controller_type":INDEX,"input_source":{
            "/input/psvrp_left_pinch":{"side":"left"},"/input/psvrp_index_pinch":{}},
            "default_bindings":[{"app_key":"openvr.component.vrcompositor","binding_url":"fusion_dashboard.json"}]})
    }

    #[test]
    fn explicit_gesture_axes_do_not_modify_physical_stick_bindings() {
        let axis = |name: &str| {
            json!({"path":format!("/user/hand/left/input/{name}"),"mode":"joystick",
            "inputs":{"position":{"output":"/actions/main/in/move"}}})
        };
        let base = binding(INDEX, json!([axis("thumbstick")]));
        let mut actions = actions();
        actions["action_sets"][0]["actions"] = json!([{"name":"/actions/main/in/move"}]);
        let mut profile = profile();
        for name in [
            "psvrp_left_move",
            "psvrp_left_middle_pinch",
            "psvrp_left_index_pinch",
        ] {
            profile["input_source"][format!("/input/{name}")] =
                json!({"side":"left","type":"joystick"});
            let edits = [binding(HANDS[0], json!([axis(name)])), Value::Null];
            let merged = merge(&profile, &actions, &base, &edits).unwrap();
            assert_eq!(
                merged["bindings"]["/actions/main"]["sources"],
                json!([axis("thumbstick"), axis(name)])
            );
        }
        assert_eq!(
            merge(&profile, &actions, &base, &[Value::Null, Value::Null]).unwrap(),
            base
        );
    }
    #[test]
    fn selection_filters_and_gesture_validation() {
        let settings = json!({
            APP:{"psvrp_gestures_250820_CurrentURL_steamvrinput":"saved",
                 "psvrp_pro_right_250820_CurrentURL_steamvrinput":"right"},
            "steam.app.2":{"psvrp_gestures_250820_AutosaveURL_steamvrinput":"draft"},
            DASH:{"psvrp_gestures_250820_CurrentURL_steamvrinput":"menu"},
            "openvr.component.other":{"psvrp_gestures_250820_CurrentURL_steamvrinput":"ignored"},
            "steam.app.3":{"psvrp_gestures_250820_CurrentURL_legacy":"legacy"}
        });
        assert_eq!(
            choices(&settings, &Value::Null),
            BTreeMap::from([
                (APP.into(), Selection::Saved("saved".into(), None)),
                (DASH.into(), Selection::Saved("menu".into(), None))
            ])
        );
        let base = binding(INDEX, json!([source("a")]));
        let mut edits = [
            binding(HANDS[0], json!([source("psvrp_left_pinch")])),
            Value::Null,
        ];
        let merged = merge(&profile(), &actions(), &base, &edits).unwrap();
        assert_eq!(
            merged,
            binding(INDEX, json!([source("a"), source("psvrp_index_pinch")]))
        );
        assert_eq!(
            merged,
            merge(&profile(), &actions(), &merged, &edits).unwrap()
        );
        edits[0]["app_key"] = json!("steam.app.42");
        assert!(merge(&profile(), &actions(), &base, &edits).is_err());
        edits[0] = binding(HANDS[1], json!([source("psvrp_left_pinch")]));
        assert!(merge(&profile(), &actions(), &base, &edits).is_err());
        edits[0] = binding(HANDS[0], json!([source("psvrp_missing")]));
        assert!(merge(&profile(), &actions(), &base, &edits).is_err());
        edits[0] = binding(HANDS[0], json!([source("psvrp_index_pinch")]));
        edits[0]["bindings"]["/actions/main"]["sources"][0]["inputs"]["click"]["output"] =
            json!("/actions/main/in/unknown");
        assert!(merge(&profile(), &actions(), &base, &edits).is_err());
    }

    #[test]
    fn combined_save_routes_only_the_fused_sides() {
        let left = source("psvrp_left_pinch");
        let mut right = source("psvrp_index_pinch");
        right["path"] = json!("/user/hand/right/input/psvrp_index_pinch");
        let paired = binding(TYPE, json!([left, right]));
        let base = binding(INDEX, json!([source("a")]));
        let edits = split_edit(APP, &paired, [true, true]).unwrap();
        let merged = merge(&profile(), &actions(), &base, &edits).unwrap();
        let sources = &merged["bindings"]["/actions/main"]["sources"];
        assert_eq!(sources.as_array().unwrap().len(), 3);
        assert_eq!(sources[1], source("psvrp_index_pinch"));
        assert_eq!(sources[2], right);
        let one = split_edit(APP, &paired, [false, true]).unwrap();
        assert!(one[0].is_null());
        assert_eq!(one[1], edits[1]);
        assert!(split_edit(APP, &base, [true, true]).is_err());
    }

    #[test]
    fn dashboard_uses_the_selected_pair_even_when_all_swipes_are_removed() -> io::Result<()> {
        use super::super::{controllers, fusion_profile, paired};
        let root = std::env::temp_dir().join(format!("psvrp-dash-{}", std::process::id()));
        let config = root.join("config");
        let driver = root.join("driver");
        let input = driver.join("resources/input");
        let runtime = root.join("runtime");
        let workshop = root.join("steamapps/workshop/content/250820/42");
        fs::create_dir_all(&config)?;
        fs::create_dir_all(&workshop)?;
        fusion_profile::fixture(&runtime, &driver)?;
        paired::prepare(&driver, &config)?;
        let default = dashboard_default(&input)?;
        let mut personal = default.clone();
        let system = "/actions/system";
        let list = personal["bindings"][system]["sources"]
            .as_array_mut()
            .unwrap();
        assert_eq!(list.len(), 4);
        list.retain(|s| s["path"].as_str().unwrap().starts_with("/user/hand/left/"));
        let item = workshop.join("binding.bin");
        persist(&personal, &item)?;
        persist(
            &json!({DASH:{"psvrp_gestures_250820_CurrentURL_steamvrinput":"vr-input-workshop://42"}}),
            &config.join("steamvr.vrsettings"),
        )?;
        let stage = || {
            fusion_profile::stage(
                &runtime,
                &driver,
                &controllers::INDEX,
                Some(&config),
                [true; 2],
            )?;
            read(&input.join("fusion_dashboard.json"))
        };
        let boot = stage()?;
        assert_eq!(
            boot["bindings"][system]["sources"],
            personal["bindings"][system]["sources"]
        );
        assert_eq!(
            boot["bindings"][system]["sources"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let base = read(&input.join("fusion_dashboard_base.json"))?;
        let profile = read(&input.join("fusion_profile.json"))?;
        assert!(
            base["bindings"][system]["sources"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(boot.to_string().contains("/input/psvrp_left_pinch"));
        assert!(!boot.to_string().contains("/input/psvrp_index_pinch"));
        assert!(boot.to_string().contains("/input/psvrp_smooth"));
        let mut changed = personal.clone();
        changed["bindings"][system]["sources"] = json!([]);
        persist(&changed, &item)?;
        let cleared = stage()?;
        assert_eq!(cleared["bindings"][system], base["bindings"][system]);
        assert_eq!(
            cleared["bindings"]["/actions/lasermouse"],
            boot["bindings"]["/actions/lasermouse"]
        );
        changed["bindings"] = json!({});
        persist(&changed, &item)?;
        assert_eq!(stage()?, base);
        assert_eq!(
            compose(&profile, None, &boot, &[Value::Null, Value::Null])?,
            base
        );
        let right_only = split_edit(DASH, &default, [false, true])?;
        let right = compose(&profile, None, &base, &right_only)?;
        assert_eq!(
            right["bindings"][system]["sources"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert!(right.to_string().contains("psvrp_right_swipe_down"));
        assert!(!right.to_string().contains("/input/psvrp_swipe_down"));
        assert_eq!(dashboard_default(&input)?, default);
        fs::remove_dir_all(root)
    }

    #[test]
    #[ignore = "replay local paired Dashboard selection and getactions snapshot in an isolated driver"]
    fn offline_dashboard() -> io::Result<()> {
        let lab = PathBuf::from(std::env::var_os("PSVRP_DASHBOARD_FIXTURES").unwrap());
        let driver = lab.join("driver");
        let input = driver.join("resources/input");
        let runtime = PathBuf::from(std::env::var_os("PSVRP_DASHBOARD_RUNTIME").unwrap());
        super::super::paired::prepare(&driver, &lab.join("config"))?;
        super::super::fusion_profile::stage(
            &runtime,
            &driver,
            &super::super::controllers::INDEX,
            Some(&lab.join("config")),
            [true; 2],
        )?;
        let base = read(&input.join("fusion_dashboard_base.json"))?;
        let profile = read(&input.join("fusion_profile.json"))?;
        let actions = read(&lab.join("actions.json"))?;
        let draft = read(&lab.join("personal.json"))?;
        let apply = |v: &Value| merge(&profile, &actions, &base, &split_edit(DASH, v, [true; 2])?);
        let result = apply(&draft)?;
        assert_eq!(result, read(&input.join("fusion_dashboard.json"))?);
        assert_ne!(result, base);
        let mut cleared = draft.clone();
        cleared["bindings"] = json!({});
        assert_eq!(apply(&cleared)?, base);
        persist(
            &apply(&dashboard_default(&input)?)?,
            &lab.join("reset.json"),
        )?;
        Ok(())
    }

    #[test]
    fn no_binding_worker_without_an_active_fused_side() {
        use FusionState::*;
        for states in [
            [Off; 2],
            [NoHands; 2],
            [Private; 2],
            [Missing, StockProfile],
            [ProxyUnavailable, Ambiguous],
        ] {
            assert!(
                Worker::start(Path::new("."), Path::new("."), states, PathBuf::new(), None)
                    .is_none()
            );
        }
    }

    #[test]
    fn unconfirmed_drafts_never_replace_a_personal_binding() {
        let start = Instant::now();
        let t = |seconds| start + Duration::from_secs(seconds);
        let selection = |url: &str| {
            choices(
                &json!({APP:{
                    "psvrp_gestures_250820_CurrentURL_steamvrinput":url,
                    "psvrp_gestures_250820_AutosaveURL_steamvrinput":"draft",
                    "psvrp_gestures_250820_NeedToUpdateAutosave_steamvrinput":false
                }}),
                &Value::Null,
            )
        };
        let mut queue = Pending::default();
        let saves = Saves::default();
        queue.observe(selection("draft"), true, t(0));
        assert!(
            queue.ready(t(30), &saves).is_none(),
            "never promote an autosave, even on startup"
        );
        queue.observe(selection("first"), true, t(31));
        queue.observe(selection("draft"), true, t(38));
        assert!(queue.ready(t(60), &saves).is_none());
        queue.observe(selection("final"), true, t(61));
        queue.observe(selection("final"), true, t(69));
        assert!(queue.ready(t(78), &saves).is_none());
        let (app, hands) = queue.ready(t(79), &saves).unwrap();
        assert_eq!(hands, Selection::Saved("final".into(), None));
        queue.finish(app, hands);
        queue.observe(selection("final"), true, t(80));
        assert!(
            queue.ready(t(100), &saves).is_none(),
            "own Index selection must not retrigger a load"
        );
        queue.observe(selection("draft"), true, t(101));
        assert!(
            queue.ready(t(120), &saves).is_none(),
            "draft must not clear the previous merge"
        );
        let mut updated = selection("final");
        *updated.get_mut(APP).unwrap() = Selection::Saved("final".into(), Some(UNIX_EPOCH));
        queue.observe(updated, false, t(121));
        let (app, hands) = queue.ready(t(132), &saves).unwrap();
        queue.finish(app, hands);
        assert!(queue.ready(t(200), &saves).is_none());
        queue.observe(Choices::new(), true, t(201));
        let (app, clear) = queue.ready(t(212), &saves).unwrap();
        assert_eq!(clear, Selection::Default);
        queue.finish(app, clear);
        assert!(queue.ready(t(250), &saves).is_none());
    }

    #[test]
    fn save_rebind_clear_and_manual_switch() -> io::Result<()> {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;
        use std::sync::{Arc, Mutex};
        let root = std::env::temp_dir().join(format!(
            "psvrp-fusion-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root)?;
        let path = root.join("fusion_profile.json");
        persist(&profile(), &path)?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let address = listener.local_addr()?;
        let mut steam = Steam::local();
        steam.input = format!("http://{address}/input");
        let mirror = Mirror {
            steam,
            input: root.clone(),
            config: root.clone(),
            upload: Some(root.join("binding_config.json")),
            fused: [true, false],
        };
        let base = binding(INDEX, json!([source("a")]));
        let edit = binding(TYPE, json!([source("psvrp_left_pinch")]));
        let state = Arc::new(Mutex::new((json!("original"), edit, false, "saved")));
        let live = state.clone();
        let (notify, readback) = mpsc::channel();
        let server = thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line.is_empty() {
                    break;
                }
                let mut size = 0;
                for header in reader.by_ref().lines() {
                    let header = header.unwrap().to_lowercase();
                    if header.is_empty() {
                        break;
                    }
                    if let Some(v) = header.strip_prefix("content-length: ") {
                        size = v.parse().unwrap();
                    }
                }
                let mut body = vec![0; size];
                reader.read_exact(&mut body).unwrap();
                let mut data = live.lock().unwrap();
                let response=if line.starts_with("GET /input/getactions.json") {
                    let mut result=actions();
                    result["current_binding_url"]=json!({"knuckles":data.0,"psvrp_gestures":data.3});
                    result
                } else if line.starts_with("GET /input/getstate.json") {
                    notify.send(()).unwrap();
                    json!({"devices":[{"controller_type":"psvrp_pro_hmd"},
                        {"controller_type":INDEX,
                        "side":"left","components":[{"path":"/input/psvrp_index_pinch/click"}]}]})
                } else if line.starts_with("GET /input/loadbindingfromurl.json") {
                    assert!(!line.contains("binding_url=draft"), "never ask SteamVR to load a draft");
                    let config=if line.contains("binding_url=saved"){data.1.clone()}
                        else if line.contains("binding_url=original"){base.clone()}
                        else {
                            let start=line.find("fusion_game_").unwrap();
                            let file=&line[start..start+line[start..].find(".json").unwrap()+5];
                            read(&root.join(file)).unwrap()
                        };
                    json!({"success":!data.2,"app_key":config["app_key"],"controller_type":config["controller_type"],"binding_config":config})
                } else {
                    assert!(line.starts_with("POST /input/selectconfig.action"));
                    let request:Value=serde_json::from_slice(&body).unwrap();
                    assert_eq!(request["app_key"],if data.3=="dashboard"{DASH}else{APP});
                    assert_eq!(request["controller_type"],INDEX);
                    data.0=request["url"].clone();
                    json!({})
                }.to_string();
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                    response.len(),
                    response
                )
                .unwrap();
            }
        });
        let hands = Selection::Saved("saved".into(), None);
        // Change during the last readback must cancel the pending write.
        assert!(
            mirror
                .sync(APP, &hands, &Value::Null, &|| readback.try_recv().is_err())
                .is_err()
        );
        assert_eq!(state.lock().unwrap().0, "original");
        assert_eq!(read(&path)?, profile());
        let first = mirror.sync(APP, &hands, &Value::Null, &|| true)?.unwrap();
        assert_eq!(state.lock().unwrap().0, first["uri"]);
        assert_eq!(
            read(&path)?["default_bindings"][1]["binding_url"],
            first["file"]
        );
        assert!(mirror.sync(APP, &hands, &first, &|| true)?.is_none());
        state.lock().unwrap().0 = json!("manual");
        assert!(mirror.sync(APP, &hands, &first, &|| true)?.is_none());
        assert_eq!(state.lock().unwrap().0, "manual");
        assert_eq!(read(&path)?, profile());
        state.lock().unwrap().0 = first["uri"].clone();
        let upload = mirror.upload.as_deref().unwrap();
        let mut draft = state.lock().unwrap().1.clone();
        draft["category"] = json!("steamvr_input");
        draft["bindings"]["/actions/main"]["sources"][0]["inputs"]["click"]["output"] =
            json!("/actions/main/in/drop");
        persist(&draft, upload)?;
        let active = Selection::Draft("draft".into(), Some(fs::metadata(upload)?.modified()?));
        assert!(mirror.sync(APP, &active, &first, &|| true).is_err());
        // Before Steam selects the draft, preview must work with all
        // loadbindingfromurl requests rejected by the mock.
        state.lock().unwrap().2 = true;
        let live = Selection::Live(draft.clone());
        let preview = mirror.sync(APP, &live, &first, &|| true)?.unwrap();
        assert_ne!(preview["uri"], first["uri"]);
        assert_eq!(state.lock().unwrap().0, preview["uri"]);
        state.lock().unwrap().2 = false;
        state.lock().unwrap().3 = "draft";
        assert!(mirror.sync(APP, &active, &preview, &|| true)?.is_none());
        assert_eq!(state.lock().unwrap().0, preview["uri"]);
        state.lock().unwrap().3 = "saved";
        let restored = mirror.sync(APP, &hands, &preview, &|| true)?.unwrap();
        assert_eq!(restored, first);
        assert_eq!(state.lock().unwrap().0, first["uri"]);
        state.lock().unwrap().1["bindings"]["/actions/main"]["sources"][0]["inputs"]["click"]["output"] =
            json!("/actions/main/in/drop");
        let next = mirror.sync(APP, &hands, &first, &|| true)?.unwrap();
        let changed = read(&mirror.input.join(next["file"].as_str().unwrap()))?;
        let sources = &changed["bindings"]["/actions/main"]["sources"];
        assert_eq!(sources.as_array().unwrap().len(), 2);
        assert_eq!(
            sources[1]["inputs"]["click"]["output"],
            "/actions/main/in/drop"
        );
        state.lock().unwrap().2 = true;
        assert!(
            mirror
                .sync(APP, &Default::default(), &next, &|| true)
                .is_err()
        );
        assert_eq!(state.lock().unwrap().0, next["uri"]);
        state.lock().unwrap().2 = false;
        assert_eq!(
            mirror.sync(APP, &Default::default(), &next, &|| true)?,
            Some(Value::Null)
        );
        assert_eq!(state.lock().unwrap().0, "original");
        assert_eq!(read(&path)?, profile());
        // A Dashboard draft must be applicable without any binding loads,
        // even when the selected URL already contains the removed gesture.
        let mut physical = binding(INDEX, json!([source("a")]));
        physical["app_key"] = json!(DASH);
        let mut draft = binding(TYPE, json!([source("psvrp_left_pinch")]));
        draft["app_key"] = json!(DASH);
        let selected = mirror.input.join("fusion_dashboard.json");
        persist(&physical, &mirror.input.join("fusion_dashboard_base.json"))?;
        let initial = merge(
            &profile(),
            &actions(),
            &physical,
            &split_edit(DASH, &draft, mirror.fused)?,
        )?;
        persist(&initial, &selected)?;
        let uri = binding_uri(&selected)?;
        *state.lock().unwrap() = (json!(uri), Value::Null, true, "dashboard");
        let mut empty = draft.clone();
        empty["bindings"] = json!({});
        let cleared = mirror
            .sync(DASH, &Selection::Live(empty), &Value::Null, &|| true)?
            .unwrap();
        let output = read(&mirror.input.join(cleared["file"].as_str().unwrap()))?;
        assert_eq!(output["bindings"], physical["bindings"]);
        assert_ne!(state.lock().unwrap().0, uri);
        mirror.sync(DASH, &Selection::Live(draft), &cleared, &|| true)?;
        assert_eq!(state.lock().unwrap().0, uri);
        assert_eq!(read(&selected)?, initial);
        drop(std::net::TcpStream::connect(address)?);
        server.join().unwrap();
        fs::remove_dir_all(&mirror.input)?;
        Ok(())
    }

    #[test]
    #[ignore = "offline comparison with local SteamVR binding and action fixtures"]
    fn offline_preview() -> io::Result<()> {
        let folder = PathBuf::from(std::env::var_os("PSVRP_BINDING_FIXTURES").unwrap());
        let manifest = read(&folder.join("actions.json"))?;
        let mut sets = manifest["action_sets"].clone();
        for set in sets.as_array_mut().unwrap() {
            let prefix = format!("{}/", set["name"].as_str().unwrap());
            set["actions"] = Value::Array(
                manifest["actions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|a| a["name"].as_str().unwrap().starts_with(&prefix))
                    .cloned()
                    .collect(),
            );
        }
        let merged = merge(
            &read(&folder.join("fusion_profile.json"))?,
            &json!({"category":"steamvr_input","action_sets":sets}),
            &read(&folder.join("index.json"))?,
            &[
                read(&folder.join("left.json"))?,
                read(&folder.join("right.json"))?,
            ],
        )?;
        assert_eq!(merged, read(&folder.join("expected.json"))?);
        Ok(())
    }

    #[test]
    #[ignore = "read-only SteamVR roundtrip with local hand binding fixtures"]
    fn preview() -> io::Result<()> {
        let folder = PathBuf::from(std::env::var_os("PSVRP_BINDING_FIXTURES").unwrap());
        let profile = read(&folder.join("fusion_profile.json"))?;
        let edits = [
            read(&folder.join("left.json"))?,
            read(&folder.join("right.json"))?,
        ];
        let app = edits[0]["app_key"].as_str().unwrap();
        let steam = Steam::local();
        let actions = steam.actions(app)?;
        let selected = actions["current_binding_url"][INDEX].as_str().unwrap();
        let base = steam.load(app, INDEX, selected)?;
        let merged = merge(&profile, &actions, &base, &edits)?;
        assert_ne!(base, merged);
        let path = folder.join("preview.json");
        persist(&merged, &path)?;
        let response = steam.load(app, INDEX, &binding_uri(&path)?)?;
        assert_eq!(response["bindings"], merged["bindings"]);
        assert_eq!(steam.actions(app)?["current_binding_url"][INDEX], selected);
        Ok(())
    }
}
