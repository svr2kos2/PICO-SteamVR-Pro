//! Only our SteamVR process tree sees the PSVRP driver. Private mode also
//! isolates settings, bindings and the room from the user’s SteamVR environment.

mod controllers;
mod fusion;
mod fusion_bindings;
mod fusion_profile;
mod inputs;
mod laser;
mod learn_assets;
mod learning;
mod lighthouse;
mod paired;
mod process;
mod quad;
pub(crate) mod shaders;

pub use fusion::FusionState;

#[derive(Debug, Clone, serde::Serialize)]
pub struct FusionPreset {
    pub id: String,
    pub name: String,
}

/// Resolve the current user's OpenVR installation at runtime. No device
/// list, copied bindings or paths from the build machine are packaged.
pub fn fusion_presets() -> Vec<FusionPreset> {
    let Some(local) = env::var_os("LOCALAPPDATA") else {
        return Vec::new();
    };
    let Ok((runtime, paths)) = read_registry(Path::new(&local)) else {
        return Vec::new();
    };
    // The catalogue also works before pairing or creating a personal config.
    let config = paths["config"][0]
        .as_str()
        .map(Path::new)
        .filter(|p| p.is_absolute())
        .unwrap_or(&runtime);
    learn_assets::presets(&runtime, config)
}
use process::{Child, Job, running};
use serde_json::{Value, json};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const DRIVER: &str = "psvrp_pro";
const UNIVERSE: u64 = 0x5056_5231;
const SERVER_LOG_TIMEOUT: Duration = Duration::from_secs(12);

pub fn cleanup_layer(driver: &Path) {
    if let Ok(driver) = local_path(driver) {
        quad::cleanup(&driver);
    }
}

fn local_path(path: &Path) -> io::Result<PathBuf> {
    // Windows canonicalize() returns an extended-length prefix. OpenVR
    // compares ordinary absolute paths in its registry and settings.
    let absolute = std::path::absolute(path)?;
    let text = absolute.to_str().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "SteamVR 路径无法转换为 UTF-8")
    })?;
    let path = PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(text));
    if !path.is_absolute() {
        return Err(io::Error::other("SteamVR 需要有效的本地绝对路径"));
    }
    Ok(path)
}

fn read_json(path: &Path) -> io::Result<Value> {
    let bytes = fs::read(path)?;
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    Ok(serde_json::from_slice(bytes)?)
}

fn read_registry(local: &Path) -> io::Result<(PathBuf, Value)> {
    let file = local.join(r"openvr\openvrpaths.vrpath");
    let paths = read_json(&file).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "请先安装并运行一次 SteamVR。读取 {} 失败：{error}",
                file.display()
            ),
        )
    })?;
    let first = paths["runtime"][0]
        .as_str()
        .map(Path::new)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| io::Error::other("SteamVR 运行时路径无效"))?;
    let root = local_path(first)?;
    for name in ["vrserver.exe", "vrstartup.exe"] {
        let file = root.join(r"bin\win64").join(name);
        if !file.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("找不到 {}", file.display()),
            ));
        }
    }
    Ok((root, paths))
}

// Identify drivers by manifest rather than relying on a particular PICO
// installation folder. A stale registration must not prevent streaming.
fn competing_driver(path: &Path) -> bool {
    let manifest = read_json(&path.join("driver.vrdrivermanifest")).unwrap_or(Value::Null);
    let name = manifest["name"].as_str().unwrap_or_default();
    // "psvrp" is the Lab controller driver, which also owns a Dashboard laser.
    ["pico", DRIVER, "psvrp", lighthouse::NAME]
        .iter()
        .any(|id| {
            name.eq_ignore_ascii_case(id)
                || path
                    .join(r"bin\win64")
                    .join(format!("driver_{id}.dll"))
                    .is_file()
        })
}

fn user_session(user: &Value, driver: &Path, logs: &Path) -> io::Result<(PathBuf, Value)> {
    let config = user["config"][0]
        .as_str()
        .map(Path::new)
        .filter(|p| p.is_absolute() && p.is_dir())
        .ok_or_else(|| {
            io::Error::other(
                "找不到用户的 SteamVR 配置目录，请先从 Steam 启动一次 SteamVR，或启用私有实例。",
            )
        })?;
    let mut paths = user.clone();
    let mut drivers = vec![json!(driver)];
    if !user["external_drivers"].is_null() {
        for entry in user["external_drivers"]
            .as_array()
            .ok_or_else(|| io::Error::other("SteamVR 外部驱动列表格式无效"))?
        {
            let path = entry
                .as_str()
                .map(Path::new)
                .filter(|p| p.is_absolute())
                .ok_or_else(|| io::Error::other("SteamVR 外部驱动路径无效"))?;
            if path != driver && !competing_driver(path) {
                drivers.push(entry.clone());
            }
        }
    }
    paths["external_drivers"] = Value::Array(drivers);
    paths["log"] = json!([logs]);
    Ok((local_path(config)?, paths))
}

struct Proxy<'a> {
    module: &'a Path,
    diagnostic: Option<&'a Path>,
    fusion_preset: &'a str,
}

impl<'a> Proxy<'a> {
    fn new(module: &'a Path, fusion_preset: &'a str) -> Self {
        Self {
            module,
            diagnostic: None,
            fusion_preset,
        }
    }
}

struct Launch {
    bin: PathBuf,
    directory: PathBuf,
    nonce: u128,
    beam: Option<laser::Preference>,
    environment: Vec<u16>,
    alignment: Option<(PathBuf, PathBuf)>,
    index_fusion: [FusionState; 2],
    binding_config: Option<PathBuf>,
    learning: Option<(PathBuf, PathBuf, String)>,
}

impl Launch {
    fn prepare(
        root: &Path,
        runtime: &Path,
        driver: &Path,
        quad: bool,
        hands: bool,
        user_paths: Option<&Value>,
        proxy: Proxy<'_>,
    ) -> io::Result<Self> {
        // Keep the registry and logs private to this run. SteamVR needs a stable
        // config root for local binding files and per-application selections.
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let directory = root.join(format!("run-{}-{nonce}", std::process::id()));
        fs::create_dir_all(root)?;
        fs::create_dir(&directory)?;
        let logs = directory.join("logs");
        let registry = directory.join("openvrpaths.vrpath");
        fs::create_dir(&logs)?;
        let (config, mut paths) = if let Some(user) = user_paths {
            user_session(user, driver, &logs)?
        } else {
            let config = Self::private_config(root, &directory, hands)?;
            let paths = json!({
                "jsonid": "vrpathreg", "version": 1, "runtime": [runtime],
                "external_drivers": [driver], "config": [config], "log": [logs]
            });
            (config, paths)
        };
        let requested = proxy.fusion_preset;
        let active = hands && user_paths.is_some() && requested != "off";
        // Explicit selection must never reserve an unrelated built-in, even
        // when a previous pair of Index controllers is still remembered.
        let mut fusion = if active && requested != "auto" {
            fusion::Selection::skip(FusionState::Missing)
        } else {
            fusion::Selection::detect(requested != "off", user_paths.is_some(), hands, &config)
        };
        // First connection needs a transparent observer even before a
        // serial has been paired. Never collect in private or hands-off sessions.
        let cache = root.join("controller-learning-v1");
        let plan = if !active || fusion.states.contains(&FusionState::Ambiguous) {
            None
        } else if let Some(known) = fusion.profile {
            // Preserve automatic selection of a verified family, while taking
            // controls, geometry and Dashboard from this user's installation.
            // Keep the previous built-in for older incomplete installations.
            let mut states = [FusionState::Missing; 2];
            let local =
                learning::prepare(&cache, runtime, &config, known.controller_type, &mut states);
            if let Some(plan) = local.filter(|p| fusion.covered_by(p)) {
                fusion = fusion::Selection::skip(FusionState::Missing);
                Some(plan)
            } else {
                None
            }
        } else {
            learning::prepare(&cache, runtime, &config, requested, &mut fusion.states)
        };
        let learned = plan.as_ref().map(learning::Plan::profile);
        let mut layouts = [None, None];
        if let (Some(plan), Some(profile)) = (&plan, &learned)
            && fusion.profile.is_none()
            && !fusion.states.contains(&FusionState::Ambiguous)
        {
            match plan.stage(&directory) {
                Ok(sides) => {
                    fusion.apply_layout(
                        profile,
                        sides
                            .each_ref()
                            .map(|item| item.as_ref().map(|(s, _)| s.clone())),
                        plan.presets,
                    );
                    layouts = sides.map(|item| item.map(|(_, path)| path));
                }
                Err(e) => eprintln!("Skipping learned controller layout: {e}"),
            }
        }
        // No observer is needed once both identities are known. A missing
        // side may still be a newly connected controller with no role hint.
        let learning = (active
            && fusion.states.iter().any(|s| {
                matches!(
                    s,
                    FusionState::Missing | FusionState::Learning | FusionState::Incompatible
                )
            }))
        .then_some(cache)
        .filter(|path| fs::create_dir_all(path).is_ok());
        let lighthouse::Setup {
            proxy_enabled,
            room_env,
        } = if user_paths.is_some() {
            lighthouse::prepare(
                root,
                runtime,
                &config,
                &mut paths,
                proxy.diagnostic.unwrap_or(proxy.module),
            )?
        } else {
            lighthouse::Setup::default()
        };
        fusion.require_proxy(proxy_enabled);
        let pair = (hands && driver.join("resources/input/left_profile.json").is_file())
            .then(|| paired::prepare(driver, &config))
            .transpose()?;
        let routes = fusion.profile.is_some_and(|profile| {
            fusion_profile::stage(
                runtime,
                driver,
                profile,
                pair.as_ref().map(|_| config.as_path()),
                fusion.states.map(|s| {
                    matches!(
                        s,
                        FusionState::Matched | FusionState::Learned | FusionState::Preset
                    )
                }),
            )
            .inspect_err(|e| eprintln!("Using stock {} profile: {e}", profile.id))
            .is_ok()
        });
        if !routes && fusion.profile.is_some_and(|p| p.id == "learned") {
            // A new profile may require extra compositor sources or pose
            // anchors. Keep the physical registration intact on failure.
            fusion.reject_learned();
        } else if !routes {
            for state in &mut fusion.states {
                if *state == FusionState::Matched {
                    *state = FusionState::StockProfile;
                }
            }
        }
        let index_routes = active
            && routes
            && fusion
                .profile
                .is_some_and(|p| p.controller_type == "knuckles");
        let editor = match pair {
            Some(pair) => paired::register(driver, &pair, runtime, &mut paths, index_routes)?,
            None => false,
        };
        if index_routes && !editor {
            eprintln!("Offline gesture editor unavailable: Windows Mixed Reality driver present");
        }
        fs::write(&registry, serde_json::to_vec_pretty(&paths)?)?;
        // Shared configuration does not imply shared physical coordinates.
        // Keep existing rooms intact and let the HMD describe its own space.
        let room = if user_paths.is_some() && !Self::has_room(&config) {
            Self::bootstrap_room(true).to_string()
        } else {
            String::new()
        };
        // Prepare the command channel for a live toggle. Applying corrections
        // still requires a current permit from the alignment worker.
        let alignment = (proxy_enabled
            && proxy.diagnostic.is_none()
            && proxy.module.join("alignment-agent.exe").is_file()
            && proxy.module.join("openvr_api.dll").is_file())
        .then(|| (proxy.module.to_path_buf(), config.clone()));
        let probe = alignment.is_some()
            || (proxy_enabled
                && proxy.diagnostic.is_some()
                && env::var_os("PSVRP_ALIGNMENT_PROBE").is_some_and(|v| v == "1"));
        let origin = proxy.diagnostic.is_some()
            && probe
            && env::var_os("PSVRP_ALIGNMENT_ORIGIN").is_some_and(|v| v == "1");
        let mut overrides: Vec<(&str, &Path)> = vec![
            ("VR_PATHREG_OVERRIDE", &registry),
            ("VR_CONFIG_PATH", &config),
            ("VR_LOG_PATH", &logs),
            ("VR_OVERRIDE", runtime),
            (
                "PSVRP_ALIGNMENT_PROBE",
                Path::new(if probe { "1" } else { "0" }),
            ),
            (
                "PSVRP_ALIGNMENT_APPLY",
                Path::new(if alignment.is_some() { "1" } else { "0" }),
            ),
            (
                "PSVRP_ALIGNMENT_ORIGIN",
                Path::new(if origin { "1" } else { "0" }),
            ),
            (
                "PSVRP_LIGHTHOUSE_SESSION",
                Path::new(if proxy_enabled { "1" } else { "0" }),
            ),
            ("PSVRP_BOOTSTRAP_ROOM", Path::new(&room)),
            ("PSVRP_QUAD_VIEWS", Path::new(if quad { "1" } else { "0" })),
        ];
        overrides.extend(room_env.iter().map(|(key, value)| (*key, value.as_path())));
        overrides.extend(fusion.environment());
        if proxy_enabled && let Some(path) = &learning {
            overrides.push(("PSVRP_FUSION_LEARN", path));
            overrides.push(("PSVRP_FUSION_UNMATCHED_ONLY", Path::new("1")));
        }
        if routes {
            for (key, file) in ["PSVRP_FUSION_LEFT_LAYOUT", "PSVRP_FUSION_RIGHT_LAYOUT"]
                .into_iter()
                .zip(&layouts)
            {
                if let Some(layout) = file {
                    overrides.push((key, layout));
                }
            }
            overrides.push(("PSVRP_FUSION_ROUTES", Path::new("1")));
        }
        let beam = (hands && user_paths.is_some())
            .then(|| laser::Preference::read(&config))
            .flatten();
        if let Some(pref) = &beam {
            overrides.push(("PSVRP_BEAM_WIDTH", pref.mode()));
        }
        let environment = process::environment(&overrides);
        Ok(Self {
            bin: runtime.join(r"bin\win64"),
            directory,
            nonce,
            beam,
            environment,
            alignment,
            index_fusion: fusion.states,
            binding_config: (index_routes && editor).then(|| config.clone()),
            learning: learning
                .filter(|_| proxy_enabled)
                .map(|dir| (dir, config, requested.to_owned())),
        })
    }

    fn private_config(root: &Path, directory: &Path, hands: bool) -> io::Result<PathBuf> {
        let config = if hands {
            root.join("input-config")
        } else {
            directory.join("config")
        };
        fs::create_dir_all(&config)?;
        // Only a headset with an initialized hand tracker can dismiss the
        // dashboard. Never enable it for a legacy or permission-denied session.
        let mut owned = json!({
            "steamvr": {
                "forcedDriver": DRIVER, "activateMultipleDrivers": false,
                "motionSmoothing": false, "enableHomeApp": false, "ipd": 0.064,
                "startDashboardFromAppLaunch": false, "startOverlayAppsFromDashboard": false
            },
            "driver_psvrp_pro": { "enable": true, "hands": hands },
            "dashboard": { "enableDashboard": hands },
            "power": { "pauseCompositorOnStandby": true }
        });
        if hands {
            // The dashboard still draws a ray over empty space at length zero.
            // Set its width before vrcompositor starts. Keep the intersection
            // cursor and the user's length, opacity and scale preferences.
            owned["dashboard"]["laserRayWidthScale"] = json!(0.0);
        }
        let settings = inputs::merge_settings(&config, owned)?;
        crate::settings::persist(&settings, &config.join("steamvr.vrsettings"))?;
        fs::write(
            config.join("chaperone_info.vrchap"),
            serde_json::to_vec_pretty(&Self::bootstrap_room(false))?,
        )?;
        Ok(config)
    }

    fn has_room(config: &Path) -> bool {
        let Ok(room) = read_json(&config.join("chaperone_info.vrchap")) else {
            return false;
        };
        let universe = UNIVERSE.to_string();
        room["universes"].as_array().is_some_and(|rooms| {
            rooms.iter().any(|r| {
                let id = &r["universeID"];
                id.as_u64() == Some(UNIVERSE) || id.as_str() == Some(&universe)
            })
        })
    }

    fn bootstrap_room(with_perimeter: bool) -> Value {
        // IVRChaperoneSetup requires a closed perimeter to apply offsets
        // (e.g. OVR Advanced Settings). These are not measured room bounds.
        let mut walls = Vec::new();
        if with_perimeter {
            let corners = [(-1, -1), (-1, 1), (1, 1), (1, -1), (-1, -1)];
            for edge in corners.windows(2) {
                let ((x, z), (u, v)) = (edge[0], edge[1]);
                walls.push([[x, 0, z], [x, 2, z], [u, 2, v], [u, 0, v]]);
            }
        }
        // A stationary, nonzero bootstrap area avoids VRMonitor C201/C203.
        let origin = json!({"translation": [0,0,0], "yaw": 0});
        json!({
            "jsonid": "chaperone_info", "version": 5,
            "universes": [{
                "universeID": UNIVERSE.to_string(), "standing": origin, "seated": origin,
                "play_area": [0.01, 0.01], "collision_bounds": walls
            }]
        })
    }
}

// The listener can outlive other SteamVR sessions. Expose a fresh hint to
// the panel, using exactly the same process filter as the launch guard.
pub fn is_running() -> io::Result<bool> {
    running().map(|processes| !processes.is_empty())
}

#[derive(Debug)]
pub(super) struct SteamVrConflict {
    pid: u32,
    name: String,
}

impl std::fmt::Display for SteamVrConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "检测到 SteamVR 正在运行（{}，PID {}），请先正常退出。",
            self.name, self.pid
        )
    }
}

impl std::error::Error for SteamVrConflict {}

pub(super) fn conflict(pid: u32, name: String) -> io::Error {
    io::Error::new(io::ErrorKind::AlreadyExists, SteamVrConflict { pid, name })
}

fn require_stopped() -> io::Result<()> {
    if let Some((id, name)) = running()?.into_iter().next() {
        return Err(conflict(id, name));
    }
    Ok(())
}

pub struct Runtime {
    bindings: Option<fusion_bindings::Worker>,
    layer: Option<quad::Registration>,
    driver: PathBuf,
    job: Job,
    // Job closes before the settings fallback waits for our exact process.
    server: laser::Server,
    _editor: Option<fusion_bindings::bridge::Session>,
    // Restore only after the job has closed and the server has exited.
    _shaders: Option<shaders::Session>,
    launch: Launch,
    started: Instant,
    startup_sent: bool,
    synced_render: Option<u16>,
}

impl Runtime {
    pub fn launch(
        driver: &Path,
        quad: bool,
        sources: Option<&[crate::gestures::Source]>,
        private_steamvr: bool,
        index_fusion: bool,
        fusion_preset: &str,
    ) -> io::Result<Self> {
        require_stopped()?;
        let driver = local_path(driver)?;
        for name in ["driver.vrdrivermanifest", r"bin\win64\driver_psvrp_pro.dll"] {
            let file = driver.join(name);
            if !file.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("缺少驱动文件 {}", file.display()),
                ));
            }
        }
        let local = local_path(Path::new(
            &env::var_os("LOCALAPPDATA").ok_or_else(|| io::Error::other("找不到 LOCALAPPDATA"))?,
        ))?;
        let (runtime, paths) = read_registry(&local)?;
        let root = local.join(r"PSVRP-Pro\steamvr");
        let module = driver.with_file_name(lighthouse::NAME);
        let diagnostic = env::var_os("PSVRP_LIGHTHOUSE_PROXY").map(PathBuf::from);
        let mut proxy = Proxy::new(&module, if index_fusion { fusion_preset } else { "off" });
        if !index_fusion {
            proxy.diagnostic = diagnostic.as_deref();
        }
        let prepared = if let Some(layout) = sources {
            inputs::stage(&root, &driver, layout, !index_fusion)?
        } else {
            driver.clone()
        };
        let mut launch = Launch::prepare(
            &root,
            &runtime,
            &prepared,
            quad,
            sources.is_some(),
            (!private_steamvr).then_some(&paths),
            proxy,
        )?;
        let job = Job::new()?;
        require_stopped()?;
        let shaders = shaders::Session::start(&root, &runtime)?;
        require_stopped()?;
        fusion_bindings::bridge::recover(&runtime);
        let (editor, inbox) = if launch.binding_config.is_some() {
            fusion_bindings::bridge::start(&runtime)
                .inspect_err(|e| eprintln!("PSVRP gesture preview unavailable: {e}"))
                .ok()
                .unzip()
        } else {
            (None, None)
        };
        // Own vrserver itself, not a guessed PID discovered by image name.
        let server = job.spawn(
            &launch.bin.join("vrserver.exe"),
            "-waitformonitor",
            &launch.environment,
        )?;
        eprintln!(
            "SteamVR vrserver PID={} session={}",
            server.id,
            launch.directory.display()
        );
        Ok(Self {
            bindings: launch.binding_config.as_ref().and_then(|config| {
                fusion_bindings::Worker::start(
                    config,
                    &prepared,
                    launch.index_fusion,
                    launch.directory.join("logs"),
                    inbox,
                )
            }),
            layer: None,
            driver,
            job,
            server: laser::Server(server, launch.beam.take()),
            _editor: editor,
            _shaders: shaders,
            launch,
            started: Instant::now(),
            startup_sent: false,
            synced_render: None,
        })
    }

    pub fn alignment_source(&self) -> Option<crate::alignment::Source> {
        let (module, config) = self.launch.alignment.as_ref()?;
        Some(crate::alignment::Source {
            module: module.clone(),
            config: config.clone(),
            pid: self.server.id,
            runtime: self.launch.bin.parent()?.parent()?.to_path_buf(),
            session: self.launch.directory.clone(),
        })
    }

    pub fn index_fusion(&self) -> [FusionState; 2] {
        self.launch.index_fusion
    }

    pub fn enable_views(&mut self, video: &crate::settings::Video) -> io::Result<()> {
        if video.quad_views && self.layer.is_none() && quad::steamvr_active() {
            self.layer = Some(
                quad::Registration::start(&self.driver, self.server.id).map_err(|e| {
                    io::Error::other(format!(
                        "无法启用 Quad Views，请检查 OpenXR 设置或关闭四视图。{e}"
                    ))
                })?,
            );
        }
        Ok(())
    }

    // SteamVR permits global writes from clients, not from the HMD driver.
    // Only react to accepted tier changes or enabling sync. Reconnects and
    // unrelated edits must leave any subsequent manual adjustments intact.
    pub fn sync_resolution(&mut self, video: &crate::settings::Video) {
        let target = video.sync_steamvr_resolution.then_some(video.render_size);
        if self.synced_render == target {
            return;
        }
        self.synced_render = target;
        if target.is_none() {
            return;
        }
        let helper = self
            .driver
            .with_file_name(lighthouse::NAME)
            .join("psvrp-dashboard.exe");
        if let Err(err) = self.job.spawn(
            &helper,
            &format!("{} --sync-resolution", self.server.id),
            &self.launch.environment,
        ) {
            eprintln!("SteamVR resolution sync failed: {err}");
        }
    }

    pub fn server_pid(&self) -> io::Result<Option<u32>> {
        Ok(self.server.alive()?.then_some(self.server.id))
    }

    pub fn session_nonce(&self) -> u128 {
        self.launch.nonce
    }

    pub fn check(&mut self) -> io::Result<()> {
        if self.server_pid()?.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                format!(
                    "SteamVR 已退出。请查看 {} 下的日志。",
                    self.launch.directory.display()
                ),
            ));
        }
        if !self.startup_sent {
            // Run the monitor only after this instance has opened its private log.
            if self.launch.directory.join(r"logs\vrserver.txt").is_file() {
                // A simultaneous user launch must never be adopted or closed.
                for (pid, name) in running()? {
                    if !self.job.owns(pid) {
                        return Err(conflict(pid, name));
                    }
                }
                self.job.spawn(
                    &self.launch.bin.join("vrstartup.exe"),
                    "",
                    &self.launch.environment,
                )?;
                // Retain the exact private paths for the settings client.
                self.startup_sent = true;
            } else if self.started.elapsed() > SERVER_LOG_TIMEOUT {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!(
                        "SteamVR 未写入会话日志：{}",
                        self.launch.directory.display()
                    ),
                ));
            }
        }
        Ok(())
    }

    pub fn shutdown(&mut self, host: &psvrp_channel::Host) {
        self.bindings.take();
        self.layer.take();
        // Steam can start vrmonitor outside our job. Ask our own HMD to quit
        // instead of closing a window that may belong to another instance.
        if self.server.alive().unwrap_or(false)
            && (host.request_shutdown(self.server.id) || self.job.close_monitor())
        {
            let _ = self.server.wait(3500);
        }
        if let Some((dir, config, requested)) = self.launch.learning.take()
            && let Some(runtime) = self.launch.bin.parent()
        {
            learning::prepare(
                &dir,
                runtime,
                &config,
                &requested,
                &mut [FusionState::Off; 2],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn load(file: PathBuf) -> io::Result<Value> {
        Ok(serde_json::from_slice(&fs::read(file)?)?)
    }

    pub(super) fn with_user_fixture(test: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
        // Concurrent tests can receive the same Windows system clock tick.
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let index = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let temp = local_path(&env::temp_dir())?;
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let root = temp.join(format!(
            "psvrp-user-{}-{unique}-{index}",
            std::process::id()
        ));
        fs::create_dir(&root)?;
        let result = test(&root);
        assert_eq!(root.parent(), Some(temp.as_path()));
        fs::remove_dir_all(root)?;
        result
    }

    fn optional_env(launch: &Launch, key: &str) -> Option<String> {
        let block = String::from_utf16_lossy(&launch.environment);
        let mut matches = block
            .split('\0')
            .filter_map(|s| s.split_once('='))
            .filter(|(k, _)| k.eq_ignore_ascii_case(key));
        let (_, value) = matches.next()?;
        assert!(matches.next().is_none(), "duplicate {key}");
        Some(value.to_owned())
    }

    fn launch_env(launch: &Launch, key: &str) -> String {
        optional_env(launch, key).unwrap_or_else(|| panic!("missing {key}"))
    }

    fn proxy_fixture(runtime: &Path, module: &Path, backend: &[u8]) -> io::Result<()> {
        let installed = runtime.join(r"drivers\lighthouse\bin\win64\driver_lighthouse.dll");
        let dll = module.join(r"bin\win64\driver_psvrp_lighthouse.dll");
        fs::create_dir_all(installed.parent().unwrap())?;
        fs::create_dir_all(dll.parent().unwrap())?;
        fs::create_dir_all(module.join(r"resources\settings"))?;
        fs::write(installed, backend)?;
        fs::write(dll, b"proxy")?;
        fs::write(module.join("alignment-agent.exe"), b"helper")?;
        fs::write(module.join("openvr_api.dll"), b"openvr")?;
        fs::write(
            module.join("driver.vrdrivermanifest"),
            include_bytes!("../../../native/lighthouse-proxy/driver.vrdrivermanifest"),
        )?;
        fs::write(
            module.join(r"resources\settings\default.vrsettings"),
            include_bytes!("../../../native/lighthouse-proxy/default.vrsettings"),
        )
    }

    fn assert_user_room_environment(launch: &Launch) {
        assert!(optional_env(launch, "PSVRP_OPENHOUSE_ROOM").is_none());
        for key in [
            "LH_ROOM_MAP",
            "LH_HOST_FRAME",
            "LH_STEAM_DB",
            "LH_REFERENCE_DB",
        ] {
            assert_eq!(optional_env(launch, key), env::var(key).ok());
        }
    }

    #[test]
    fn fusion_reserves_only_unique_index_sides_and_keeps_alignment_independent() -> io::Result<()> {
        use FusionState::*;
        with_user_fixture(|root| {
            let config = root.join("config");
            let runtime = root.join("SteamVR");
            let driver = root.join(DRIVER);
            let module = root.join(lighthouse::NAME);
            fs::create_dir(&config)?;
            proxy_fixture(&runtime, &module, b"\0openhouse-version:1.0.5;\0")?;
            let registry = json!({"config":[config], "external_drivers":[]});
            let settings = config.join("steamvr.vrsettings");
            fs::write(&settings, b"{}")?;
            let launch = |personal: bool, hands: bool, index_fusion: bool| {
                Launch::prepare(
                    root,
                    &runtime,
                    &driver,
                    false,
                    hands,
                    personal.then_some(&registry),
                    Proxy::new(&module, if index_fusion { "auto" } else { "off" }),
                )
            };
            let check = |run: &Launch, states, left: Option<&str>, right: Option<&str>| {
                assert_eq!(run.index_fusion, states);
                assert_eq!(optional_env(run, "PSVRP_FUSION_LEFT").as_deref(), left);
                assert_eq!(optional_env(run, "PSVRP_FUSION_RIGHT").as_deref(), right);
                assert_eq!(
                    optional_env(run, "PSVRP_FUSION_LEFT_PROFILE").as_deref(),
                    left.map(|_| "index")
                );
                assert_eq!(
                    optional_env(run, "PSVRP_FUSION_RIGHT_PROFILE").as_deref(),
                    right.map(|_| "index")
                );
                assert_eq!(optional_env(run, "PSVRP_FUSION_ROUTES"), None);
            };
            let device = |name: &str, data: Value| -> io::Result<()> {
                let folder = config.join("lighthouse").join(name);
                fs::create_dir_all(&folder)?;
                fs::write(folder.join("config.json"), data.to_string())
            };
            let left = json!({
                "device_class":"controller", "manufacturer":"Valve",
                "model_number":"Knuckles Left", "tracked_controller_role":"left_hand",
                "render_model":"{knuckles}valve_controller_knu_1_0_left",
                "device_serial_number":"LHR-12AB3456"
            });
            let mut right = json!({
                "device_class":"controller", "manufacturer":"Valve",
                "model_number":"Knuckles Right", "tracked_controller_role":"right_hand",
                "render_model":"{knuckles}valve_controller_knu_1_0_right",
                "device_serial_number":"LHR-4567ABCD"
            });
            for (field, invalid) in [
                ("device_class", "tracker"),
                ("manufacturer", "Other"),
                ("model_number", "Knuckles Right"),
                ("tracked_controller_role", "right_hand"),
                ("render_model", "{knuckles}valve_controller_knu_2_0_left"),
                ("device_serial_number", "LHR-1234567G"),
                ("device_serial_number", "LHR-12345678\n"),
            ] {
                let mut other = left.clone();
                other[field] = json!(invalid);
                device(invalid.trim(), other)?;
            }
            let none = launch(true, true, true)?;
            check(&none, [Missing; 2], None, None);
            assert_eq!(launch_env(&none, "PSVRP_LIGHTHOUSE_SESSION"), "1");
            assert!(optional_env(&none, "PSVRP_FUSION_LEARN").is_some());
            device("one", left.clone())?;
            let mut duplicate = left.clone();
            duplicate["device_serial_number"] = json!("LHR-12ab3456");
            device("copy", duplicate)?;
            let l = Some("LHR-12AB3456");
            let r = Some("LHR-4567ABCD");
            // No stock profile in the fixture. Only the routes flag must be
            // absent, the driver can still use the installed Index bindings.
            let single = launch(true, true, true)?;
            check(&single, [StockProfile, Missing], l, None);
            assert_eq!(launch_env(&single, "PSVRP_LIGHTHOUSE_SESSION"), "1");
            assert_eq!(launch_env(&single, "PSVRP_ALIGNMENT_APPLY"), "1");
            assert_eq!(launch_env(&single, "PSVRP_ALIGNMENT_PROBE"), "1");
            assert_eq!(launch_env(&single, "PSVRP_ALIGNMENT_ORIGIN"), "0");
            assert!(single.alignment.is_some());
            assert_eq!(launch_env(&single, "PSVRP_OPENHOUSE_ROOM"), "1");
            device("two", right.clone())?;
            let both = launch(true, true, true)?;
            check(&both, [StockProfile; 2], l, r);
            assert_eq!(launch_env(&both, "PSVRP_OPENHOUSE_ROOM"), "1");
            assert!(both.alignment.is_some());
            let off = launch(true, true, false)?;
            check(&off, [Off; 2], None, None);
            assert!(off.binding_config.is_none() && both.binding_config.is_none());
            assert!(off.alignment.is_some());
            assert!(off.learning.is_none());
            check(&launch(false, true, true)?, [Private; 2], None, None);
            let no_hands = launch(true, false, true)?;
            check(&no_hands, [NoHands; 2], None, None);
            assert_eq!(launch_env(&no_hands, "PSVRP_LIGHTHOUSE_SESSION"), "1");
            assert!(no_hands.alignment.is_some());
            assert!(no_hands.learning.is_none());
            fs::write(&settings, br#"{"driver_lighthouse":{"enable":true}}"#)?;
            check(
                &launch(true, true, true)?,
                [ProxyUnavailable; 2],
                None,
                None,
            );
            fs::write(&settings, b"{}")?;
            let mut other = left.clone();
            other["device_serial_number"] = json!("LHR-AAAAAAAA");
            device("third", other)?;
            check(
                &launch(true, true, true)?,
                [Ambiguous, StockProfile],
                None,
                r,
            );
            fusion_profile::fixture(&runtime, &driver)?;
            let routed = launch(true, true, true)?;
            assert_eq!(routed.binding_config.as_deref(), Some(config.as_path()));
            assert!(launch(true, true, false)?.binding_config.is_none());
            assert_eq!(routed.index_fusion, [Ambiguous, Matched]);
            assert_eq!(optional_env(&routed, "PSVRP_FUSION_LEFT"), None);
            assert_eq!(optional_env(&routed, "PSVRP_FUSION_RIGHT").as_deref(), r);
            assert_eq!(optional_env(&routed, "PSVRP_FUSION_LEFT_PROFILE"), None);
            assert_eq!(launch_env(&routed, "PSVRP_FUSION_RIGHT_PROFILE"), "index");
            assert_eq!(launch_env(&routed, "PSVRP_FUSION_ROUTES"), "1");
            assert_eq!(launch_env(&routed, "PSVRP_OPENHOUSE_ROOM"), "1");
            fs::remove_file(module.join(r"bin\win64\driver_psvrp_lighthouse.dll"))?;
            check(
                &launch(true, true, true)?,
                [Ambiguous, ProxyUnavailable],
                None,
                None,
            );
            right["device_serial_number"] = left["device_serial_number"].clone();
            device("two", right)?;
            check(&launch(true, true, true)?, [Ambiguous; 2], None, None);
            assert_eq!(load(config.join("lighthouse/one/config.json"))?, left);
            assert_eq!(fs::read(settings)?, b"{}");
            Ok(())
        })
    }

    #[test]
    fn proxy_is_session_only_and_conflicts_leave_native_drivers_alone() -> io::Result<()> {
        with_user_fixture(|root| {
            let config = root.join("config");
            let runtime = root.join("SteamVR");
            let driver = root.join(DRIVER);
            let module = root.join(lighthouse::NAME);
            let external = root.join("another-driver");
            let backend = runtime.join(r"drivers\lighthouse\bin\win64\driver_lighthouse.dll");
            let dll = module.join(r"bin\win64\driver_psvrp_lighthouse.dll");
            fs::create_dir(&config)?;
            fs::create_dir(&external)?;
            proxy_fixture(&runtime, &module, b"installed")?;
            // A stale global registration must never activate this module.
            let registry = json!({"config":[config], "external_drivers":[module,external]});
            let settings = config.join("steamvr.vrsettings");
            let check = |private: bool, expected: bool| -> io::Result<()> {
                let launch = Launch::prepare(
                    root,
                    &runtime,
                    &driver,
                    false,
                    false,
                    (!private).then_some(&registry),
                    Proxy::new(&module, "off"),
                )?;
                let paths = load(launch.directory.join("openvrpaths.vrpath"))?;
                let drivers = if private {
                    json!([driver])
                } else if expected {
                    json!([driver, external, module])
                } else {
                    json!([driver, external])
                };
                assert_eq!(paths["external_drivers"], drivers);
                assert_eq!(
                    launch_env(&launch, "PSVRP_LIGHTHOUSE_SESSION"),
                    if expected { "1" } else { "0" }
                );
                assert_eq!(launch.alignment.is_some(), expected);
                assert_eq!(launch_env(&launch, "PSVRP_ALIGNMENT_ORIGIN"), "0");
                for key in ["PSVRP_ALIGNMENT_APPLY", "PSVRP_ALIGNMENT_PROBE"] {
                    assert_eq!(launch_env(&launch, key), if expected { "1" } else { "0" });
                }
                assert_eq!(fs::read(&backend)?, b"installed");
                assert_user_room_environment(&launch);
                assert!(!root.join("openhouse").exists());
                Ok(())
            };
            check(false, true)?;
            assert!(!settings.exists());
            fs::write(&settings, b"{}")?;
            check(false, true)?;
            check(true, false)?;
            assert_eq!(fs::read(&settings)?, b"{}");
            for preference in [
                json!({"driver_lighthouse":{"enable":true}}),
                json!({"driver_lighthouse":{"enable":false}}),
                json!({"driver_lighthouse":{"blocked_by_safe_mode":true}}),
                json!({"driver_psvrp_lighthouse":{"blocked_by_safe_mode":true}}),
                json!({"driver_psvrp_lighthouse":{"enable":false}}),
                json!({"steamvr":{"forcedDriver":"other"}}),
            ] {
                fs::write(&settings, preference.to_string())?;
                check(false, false)?;
                assert_eq!(load(settings.clone())?, preference);
            }
            fs::write(&settings, b"{}")?;
            let manifest = external.join("driver.vrdrivermanifest");
            fs::write(&manifest, br#"{"name":"Lighthouse"}"#)?;
            check(false, false)?;
            fs::remove_file(manifest)?;
            fs::remove_file(dll)?;
            check(false, false)
        })
    }

    #[test]
    fn personal_openhouse_always_reuses_a_separate_room_and_host_frame() -> io::Result<()> {
        with_user_fixture(|root| {
            let config = root.join("个人设置");
            let runtime = root.join("SteamVR");
            let driver = root.join(DRIVER);
            let module = root.join(lighthouse::NAME);
            let private = root.join("openhouse");
            let settings = config.join("steamvr.vrsettings");
            let db = config.join(r"lighthouse\lighthousedb.json");
            fs::create_dir_all(db.parent().unwrap())?;
            fs::write(&db, b"user database")?;
            proxy_fixture(&runtime, &module, b"\0openhouse-version:1.0.5;\0")?;
            let registry = json!({"config":[config], "external_drivers":[]});
            let launch = |personal: bool, diagnostic: bool| {
                Launch::prepare(
                    root,
                    &runtime,
                    &driver,
                    false,
                    false,
                    personal.then_some(&registry),
                    Proxy {
                        diagnostic: diagnostic.then_some(module.as_path()),
                        ..Proxy::new(&module, "off")
                    },
                )
            };
            fs::write(&settings, b"{}")?;
            assert_user_room_environment(&launch(false, false)?);
            assert!(!private.exists());

            let first = launch(true, false)?;
            assert!(first.alignment.is_some());
            assert_eq!(launch_env(&first, "PSVRP_LIGHTHOUSE_SESSION"), "1");
            assert!(private.is_dir());
            assert_eq!(fs::read_dir(&private)?.count(), 0);
            fs::write(private.join("roommap.json"), b"learned map")?;
            fs::write(private.join("hostframe.json"), b"pinned frame")?;
            let next = launch(true, false)?;
            assert_ne!(first.directory, next.directory);
            fs::write(&settings, br#"{"driver_lighthouse":{"enable":true}}"#)?;
            let conflict = launch(true, false)?;
            assert_eq!(launch_env(&conflict, "PSVRP_LIGHTHOUSE_SESSION"), "0");
            fs::write(&settings, b"{}")?;
            let diagnostic = launch(true, true)?;
            assert_eq!(launch_env(&diagnostic, "PSVRP_LIGHTHOUSE_SESSION"), "1");
            fs::remove_file(module.join("alignment-agent.exe"))?;
            let no_helper = launch(true, false)?;
            assert_eq!(launch_env(&no_helper, "PSVRP_LIGHTHOUSE_SESSION"), "1");
            fs::remove_file(module.join(r"bin\win64\driver_psvrp_lighthouse.dll"))?;
            let no_proxy = launch(true, false)?;
            assert_eq!(launch_env(&no_proxy, "PSVRP_LIGHTHOUSE_SESSION"), "0");
            for run in [&conflict, &diagnostic, &no_helper, &no_proxy] {
                assert!(run.alignment.is_none());
                assert_eq!(launch_env(run, "PSVRP_ALIGNMENT_APPLY"), "0");
            }
            for run in [&first, &next, &conflict, &diagnostic, &no_helper, &no_proxy] {
                assert_eq!(launch_env(run, "PSVRP_OPENHOUSE_ROOM"), "1");
                assert_eq!(launch_env(run, "LH_HOST_FRAME"), "openhouse");
                assert_eq!(launch_env(run, "LH_STEAM_DB"), "-");
                let map = PathBuf::from(launch_env(run, "LH_ROOM_MAP"));
                assert!(map.as_os_str().is_ascii());
                assert_eq!(fs::read(&map)?, b"learned map");
                assert_eq!(
                    fs::read(map.with_file_name("hostframe.json"))?,
                    b"pinned frame"
                );
                assert_eq!(
                    PathBuf::from(launch_env(run, "LH_REFERENCE_DB")),
                    map.with_file_name("lighthousedb.json")
                );
                assert_eq!(PathBuf::from(launch_env(run, "VR_CONFIG_PATH")), config);
                let paths = load(run.directory.join("openvrpaths.vrpath"))?;
                assert_eq!(paths["config"], registry["config"]);
                for key in ["APPDATA", "LOCALAPPDATA", "LH_STEAM_CONFIG_DIR"] {
                    assert_eq!(optional_env(run, key), env::var(key).ok());
                }
            }
            assert_eq!(fs::read(&settings)?, b"{}");
            assert_eq!(fs::read(&db)?, b"user database");
            Ok(())
        })
    }

    #[test]
    fn external_openhouse_keeps_its_own_driver_and_requires_an_isolated_map() -> io::Result<()> {
        with_user_fixture(|root| {
            let runtime = root.join("SteamVR");
            let config = root.join("config");
            let module = root.join(lighthouse::NAME);
            let external = root.join("external");
            let backend = external.join(r"bin\win64\driver_lighthouse.dll");
            let registry = json!({"config":[config], "external_drivers":[external]});
            fs::create_dir(&config)?;
            fs::create_dir_all(backend.parent().unwrap())?;
            fs::write(backend, b"liblh session started")?;
            proxy_fixture(&runtime, &module, b"stock")?;
            let driver = root.join(DRIVER);
            let launch = || {
                Launch::prepare(
                    root,
                    &runtime,
                    &driver,
                    false,
                    false,
                    Some(&registry),
                    Proxy::new(&module, "off"),
                )
            };

            let room = root.join("openhouse");
            fs::write(&room, b"not a directory")?;
            assert!(launch().is_err());
            assert_eq!(fs::read(&room)?, b"not a directory");
            fs::remove_file(&room)?;
            let run = launch()?;
            let paths = load(run.directory.join("openvrpaths.vrpath"))?;
            assert_eq!(paths["external_drivers"], json!([driver, external]));
            assert_eq!(launch_env(&run, "PSVRP_LIGHTHOUSE_SESSION"), "0");
            assert_eq!(launch_env(&run, "PSVRP_OPENHOUSE_ROOM"), "1");
            assert!(room.is_dir());
            Ok(())
        })
    }

    #[test]
    fn openhouse_unicode_path_resolves_to_same_directory_or_fails_safely() -> io::Result<()> {
        with_user_fixture(|root| {
            let session = root.join("用户的本地文件夹");
            let owned = session.join("openhouse");
            fs::create_dir_all(&owned)?;
            fs::write(owned.join("roommap.json"), b"private")?;
            match lighthouse::room_overrides(&session) {
                Ok(vars) => {
                    let (_, map) = vars.iter().find(|(key, _)| *key == "LH_ROOM_MAP").unwrap();
                    assert!(map.as_os_str().is_ascii());
                    assert_eq!(fs::read(map)?, b"private");
                }
                Err(error) => {
                    // Some volumes disable 8.3 names or return a non-ASCII alias.
                    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
                    assert!(error.to_string().contains("ASCII"));
                }
            }
            Ok(())
        })
    }

    #[test]
    fn user_launch_filters_only_competing_drivers_and_preserves_user_files() -> io::Result<()> {
        with_user_fixture(|root| {
            let config = root.join("用户 SteamVR 配置");
            let runtime = root.join("Test Runtime");
            let bin = runtime.join(r"bin\win64");
            fs::create_dir_all(&bin)?;
            for exe in ["vrserver.exe", "vrstartup.exe"] {
                fs::write(bin.join(exe), [])?;
            }
            fs::create_dir(&config)?;
            let files = [
                (
                    "steamvr.vrsettings",
                    r#"{"steamvr":{"forcedDriver":"other"},"dashboard":{"laserRayWidthScale":0.8}}"#,
                ),
                (
                    "chaperone_info.vrchap",
                    r#"{"universes":[{"universeID":"42","play_area":[3,4]}]}"#,
                ),
                ("my-binding.json", r#"{"name":"user binding"}"#),
            ];
            for (name, body) in files {
                fs::write(config.join(name), body)?;
            }

            let manifest = |folder: &str, name: &str| -> io::Result<PathBuf> {
                let path = root.join(folder);
                fs::create_dir(&path)?;
                fs::write(
                    path.join("driver.vrdrivermanifest"),
                    format!("\u{feff}{{\"name\":\"{name}\"}}"),
                )?;
                Ok(path)
            };
            let driver = root.join("new-driver");
            let house = manifest("third-party", "openhouse")?;
            let tracker = manifest("pico", "pico_tracker")?;
            let mut external = vec![
                manifest("Vendor HMD", "PiCo")?,
                house.clone(),
                manifest("Lab", "PSVRP")?,
                driver.clone(),
                manifest("old install", "psvrp_pro")?,
                tracker.clone(),
            ];
            // A broken or missing manifest can still leave a competing DLL.
            for id in ["pico", "psvrp", "psvrp_pro"] {
                let path = root.join(format!("fallback-{id}"));
                let bin = path.join(r"bin\win64");
                fs::create_dir_all(&bin)?;
                fs::write(bin.join(format!("driver_{id}.dll")), [])?;
                if id == "psvrp" {
                    fs::write(path.join("driver.vrdrivermanifest"), b"{")?;
                }
                external.push(path);
            }
            let source = root.join(r"openvr\openvrpaths.vrpath");
            fs::create_dir(root.join("openvr"))?;
            let original = json!({
                "jsonid": "vrpathreg", "version": 1, "runtime": [runtime],
                "config": [config], "external_drivers": external, "log": [root.join("user logs")],
                "other": {"preserved": true}
            });
            let bytes = format!("\u{feff}{original}\n");
            fs::write(&source, &bytes)?;
            let (runtime, registry) = read_registry(root)?;
            let sessions = root.join("sessions");
            let launch = Launch::prepare(
                &sessions,
                &runtime,
                &driver,
                false,
                true,
                Some(&registry),
                Proxy::new(&root.join(lighthouse::NAME), "off"),
            )?;
            assert_eq!(launch_env(&launch, "PSVRP_LIGHTHOUSE_SESSION"), "0");
            assert_eq!(launch_env(&launch, "PSVRP_OPENHOUSE_ROOM"), "1");
            let staged = launch.directory.join("openvrpaths.vrpath");
            let logs = launch.directory.join("logs");
            let mut expected = original.clone();
            expected["external_drivers"] = json!([driver, house, tracker]);
            expected["log"] = json!([logs]);
            assert_eq!(load(staged.clone())?, expected);
            for (key, value) in [
                ("VR_CONFIG_PATH", config.as_path()),
                ("VR_PATHREG_OVERRIDE", &staged),
                ("VR_LOG_PATH", &logs),
            ] {
                assert_eq!(Path::new(&launch_env(&launch, key)), value);
            }
            // The unrelated room stays intact. Only the child gets a bootstrap.
            let room: Value = serde_json::from_str(&launch_env(&launch, "PSVRP_BOOTSTRAP_ROOM"))?;
            assert_eq!(room["universes"][0]["universeID"], UNIVERSE.to_string());
            assert_eq!(registry, original);
            assert_eq!(fs::read(source)?, bytes.as_bytes());
            for (name, body) in files {
                assert_eq!(fs::read(config.join(name))?, body.as_bytes());
            }
            assert!(!sessions.join("input-config").exists());
            Ok(())
        })
    }

    #[test]
    fn user_launch_bootstraps_only_missing_rooms_without_writing_config() -> io::Result<()> {
        with_user_fixture(|root| {
            let config = root.join("config");
            fs::create_dir(&config)?;
            let runtime = root.join("runtime");
            let driver = root.join(DRIVER);
            let registry = json!({"config": [config]});
            let prepare = || {
                Launch::prepare(
                    root,
                    &runtime,
                    &driver,
                    false,
                    true,
                    Some(&registry),
                    Proxy::new(&root.join(lighthouse::NAME), "off"),
                )
            };
            let empty = prepare()?;
            assert_user_room_environment(&empty);
            assert_eq!(launch_env(&empty, "PSVRP_LIGHTHOUSE_SESSION"), "0");
            let encoded = launch_env(&empty, "PSVRP_BOOTSTRAP_ROOM");
            assert!(encoded.is_ascii() && encoded.len() < 512); // Headset::configure
            let room: Value = serde_json::from_str(&encoded)?;
            assert_eq!(room["universes"][0]["universeID"], UNIVERSE.to_string());
            let walls = room["universes"][0]["collision_bounds"].as_array().unwrap();
            assert_eq!(walls.len(), 4);
            for (i, wall) in walls.iter().enumerate() {
                let next = &walls[(i + 1) % walls.len()];
                assert_eq!(wall[3], next[0]);
                assert_eq!(wall[2], next[1]);
            }
            assert_eq!(
                load(empty.directory.join("openvrpaths.vrpath"))?["external_drivers"],
                json!([driver])
            );
            assert!(fs::read_dir(&config)?.next().is_none());
            let file = config.join("chaperone_info.vrchap");
            for id in [json!(UNIVERSE), json!(UNIVERSE.to_string())] {
                let rooms = json!({"universes": [
                    {"universeID": "42"}, {"universeID": id, "play_area": [2, 3]}
                ]});
                let original = format!("\u{feff}{rooms}\n");
                fs::write(&file, &original)?;
                assert_eq!(launch_env(&prepare()?, "PSVRP_BOOTSTRAP_ROOM"), "");
                assert_eq!(fs::read(&file)?, original.as_bytes());
            }
            Ok(())
        })
    }

    #[test]
    fn user_launch_requires_an_existing_config_directory() -> io::Result<()> {
        with_user_fixture(|root| {
            let missing = root.join("missing");
            let file = root.join("file");
            fs::write(&file, [])?;
            for registry in [
                json!({}),
                json!({"config": []}),
                json!({"config": ["relative"]}),
                json!({"config": [file]}),
                json!({"config": [missing]}),
            ] {
                let launch = Launch::prepare(
                    root,
                    root,
                    root,
                    false,
                    true,
                    Some(&registry),
                    Proxy::new(root, "off"),
                );
                assert!(launch.is_err(), "accepted invalid config: {registry}");
            }
            assert!(!missing.exists());
            assert!(!root.join("input-config").exists());
            Ok(())
        })
    }

    #[test]
    fn private_settings_do_not_import_the_user_registry() -> io::Result<()> {
        let temp = env::temp_dir();
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let root = temp.join(format!("psvrp-config-{}-{unique}", std::process::id()));
        fs::create_dir(&root)?;
        let runtime = root.join("Test Runtime");
        let driver = root.join("驱动").join(DRIVER);
        let original = env::var_os("VR_PATHREG_OVERRIDE");
        let module = root.join(lighthouse::NAME);
        let launch = Launch::prepare(
            &root,
            &runtime,
            &driver,
            false,
            false,
            None,
            Proxy::new(&module, "off"),
        )?;
        let other = Launch::prepare(
            &root,
            &runtime,
            &driver,
            true,
            true,
            None,
            Proxy::new(&module, "off"),
        )?;
        for (block, expected) in [(&launch.environment, "0"), (&other.environment, "1")] {
            let env = String::from_utf16_lossy(block);
            assert!(
                env.split('\0')
                    .any(|s| s == format!("PSVRP_QUAD_VIEWS={expected}"))
            );
        }
        assert_ne!(launch.directory, other.directory);
        assert_eq!(env::var_os("VR_PATHREG_OVERRIDE"), original);

        let registry = launch.directory.join("openvrpaths.vrpath");
        let config = launch.directory.join("config");
        let paths = load(registry.clone())?;
        assert_eq!(paths["external_drivers"], json!([driver]));
        assert_eq!(paths["runtime"], json!([runtime]));
        assert_eq!(paths["config"], json!([config]));
        assert_eq!(paths["log"], json!([launch.directory.join("logs")]));
        let settings = load(config.join("steamvr.vrsettings"))?;
        assert_eq!(settings["steamvr"]["forcedDriver"], DRIVER);
        assert_eq!(settings["steamvr"]["activateMultipleDrivers"], false);
        assert_eq!(settings["dashboard"]["enableDashboard"], false);
        assert!(settings["dashboard"].get("laserRayWidthScale").is_none());
        assert_eq!(settings["driver_psvrp_pro"]["hands"], false);
        let hands = load(root.join("input-config/steamvr.vrsettings"))?;
        assert_eq!(hands["dashboard"]["enableDashboard"], true);
        assert_eq!(hands["dashboard"]["laserRayWidthScale"], 0.0);
        assert_eq!(hands["driver_psvrp_pro"]["hands"], true);
        assert_eq!(hands["steamvr"]["startDashboardFromAppLaunch"], false);
        assert_eq!(settings["driver_psvrp_pro"]["enable"], true);
        assert_eq!(
            load(config.join("chaperone_info.vrchap"))?["universes"][0]["universeID"],
            UNIVERSE.to_string()
        );

        // Binding files and SteamVR's selections must survive a second hand
        // session. The forced driver and room still belong to PSVRP.
        let config = root.join("input-config");
        let mut changed = hands;
        changed["input"] = json!({"test_selection":"local-user-binding"});
        changed["dashboard"]["laserRayWidthScale"] = json!(1.0);
        changed["dashboard"]["laserLength"] = json!(0.8);
        changed["dashboard"]["cursorScale"] = json!(1.25);
        changed["steamvr"]["forcedDriver"] = json!("other");
        changed["steamvr"]["supersampleScale"] = json!(0.8);
        changed["steamvr"]["supersampleManualOverride"] = json!(false);
        fs::write(
            config.join("steamvr.vrsettings"),
            serde_json::to_vec(&changed)?,
        )?;
        fs::write(config.join("test-binding.json"), b"{}")?;
        let next = Launch::prepare(
            &root,
            &runtime,
            &driver,
            false,
            true,
            None,
            Proxy::new(&module, "off"),
        )?;
        let paths = load(next.directory.join("openvrpaths.vrpath"))?;
        assert_eq!(paths["config"], json!([config]));
        let retained = load(config.join("steamvr.vrsettings"))?;
        assert_eq!(retained["input"], changed["input"]);
        assert_eq!(retained["dashboard"]["laserRayWidthScale"], 0.0);
        assert_eq!(retained["dashboard"]["laserLength"], 0.8);
        assert_eq!(retained["dashboard"]["cursorScale"], 1.25);
        assert_eq!(retained["steamvr"]["forcedDriver"], DRIVER);
        assert_eq!(retained["steamvr"]["supersampleScale"], 0.8);
        assert_eq!(retained["steamvr"]["supersampleManualOverride"], false);
        assert_eq!(fs::read(config.join("test-binding.json"))?, b"{}");
        let entries: Vec<_> = launch
            .environment
            .split(|&ch| ch == 0)
            .map(String::from_utf16_lossy)
            .filter(|kv| kv.to_ascii_uppercase().starts_with("VR_PATHREG_OVERRIDE="))
            .collect();
        assert_eq!(
            entries,
            [format!("VR_PATHREG_OVERRIDE={}", registry.display())]
        );
        assert!(launch.environment.ends_with(&[0, 0]));
        // Only remove the directory we created exclusively for this fixture.
        assert_eq!(root.parent(), Some(temp.as_path()));
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn job_owns_only_its_child_and_closes_it() -> io::Result<()> {
        // Re-enter this one test in a harmless process instead of starting VR.
        let worker = "PSVRP_TEST_CHILD";
        if env::var_os(worker).as_deref() == Some(std::ffi::OsStr::new("worker")) {
            std::thread::sleep(Duration::from_secs(8));
            return Ok(());
        }
        let job = Job::new()?;
        let environment = process::environment(&[(worker, Path::new("worker"))]);
        let child = job.spawn(
            &env::current_exe()?,
            "--exact steamvr::tests::job_owns_only_its_child_and_closes_it",
            &environment,
        )?;
        assert!(job.owns(child.id));
        assert!(!job.owns(std::process::id()));
        assert!(!child.wait(150)?);
        drop(job);
        assert!(child.wait(2000)?);
        Ok(())
    }
}
