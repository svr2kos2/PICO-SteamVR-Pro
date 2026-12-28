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

pub(super) fn room_overrides(
    root: &Path,
    runtime: &Path,
) -> io::Result<Vec<(&'static str, PathBuf)>> {
    if !crate::alignment::is_openhouse(&fs::read(runtime.join(BACKEND))?) {
        return Ok(Vec::new());
    }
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

pub(super) fn prepare(
    runtime: &Path,
    config: &Path,
    paths: &mut Value,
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
    let settings = read_json(&config.join("steamvr.vrsettings"))?;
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
    let drivers = paths["external_drivers"]
        .as_array_mut()
        .ok_or_else(|| io::Error::other("missing session driver list"))?;
    for entry in drivers.iter().filter_map(Value::as_str) {
        let dir = Path::new(entry);
        let manifest = read_json(&dir.join("driver.vrdrivermanifest")).unwrap_or_default();
        if ["openhouse", "lighthouse"].iter().any(|id| {
            manifest["name"]
                .as_str()
                .is_some_and(|n| n.eq_ignore_ascii_case(id))
                || dir
                    .join(r"bin\win64")
                    .join(format!("driver_{id}.dll"))
                    .is_file()
        }) {
            return Err(io::Error::other(
                "external tracking provider already present",
            ));
        }
    }
    drivers.push(json!(local_path(module)?));
    Ok(())
}
