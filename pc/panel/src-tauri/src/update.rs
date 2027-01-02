//! Portable Windows builds. Only the public stable release of our repository
//! can supply a download URL and digest. The WebView only sends a version.
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::{self, Read},
    os::windows::{fs::MetadataExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
};
use tauri::Manager;

const RELEASES: &str = "https://github.com/svr2kos2/PICO-SteamVR-Pro/releases";
const LATEST: &str = "https://api.github.com/repos/svr2kos2/PICO-SteamVR-Pro/releases/latest";
const MAX: u64 = 128 << 20;
static BUSY: Mutex<()> = Mutex::new(());

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
}
struct Package {
    version: String,
    url: String,
    size: u64,
    digest: String,
}

fn invalid() -> io::Error {
    io::Error::other("invalid release")
}

fn select(release: Release, current: &Version) -> io::Result<Option<Package>> {
    if release.draft || release.prerelease {
        return Ok(None);
    }
    let tag = release.tag_name;
    let version =
        Version::parse(tag.strip_prefix('v').ok_or_else(invalid)?).map_err(|_| invalid())?;
    if !version.pre.is_empty() || !version.build.is_empty() || version <= *current {
        return Ok(None);
    }
    let name = format!("PSVRP-{version}-Windows-x64.zip");
    let asset = release
        .assets
        .into_iter()
        .find(|a| a.name == name)
        .ok_or_else(invalid)?;
    let digest = asset
        .digest
        .as_deref()
        .and_then(|s| s.strip_prefix("sha256:"))
        .ok_or_else(invalid)?;
    if digest.len() != 64
        || !digest.bytes().all(|b| b.is_ascii_hexdigit())
        || !(1..=MAX).contains(&asset.size)
    {
        return Err(invalid());
    }
    Ok(Some(Package {
        version: version.to_string(),
        url: format!("{RELEASES}/download/{tag}/{name}"),
        size: asset.size,
        digest: digest.to_ascii_lowercase(),
    }))
}

fn system(exe: &str) -> io::Result<Command> {
    let root = std::env::var_os("SystemRoot").ok_or_else(invalid)?;
    let mut cmd = Command::new(PathBuf::from(root).join("System32").join(exe));
    cmd.creation_flags(0x08000000);
    Ok(cmd)
}

fn get(url: &str, limit: u64, timeout: u32) -> io::Result<Option<Vec<u8>>> {
    let result = system("curl.exe")?
        .args([
            "-q",
            "-sSL",
            "--max-redirs",
            "5",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--connect-timeout",
            "8",
            "--max-time",
            &timeout.to_string(),
            "--max-filesize",
            &limit.to_string(),
            "-A",
            "PSVRP-Updater",
            "-w",
            "%{http_code}",
            url,
        ])
        .output()?;
    if !result.status.success() || result.stdout.len() < 3 {
        return Err(invalid());
    }
    let mut data = result.stdout;
    let code = data.split_off(data.len() - 3);
    match code.as_slice() {
        b"200" if data.len() as u64 <= limit => Ok(Some(data)),
        b"404" => Ok(None),
        _ => Err(invalid()),
    }
}

fn latest() -> io::Result<Option<Package>> {
    let Some(data) = get(LATEST, 2 << 20, 15)? else {
        return Ok(None);
    };
    select(
        serde_json::from_slice(&data)?,
        &Version::parse(env!("CARGO_PKG_VERSION")).unwrap(),
    )
}

#[tauri::command]
pub async fn check_update() -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(|| latest().map(|p| p.map(|p| p.version)))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn open_release() -> Result<(), String> {
    system("cmd.exe")
        .and_then(|mut cmd| cmd.args(["/d", "/c", "start", "", RELEASES]).spawn())
        .map(|_| ())
        .map_err(|e| e.to_string())
}

// Refuse ambiguous Windows paths, reparse points, duplicate destinations and
// unbounded expansion. Never use an archive path as an absolute filename.
fn relative(name: &str) -> io::Result<PathBuf> {
    if !name.split('/').all(|part| {
        !part.is_empty()
            && !part.ends_with('.')
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    }) || !(matches!(
        name,
        "PSVRP.exe" | "psvrp-core.exe" | "LICENSE" | "THIRD-PARTY.txt"
    ) || name.starts_with("psvrp_pro/")
        || name.starts_with("psvrp_lighthouse/"))
    {
        return Err(invalid());
    }
    Ok(name.into())
}

fn checksum(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn unpack(data: &[u8], pkg: &Package, stage: &Path) -> io::Result<Vec<PathBuf>> {
    if data.len() as u64 != pkg.size || checksum(data) != pkg.digest {
        return Err(invalid());
    }
    let mut archive = zip::ZipArchive::new(io::Cursor::new(data))?;
    if archive.len() > 512 {
        return Err(invalid());
    }
    let mut paths = Vec::new();
    let mut seen = HashSet::new();
    let mut remaining = MAX * 2;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?;
        let rel = relative(file.name())?;
        if !seen.insert(file.name().to_ascii_lowercase())
            || !file.is_file()
            || file.size() > remaining
        {
            return Err(invalid());
        }
        let path = stage.join(&rel);
        fs::create_dir_all(path.parent().unwrap())?;
        let n = io::copy(
            &mut file.by_ref().take(remaining + 1),
            &mut fs::File::create_new(&path)?,
        )?;
        if n == 0 || n != file.size() {
            return Err(invalid());
        }
        remaining -= n;
        paths.push(rel);
    }
    for required in [
        "PSVRP.exe",
        "psvrp-core.exe",
        "psvrp_pro/bin/win64/driver_psvrp_pro.dll",
        "psvrp_lighthouse/bin/win64/driver_psvrp_lighthouse.dll",
        "psvrp_pro/openxr/psvrp_quad.dll",
    ] {
        if !paths.iter().any(|p| p == Path::new(required)) {
            return Err(invalid());
        }
    }
    paths.sort_by_key(|p| p == Path::new("PSVRP.exe"));
    Ok(paths)
}

fn prepare_destination(root: &Path, rel: &Path) -> io::Result<()> {
    let mut dir = root.to_owned();
    for part in rel.parent().unwrap() {
        dir.push(part);
        if !dir.try_exists()? {
            fs::create_dir(&dir)?;
        }
        let meta = dir.symlink_metadata()?;
        if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 {
            return Err(invalid());
        }
    }
    match root.join(rel).symlink_metadata() {
        Ok(meta) if meta.is_file() && meta.file_attributes() & 0x400 == 0 => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        _ => Err(invalid()),
    }
}

// The running panel and core can be renamed on the same volume. If a DLL
// is locked or the new process cannot start, put every old file back.
fn replace(
    root: &Path,
    stage: &Path,
    paths: &[PathBuf],
    launch: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let backup = tempfile::Builder::new()
        .prefix(".psvrp-previous-")
        .tempdir_in(root)?;
    let mut moved = Vec::new();
    let result = (|| {
        for rel in paths {
            prepare_destination(root, rel)?;
            let dest = root.join(rel);
            let old = backup.path().join(rel);
            let existed = dest.try_exists()?;
            if existed {
                fs::create_dir_all(old.parent().unwrap())?;
                fs::rename(&dest, &old)?;
            }
            moved.push((rel, existed));
            fs::rename(stage.join(rel), &dest)?;
        }
        launch()
    })();
    if result.is_err() {
        let mut failed = false;
        for (rel, existed) in moved.into_iter().rev() {
            let dest = root.join(rel);
            if existed {
                failed |= fs::rename(backup.path().join(rel), dest).is_err();
            } else if dest.exists() {
                failed |= fs::remove_file(dest).is_err();
            }
        }
        if failed {
            let _ = backup.keep();
        }
    } else {
        // Keep the previous portable build for manual recovery.
        let _ = backup.keep();
    }
    result
}

#[tauri::command]
pub async fn install_update(app: tauri::AppHandle, version: String) -> Result<(), String> {
    let pid = app.state::<crate::lifecycle::Core>().pid(false)?;
    crate::core::safe_to_update(pid).await?;
    tauri::async_runtime::spawn_blocking(move || {
        let _lock = BUSY.try_lock().map_err(|_| "busy".to_owned())?;
        let run = || -> io::Result<()> {
            let exe = std::env::current_exe()?;
            let root = exe.parent().ok_or_else(invalid)?;
            if !root.join("psvrp-core.exe").is_file() || !root.join("psvrp_pro").is_dir() {
                return Err(invalid());
            }
            let pkg = latest()?
                .filter(|p| p.version == version)
                .ok_or_else(invalid)?;
            let data = get(&pkg.url, pkg.size, 120)?.ok_or_else(invalid)?;
            let stage = tempfile::Builder::new()
                .prefix(".psvrp-next-")
                .tempdir_in(root)?;
            let paths = unpack(&data, &pkg, stage.path())?;
            tauri::async_runtime::block_on(crate::core::safe_to_update(pid))
                .map_err(io::Error::other)?;
            replace(root, stage.path(), &paths, || {
                Command::new(&exe)
                    .arg("--after-update")
                    .arg(std::process::id().to_string())
                    .current_dir(root)
                    .spawn()?;
                Ok(())
            })?;
            app.exit(0);
            Ok(())
        };
        run().map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

// The old instance owns the single-instance mutex until it exits.
pub fn wait_for_previous() {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new("--after-update")) {
        return;
    }
    if let Some(pid) = args.next().and_then(|v| v.to_str()?.parse().ok()) {
        // SAFETY: request only a waitable handle and close it after the wait.
        unsafe {
            let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            if !handle.is_null() {
                WaitForSingleObject(handle, 30000);
                CloseHandle(handle);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    fn release() -> Release {
        Release {
            tag_name: "v0.10.0".into(),
            draft: false,
            prerelease: false,
            assets: vec![Asset {
                name: "PSVRP-0.10.0-Windows-x64.zip".into(),
                size: 10,
                digest: Some(format!("sha256:{}", "a".repeat(64))),
            }],
        }
    }

    #[test]
    fn only_newer_stable_versions_with_digest() {
        let v = Version::new(0, 9, 0);
        assert_eq!(select(release(), &v).unwrap().unwrap().version, "0.10.0");
        assert!(
            select(release(), &Version::new(0, 10, 0))
                .unwrap()
                .is_none()
        );
        assert!(
            select(
                Release {
                    draft: true,
                    ..release()
                },
                &v
            )
            .unwrap()
            .is_none()
        );
        assert!(
            select(
                Release {
                    prerelease: true,
                    ..release()
                },
                &v
            )
            .unwrap()
            .is_none()
        );
        let mut missing = release();
        missing.assets[0].digest = None;
        assert!(select(missing, &v).is_err());
        for bad in [
            "psvrp_pro/../outside",
            "psvrp_pro/C:/app",
            "psvrp_pro/a\\b",
            "x.exe",
            "/PSVRP.exe",
        ] {
            assert!(relative(bad).is_err());
        }
    }

    #[test]
    fn verifies_archive_before_writing_and_requires_both_drivers() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer.start_file("PSVRP.exe", zip::write::SimpleFileOptions::default())?;
        writer.write_all(b"missing core")?;
        let bytes = writer.finish()?.into_inner();
        let mut pkg = select(release(), &Version::new(0, 1, 0))?.unwrap();
        pkg.size = bytes.len() as u64;
        assert!(unpack(&bytes, &pkg, temp.path()).is_err());
        assert!(!temp.path().join("PSVRP.exe").exists());
        pkg.digest = checksum(&bytes);
        assert!(unpack(&bytes, &pkg, temp.path()).is_err());
        Ok(())
    }

    #[test]
    fn replacement_rolls_back_locked_file_and_failed_launch() -> io::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        let root = tempfile::tempdir()?;
        let stage = tempfile::tempdir_in(root.path())?;
        let paths = [PathBuf::from("psvrp-core.exe"), PathBuf::from("PSVRP.exe")];
        for p in &paths {
            fs::write(root.path().join(p), b"old")?;
        }
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(root.path().join("PSVRP.exe"))?;
        for p in &paths {
            fs::write(stage.path().join(p), b"new")?;
        }
        assert!(replace(root.path(), stage.path(), &paths, || panic!()).is_err());
        drop(lock);
        for p in &paths {
            assert_eq!(fs::read(root.path().join(p))?, b"old");
        }
        for p in &paths {
            fs::write(stage.path().join(p), b"new")?;
        }
        assert!(replace(root.path(), stage.path(), &paths, || Err(invalid())).is_err());
        for p in &paths {
            assert_eq!(fs::read(root.path().join(p))?, b"old");
        }
        for p in &paths {
            fs::write(stage.path().join(p), b"new")?;
        }
        replace(root.path(), stage.path(), &paths, || Ok(()))?;
        for p in &paths {
            assert_eq!(fs::read(root.path().join(p))?, b"new");
        }
        Ok(())
    }

    #[test]
    #[ignore = "checks a local distribution zip without launching any program"]
    fn distribution_roundtrip() -> io::Result<()> {
        let data = fs::read(std::env::var_os("PSVRP_TEST_ZIP").unwrap())?;
        let mut pkg = select(release(), &Version::new(0, 1, 0))?.unwrap();
        pkg.size = data.len() as u64;
        pkg.digest = checksum(&data);
        let root = tempfile::tempdir()?;
        let stage = tempfile::tempdir_in(root.path())?;
        let paths = unpack(&data, &pkg, stage.path())?;
        replace(root.path(), stage.path(), &paths, || Ok(()))?;
        assert!(root.path().join("PSVRP.exe").is_file());
        Ok(())
    }
}
