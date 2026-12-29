//! Register the proxy only in this process tree.
//! Its driver defaults disable the built-in provider for this launch.
use super::{local_path, read_json};
use serde_json::{Value, json};
use std::{
    fs, io,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
};
use windows_sys::Win32::{
    Foundation::MAX_PATH,
    Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, GetShortPathNameW},
};

pub(super) const NAME: &str = "psvrp_lighthouse";
const BACKEND: &str = r"drivers\lighthouse\bin\win64\driver_lighthouse.dll";

// OpenHouse 1.0.5 reads LH_ROOM_MAP via narrow getenv, then treats those
// bytes as UTF-8. Never pass a lossy spelling or fall back to its user map.
fn room_directory(directory: &Path) -> io::Result<PathBuf> {
    let fits = |path: &Path| {
        path.is_absolute()
            && path.as_os_str().is_ascii()
            && path.as_os_str().len() + r"\lighthousedb.json.tmp".len() < MAX_PATH as usize
    };
    if fits(directory) {
        return Ok(directory.to_owned());
    }
    let input: Vec<u16> = directory.as_os_str().encode_wide().chain([0]).collect();
    let mut short = [0u16; MAX_PATH as usize];
    // SAFETY: input is terminated, and the output length is in UTF-16 units.
    let n = unsafe { GetShortPathNameW(input.as_ptr(), short.as_mut_ptr(), MAX_PATH) } as usize;
    if n > 0 && n < short.len() {
        let alias = PathBuf::from(String::from_utf16_lossy(&short[..n]));
        // Volumes without 8.3 support may simply return the original name.
        if fits(&alias) {
            return Ok(alias);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        format!(
            "无法为 OpenHouse 房间目录取得可用的 ASCII 路径，已取消启动以保护原有地图。请检查路径长度或短文件名支持。{}",
            directory.display()
        ),
    ))
}

pub(super) fn room_overrides(root: &Path) -> io::Result<Vec<(&'static str, PathBuf)>> {
    // Persist across runs, separate from both SteamVR config and %APPDATA%\lh.
    // The driver places hostframe.json beside LH_ROOM_MAP automatically.
    let directory = root.join("openhouse");
    fs::create_dir_all(&directory)?;
    if fs::symlink_metadata(&directory)?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::other("OpenHouse 独立房间目录不能指向其他目录。"));
    }
    let dir = room_directory(&directory)?;
    // Keep LH_STEAM_CONFIG_DIR intact for device settings and learned IMU
    // data. Disable room import and export, even with inherited LH_* settings.
    Ok(vec![
        ("LH_ROOM_MAP", dir.join("roommap.json")),
        ("LH_HOST_FRAME", "openhouse".into()),
        ("LH_STEAM_DB", "-".into()),
        ("LH_REFERENCE_DB", dir.join("lighthousedb.json")),
        ("PSVRP_OPENHOUSE_ROOM", "1".into()),
    ])
}

#[derive(Default)]
pub(super) struct Setup {
    pub proxy_enabled: bool,
    pub room_env: Vec<(&'static str, PathBuf)>,
}

// A missing Lighthouse installation is supported. An unreadable backend
// must not silently send OpenHouse to the user's original room.
fn openhouse(path: &Path) -> io::Result<bool> {
    match fs::read(path) {
        Ok(bytes) => Ok(crate::alignment::is_openhouse(&bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

pub(super) fn prepare(
    root: &Path,
    runtime: &Path,
    config: &Path,
    paths: &mut Value,
    module: &Path,
) -> io::Result<Setup> {
    let drivers = paths["external_drivers"]
        .as_array_mut()
        .ok_or_else(|| io::Error::other("missing session driver list"))?;
    let mut isolated = openhouse(&runtime.join(BACKEND))?;
    let mut external = false;
    for entry in drivers.iter().filter_map(Value::as_str) {
        let dir = Path::new(entry);
        let manifest = read_json(&dir.join("driver.vrdrivermanifest")).unwrap_or_default();
        let name = manifest["name"].as_str().unwrap_or_default();
        if name.eq_ignore_ascii_case("openhouse")
            || dir.join(r"bin\win64\driver_openhouse.dll").is_file()
        {
            external = true;
            isolated = true;
        }
        let dll = dir.join(r"bin\win64\driver_lighthouse.dll");
        if name.eq_ignore_ascii_case("lighthouse") || dll.is_file() {
            external = true;
            isolated = isolated || openhouse(&dll)?;
        }
    }
    // Provider selection and map ownership are independent. A conflict may
    // disable our proxy, but the provider SteamVR starts must use our map.
    let room_env = if isolated {
        room_overrides(root)?
    } else {
        Vec::new()
    };
    let proxy_enabled = if external {
        eprintln!("Skipping Lighthouse proxy: external tracking provider already present");
        false
    } else {
        register(runtime, config, drivers, module)
            .inspect_err(|e| eprintln!("Skipping Lighthouse proxy: {e}"))
            .is_ok()
    };
    Ok(Setup {
        proxy_enabled,
        room_env,
    })
}

fn register(
    runtime: &Path,
    config: &Path,
    drivers: &mut Vec<Value>,
    module: &Path,
) -> io::Result<()> {
    if !module.is_absolute()
        || !module
            .join(r"bin\win64\driver_psvrp_lighthouse.dll")
            .is_file()
        || read_json(&module.join("driver.vrdrivermanifest"))?["name"] != NAME
        || read_json(&module.join(r"resources\settings\default.vrsettings"))?["driver_lighthouse"]["enable"]
            != false
    {
        return Err(io::Error::other("invalid proxy module"));
    }
    if !runtime.join(BACKEND).is_file() {
        return Err(io::Error::other("no installed lighthouse driver"));
    }
    let settings = match read_json(&config.join("steamvr.vrsettings")) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Value::Null,
        other => other?,
    };
    // Never override an explicit enable/disable, safe mode, or forced HMD.
    if !settings["driver_lighthouse"]["enable"].is_null()
        || settings["driver_lighthouse"]["blocked_by_safe_mode"] == true
        || settings["driver_psvrp_lighthouse"]["blocked_by_safe_mode"] == true
        || settings["driver_psvrp_lighthouse"]["enable"] == false
        || settings["steamvr"]["forcedDriver"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    {
        return Err(io::Error::other("driver preference or safe mode conflict"));
    }
    drivers.push(json!(local_path(module)?));
    Ok(())
}
