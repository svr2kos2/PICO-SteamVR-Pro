use super::*;
use crate::steamvr::tests::with_user_fixture;

fn sample(name: &str) -> Patch {
    Patch {
        name: name.into(),
        stock: hash(b"abc"),
        patched: hash(b"aXYc!"),
        edits: vec![
            (1, STANDARD.encode("b"), STANDARD.encode("XY")),
            (1, String::new(), STANDARD.encode("!")),
        ],
    }
}

#[test]
fn pinned_manifest_has_only_distinct_pixel_shaders() {
    let patches = manifest();
    assert_eq!(patches.len(), 12);
    let mut names = std::collections::HashSet::new();
    for patch in patches {
        assert!(patch.name.starts_with("distort_") && patch.name.ends_with(".fxo"));
        assert_eq!(Path::new(&patch.name).components().count(), 1);
        assert!(names.insert(patch.name));
        assert_ne!(patch.stock, patch.patched);
        assert!(!patch.edits.is_empty());
        for (_, before, after) in patch.edits {
            assert_ne!(
                STANDARD.decode(before).unwrap(),
                STANDARD.decode(after).unwrap()
            );
        }
    }
}

#[test]
fn preflight_rollback_and_preserve_external_changes() -> io::Result<()> {
    with_user_fixture(|dir| {
        let patches = [sample("a"), sample("b")];
        let a = dir.join("a");
        let b = dir.join("b");
        fs::write(&a, b"abc")?;
        fs::write(&b, b"unknown")?;
        assert!(plan(dir, &patches).is_err());
        assert_eq!(fs::read(&a)?, b"abc");
        fs::write(&b, b"abc")?;
        let changes = plan(dir, &patches)?;
        fs::write(&b, b"updated")?;
        assert!(apply(&changes).is_err());
        assert_eq!(fs::read(&a)?, b"abc");
        assert_eq!(fs::read(&b)?, b"updated");
        assert_eq!(fs::read_dir(dir)?.count(), 2);
        fs::write(&a, b"aXYc!")?;
        restore(dir, &patches);
        assert_eq!(fs::read(&a)?, b"abc");
        assert_eq!(fs::read(&b)?, b"updated");
        Ok(())
    })
}

#[test]
fn adopt_interrupted_session_and_restore_exact_bytes() -> io::Result<()> {
    with_user_fixture(|dir| {
        let guard = lock(dir)?;
        assert!(lock(dir).is_err());
        let patches = [sample("a"), sample("b")];
        fs::write(dir.join("a"), b"aXYc!")?;
        fs::write(dir.join("b"), b"abc")?;
        let changes = plan(dir, &patches)?;
        assert_eq!(changes.len(), 1);
        apply(&changes)?;
        assert!(plan(dir, &patches)?.is_empty());
        drop(guard);
        let _guard = lock(dir)?;
        restore(dir, &patches);
        for patch in patches {
            assert_eq!(fs::read(dir.join(patch.name))?, b"abc");
        }
        Ok(())
    })
}

#[test]
fn corrupt_delta_or_unknown_compositor_cannot_install() -> io::Result<()> {
    with_user_fixture(|dir| {
        let mut patch = sample("a");
        fs::write(dir.join("a"), b"abc")?;
        patch.edits[0].2 = STANDARD.encode("xx");
        assert!(patch.prepare(dir, true).is_err());
        fs::create_dir_all(dir.join(r"bin\win64"))?;
        fs::write(dir.join(r"bin\win64\vrcompositor.exe"), b"unknown")?;
        assert!(Session::start(dir, dir)?.is_none());
        assert_eq!(fs::read(dir.join("a"))?, b"abc");
        Ok(())
    })
}

#[test]
#[ignore = "requires original SteamVR shader fixtures and an idle SteamVR"]
fn local_session_roundtrip() -> io::Result<()> {
    let source = PathBuf::from(std::env::var_os("PSVRP_SHADER_FIXTURE").expect("fixture root"));
    with_user_fixture(|root| {
        let dir = root.join(DIRECTORY);
        fs::create_dir_all(&dir)?;
        fs::create_dir_all(root.join(r"bin\win64"))?;
        fs::copy(
            source.join("vrcompositor.exe"),
            root.join(r"bin\win64\vrcompositor.exe"),
        )?;
        for patch in manifest() {
            fs::copy(
                source.join("stock").join(&patch.name),
                dir.join(&patch.name),
            )?;
        }
        let session = Session::start(root, root)?.expect("supported local fixture");
        for patch in manifest() {
            assert_eq!(
                fs::read(dir.join(&patch.name))?,
                fs::read(source.join("patched").join(&patch.name))?
            );
        }
        drop(session);
        for patch in manifest() {
            assert_eq!(
                fs::read(dir.join(&patch.name))?,
                fs::read(source.join("stock").join(&patch.name))?
            );
        }
        Ok(())
    })
}
