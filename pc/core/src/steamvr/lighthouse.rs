//! Opt-in experiment. Register the proxy only in this process tree.
//! Its driver defaults disable the built-in provider for this launch.
use super::{local_path, read_json};
use serde_json::{Value, json};
use std::{io, path::Path};

pub(super) const NAME: &str = "psvrp_lighthouse";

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
    if !runtime
        .join(r"drivers\lighthouse\bin\win64\driver_lighthouse.dll")
        .is_file()
    {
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
