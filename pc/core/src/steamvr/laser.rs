use super::{Child, Path, PathBuf, Value, io, read_json};
use std::ops::Deref;

const WIDTH: &str = "laserRayWidthScale";

// IVRSettings returns the effective value even when a user key is absent.
// Tell the driver whether to remove the temporary key or restore a number.
pub(super) struct Preference {
    file: PathBuf,
    original: Option<Value>,
}

impl Preference {
    pub(super) fn read(config: &Path) -> Option<Self> {
        let file = config.join("steamvr.vrsettings");
        let settings = match read_json(&file) {
            Ok(value) => value,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Value::Null,
            Err(_) => return None,
        };
        let original = settings["dashboard"].get(WIDTH).cloned();
        if original.as_ref().is_some_and(|x| !x.is_number()) {
            return None;
        }
        Some(Self { file, original })
    }

    pub(super) fn mode(&self) -> &'static Path {
        Path::new(if self.original.is_some() { "1" } else { "0" })
    }

    // A killed vrserver cannot run driver Cleanup. Merge only our temporary
    // zero into the latest file, preserving any other SteamVR changes.
    fn recover(&self) -> io::Result<()> {
        let mut settings = read_json(&self.file)?;
        if settings["dashboard"][WIDTH].as_f64() != Some(0.)
            || self.original.as_ref().and_then(Value::as_f64) == Some(0.)
        {
            return Ok(());
        }
        if let Some(value) = &self.original {
            settings["dashboard"][WIDTH] = value.clone();
        } else if let Some(dashboard) = settings["dashboard"].as_object_mut() {
            dashboard.remove(WIDTH);
        }
        crate::settings::persist(&settings, &self.file)
    }
}

pub(super) struct Server(pub Child, pub Option<Preference>);

impl Deref for Server {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.0
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(pref) = &self.1
            && self.wait(1500).unwrap_or(false)
            && super::running().is_ok_and(|v| {
                !v.iter()
                    .any(|(_, n)| n.eq_ignore_ascii_case("vrserver.exe"))
            })
            && let Err(e) = pref.recover()
        {
            eprintln!("SteamVR laser width restore: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn recover_only_session_width() -> io::Result<()> {
        super::super::tests::with_user_fixture(|config| {
            let file = config.join("steamvr.vrsettings");
            for width in [None, Some(0.8), Some(0.)] {
                let mut settings = json!({"dashboard":{}});
                if let Some(w) = width {
                    settings["dashboard"][WIDTH] = json!(w);
                }
                std::fs::write(&file, settings.to_string())?;
                let pref = Preference::read(config).unwrap();
                assert_eq!(
                    pref.mode(),
                    Path::new(if width.is_some() { "1" } else { "0" })
                );
                settings["dashboard"]["laserLength"] = json!(0.7);
                for current in [0., 1.2] {
                    let mut changed = settings.clone();
                    changed["dashboard"][WIDTH] = json!(current);
                    std::fs::write(&file, changed.to_string())?;
                    pref.recover()?;
                    assert_eq!(
                        read_json(&file)?,
                        if current == 0. {
                            settings.clone()
                        } else {
                            changed
                        }
                    );
                }
            }
            Ok(())
        })
    }
}
