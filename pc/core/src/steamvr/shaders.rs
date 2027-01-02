//! Temporary SteamVR D3D11 coverage shaders. Only the two known states of
//! each file are interchangeable, even when recovering after a killed core.
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::digest::{SHA256, digest};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

const COMPOSITOR: &str = "98b4e16db76da25f1b2e0a63fbeac81f90ac9500f34e22f1b1b8dca414c763d9";
const DIRECTORY: &str = r"resources\shaders\d3d11";

#[derive(serde::Deserialize)]
struct Patch {
    name: String,
    stock: String,
    patched: String,
    // Unchanged byte count, original bytes, replacement bytes.
    edits: Vec<(usize, String, String)>,
}

fn manifest() -> Vec<Patch> {
    serde_json::from_str(include_str!("shaders/steamvr-2.19.7.json"))
        .expect("embedded shader manifest")
}

fn hash(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(64);
    for byte in digest(&SHA256, bytes).as_ref() {
        write!(out, "{byte:02x}").unwrap();
    }
    out
}

impl Patch {
    fn convert(&self, input: &[u8], forward: bool) -> io::Result<Vec<u8>> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, self.name.clone());
        let mut rest = input;
        let mut out = Vec::with_capacity(input.len());
        for (skip, old, new) in &self.edits {
            let (from, to) = if forward { (old, new) } else { (new, old) };
            let (same, tail) = rest.split_at_checked(*skip).ok_or_else(invalid)?;
            out.extend_from_slice(same);
            let from = STANDARD.decode(from).map_err(|_| invalid())?;
            rest = tail.strip_prefix(from.as_slice()).ok_or_else(invalid)?;
            out.extend(STANDARD.decode(to).map_err(|_| invalid())?);
        }
        out.extend_from_slice(rest);
        let expected = if forward { &self.patched } else { &self.stock };
        if hash(&out) != *expected {
            return Err(invalid());
        }
        Ok(out)
    }

    fn prepare(&self, dir: &Path, forward: bool) -> io::Result<Option<Change>> {
        let path = dir.join(&self.name);
        let meta = path.symlink_metadata()?;
        if !meta.is_file() || meta.len() > 64 * 1024 {
            return Err(io::Error::other(format!(
                "unexpected file {}",
                path.display()
            )));
        }
        let bytes = fs::read(&path)?;
        let current = hash(&bytes);
        let (from, to) = if forward {
            (&self.stock, &self.patched)
        } else {
            (&self.patched, &self.stock)
        };
        if current == *to {
            return Ok(None);
        }
        if current != *from {
            return Err(io::Error::other(format!("unrecognized {}", path.display())));
        }
        let after = self.convert(&bytes, forward)?;
        Ok(Some(Change {
            path,
            before: bytes,
            after,
        }))
    }
}

struct Change {
    path: PathBuf,
    before: Vec<u8>,
    after: Vec<u8>,
}

impl Change {
    fn write(&self, undo: bool) -> io::Result<()> {
        let (expected, data) = if undo {
            (&self.after, &self.before)
        } else {
            (&self.before, &self.after)
        };
        let temp = self
            .path
            .with_extension(format!("psvrp-{}.tmp", std::process::id()));
        let mut file = fs::File::create_new(&temp)?;
        let result = (|| {
            file.write_all(data)?;
            file.sync_all()?;
            drop(file);
            if !self.path.symlink_metadata()?.is_file() || fs::read(&self.path)? != *expected {
                return Err(io::Error::other("shader changed during replacement"));
            }
            fs::rename(&temp, &self.path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }
}

fn plan(dir: &Path, patches: &[Patch]) -> io::Result<Vec<Change>> {
    patches
        .iter()
        .filter_map(|p| p.prepare(dir, true).transpose())
        .collect()
}

fn apply(changes: &[Change]) -> io::Result<()> {
    for (index, change) in changes.iter().enumerate() {
        if let Err(e) = change.write(false) {
            for previous in changes[..index].iter().rev() {
                if let Err(error) = previous.write(true) {
                    eprintln!(
                        "SteamVR shader rollback {}: {error}",
                        previous.path.display()
                    );
                }
            }
            return Err(io::Error::new(
                e.kind(),
                format!("{}: {e}", change.path.display()),
            ));
        }
    }
    Ok(())
}

fn restore(dir: &Path, patches: &[Patch]) {
    // Steam updates or user edits to one file must not prevent recovery of
    // other known files. Never replace a third version with a stale backup.
    let mut count = 0;
    for patch in patches {
        match patch.prepare(dir, false) {
            Ok(None) => continue,
            Ok(Some(change)) => match change.write(false) {
                Ok(()) => count += 1,
                Err(e) => eprintln!("SteamVR shader restore {}: {e}", change.path.display()),
            },
            Err(e) => eprintln!("SteamVR shader left untouched: {e}"),
        }
    }
    if count > 0 {
        eprintln!("SteamVR passthrough restored {count} shaders");
    }
}

fn lock(root: &Path) -> io::Result<fs::File> {
    fs::create_dir_all(root)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("shaders.lock"))?;
    file.try_lock()?;
    Ok(file)
}

fn supported(runtime: &Path) -> io::Result<()> {
    if hash(&fs::read(runtime.join(r"bin\win64\vrcompositor.exe"))?) != COMPOSITOR {
        return Err(io::Error::other("unsupported vrcompositor version"));
    }
    Ok(())
}

pub(super) struct Session {
    _lock: fs::File,
    root: PathBuf,
    dir: PathBuf,
}

impl Session {
    pub(super) fn start(root: &Path, runtime: &Path) -> io::Result<Option<Self>> {
        let guard = lock(root)?;
        let dir = runtime.join(DIRECTORY);
        // Preflight the complete set before the first write. SteamVR remains
        // usable without background coverage on unknown or read-only installs.
        let result = supported(runtime)
            .and_then(|_| plan(&dir, &manifest()))
            .and_then(|changes| {
                super::require_stopped()?;
                apply(&changes)
            });
        if let Err(e) = result {
            eprintln!("SteamVR passthrough shaders skipped: {e}");
            return Ok(None);
        }
        eprintln!("SteamVR passthrough shaders active: {}", dir.display());
        Ok(Some(Self {
            _lock: guard,
            root: root.to_owned(),
            dir,
        }))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Job termination is asynchronous. A monitor launched by Steam can
        // also outlive vrserver. Don't block the listener on a slow monitor.
        let deadline = Instant::now() + Duration::from_secs(2);
        while super::require_stopped().is_err() {
            if Instant::now() >= deadline {
                eprintln!("SteamVR still busy, deferring shader restore");
                let root = self.root.clone();
                let dir = self.dir.clone();
                let _ = thread::Builder::new()
                    .name("shader-restore".into())
                    .spawn(move || {
                        for _ in 0..60 {
                            thread::sleep(Duration::from_secs(1));
                            if super::require_stopped().is_ok() {
                                // Reacquire the lock and recheck for a newer session.
                                if let Ok(_lock) = lock(&root)
                                    && super::require_stopped().is_ok()
                                {
                                    restore(&dir, &manifest());
                                }
                                break;
                            }
                        }
                    });
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        restore(&self.dir, &manifest());
    }
}

pub(crate) fn recover() {
    let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else {
        return;
    };
    let Ok((runtime, _)) = super::read_registry(&local) else {
        return;
    };
    let Ok(_lock) = lock(&local.join(r"PSVRP-Pro\steamvr")) else {
        return;
    };
    if supported(&runtime).is_ok() && super::require_stopped().is_ok() {
        restore(&runtime.join(DIRECTORY), &manifest());
    }
}

#[cfg(test)]
mod tests;
