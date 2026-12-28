//! Private SteamVR launch. Only the two processes we start (and their
//! descendants) inherit these paths. Never register a driver globally.

mod inputs;
mod process;
mod quad;

use process::{Child, Job, running};
use serde::Deserialize;
use serde_json::json;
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

#[derive(Deserialize)]
struct Paths {
    runtime: Vec<PathBuf>,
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

fn runtime_path(local: &Path) -> io::Result<PathBuf> {
    let file = local.join(r"openvr\openvrpaths.vrpath");
    let bytes = fs::read(&file).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "请先安装并运行一次 SteamVR。读取 {} 失败：{error}",
                file.display()
            ),
        )
    })?;
    // Deliberately ignore the user's config, log and external driver lists.
    let Paths { runtime } =
        serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))?;
    let first = runtime
        .first()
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
    Ok(root)
}

struct Launch {
    bin: PathBuf,
    directory: PathBuf,
    environment: Vec<u16>,
}

impl Launch {
    fn prepare(
        root: &Path,
        runtime: &Path,
        driver: &Path,
        quad: bool,
        hands: bool,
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
        let config = if hands {
            root.join("input-config")
        } else {
            directory.join("config")
        };
        let logs = directory.join("logs");
        let registry = directory.join("openvrpaths.vrpath");
        fs::create_dir_all(&config)?;
        fs::create_dir(&logs)?;
        let paths = json!({
            "jsonid": "vrpathreg", "version": 1, "runtime": [runtime],
            "external_drivers": [driver], "config": [config], "log": [logs]
        });
        // Only a headset with an initialized hand tracker can dismiss the
        // dashboard. Never enable it for a legacy or permission-denied session.
        let mut owned = json!({
            "steamvr": {
                "forcedDriver": DRIVER, "activateMultipleDrivers": false,
                "motionSmoothing": false, "enableHomeApp": false, "ipd": 0.064,
                "supersampleManualOverride": true, "supersampleScale": 1.0,
                "startDashboardFromAppLaunch": false, "startOverlayAppsFromDashboard": false
            },
            "driver_psvrp_pro": { "enable": true, "hands": hands },
            "dashboard": { "enableDashboard": hands },
            "power": { "pauseCompositorOnStandby": false }
        });
        if hands {
            // The dashboard still draws a ray over empty space at length zero.
            // Set its width before vrcompositor starts. Keep the intersection
            // cursor and the user's length, opacity and scale preferences.
            owned["dashboard"]["laserRayWidthScale"] = json!(0.0);
        }
        let settings = inputs::merge_settings(&config, owned)?;
        // Match the HMD universe without importing another room's boundaries.
        // A stationary, nonzero bootstrap area avoids VRMonitor C201/C203.
        let origin = json!({"translation": [0,0,0], "yaw": 0});
        let room = json!({
            "jsonid": "chaperone_info", "version": 5,
            "universes": [{
                "universeID": UNIVERSE.to_string(), "standing": origin, "seated": origin,
                "play_area": [0.01, 0.01], "collision_bounds": []
            }]
        });
        fs::write(&registry, serde_json::to_vec_pretty(&paths)?)?;
        crate::settings::persist(&settings, &config.join("steamvr.vrsettings"))?;
        fs::write(
            config.join("chaperone_info.vrchap"),
            serde_json::to_vec_pretty(&room)?,
        )?;
        let environment = process::environment(&[
            ("VR_PATHREG_OVERRIDE", &registry),
            ("VR_CONFIG_PATH", &config),
            ("VR_LOG_PATH", &logs),
            ("VR_OVERRIDE", runtime),
            ("PSVRP_QUAD_VIEWS", Path::new(if quad { "1" } else { "0" })),
        ]);
        Ok(Self {
            bin: runtime.join(r"bin\win64"),
            directory,
            environment,
        })
    }
}

fn require_stopped() -> io::Result<()> {
    if let Some((id, name)) = running()?.first() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("检测到 SteamVR 正在运行（{name}，PID {id}），请先正常退出。"),
        ));
    }
    Ok(())
}

pub struct Runtime {
    layer: Option<quad::Registration>,
    driver: PathBuf,
    job: Job,
    server: Child,
    launch: Launch,
    started: Instant,
    startup_sent: bool,
}

impl Runtime {
    pub fn launch(
        driver: &Path,
        quad: bool,
        sources: Option<&[crate::gestures::Source]>,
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
        let runtime = runtime_path(&local)?;
        let root = local.join(r"PSVRP-Pro\steamvr");
        let prepared = if let Some(layout) = sources {
            inputs::stage(&root, &driver, layout)?
        } else {
            driver.clone()
        };
        let launch = Launch::prepare(&root, &runtime, &prepared, quad, sources.is_some())?;
        let job = Job::new()?;
        require_stopped()?;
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
            layer: None,
            driver,
            job,
            server,
            launch,
            started: Instant::now(),
            startup_sent: false,
        })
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

    pub fn server_pid(&self) -> io::Result<Option<u32>> {
        Ok(self.server.alive()?.then_some(self.server.id))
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
                        return Err(io::Error::new(
                            io::ErrorKind::AlreadyExists,
                            format!("启动冲突，检测到另一会话的 {name}（PID {pid}）"),
                        ));
                    }
                }
                self.job.spawn(
                    &self.launch.bin.join("vrstartup.exe"),
                    "",
                    &self.launch.environment,
                )?;
                // The whole process environment is needed only at startup.
                self.launch.environment = Vec::new();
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
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.layer.take();
        // First allow the monitor to close normally. The private job also
        // handles startup failures and abrupt termination of the core.
        if self.job.close_monitor() {
            let _ = self.server.wait(2000);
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
        let launch = Launch::prepare(&root, &runtime, &driver, false, false)?;
        let other = Launch::prepare(&root, &runtime, &driver, true, true)?;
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
        fs::write(
            config.join("steamvr.vrsettings"),
            serde_json::to_vec(&changed)?,
        )?;
        fs::write(config.join("test-binding.json"), b"{}")?;
        let next = Launch::prepare(&root, &runtime, &driver, false, true)?;
        let paths = load(next.directory.join("openvrpaths.vrpath"))?;
        assert_eq!(paths["config"], json!([config]));
        let retained = load(config.join("steamvr.vrsettings"))?;
        assert_eq!(retained["input"], changed["input"]);
        assert_eq!(retained["dashboard"]["laserRayWidthScale"], 0.0);
        assert_eq!(retained["dashboard"]["laserLength"], 0.8);
        assert_eq!(retained["dashboard"]["cursorScale"], 1.25);
        assert_eq!(retained["steamvr"]["forcedDriver"], DRIVER);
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
