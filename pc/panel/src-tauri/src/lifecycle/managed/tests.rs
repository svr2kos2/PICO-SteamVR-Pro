use super::super::{Core, State, companion};
use super::*;
use windows_sys::Win32::System::Threading::GetExitCodeProcess;

fn wait_for_exit(handle: &OwnedHandle, clean: bool) {
    // SAFETY: this is a duplicate of the test child's process handle.
    unsafe {
        assert_eq!(
            WaitForSingleObject(handle.as_raw_handle(), 6000),
            WAIT_OBJECT_0
        );
        if clean {
            let mut code = 1;
            assert_ne!(GetExitCodeProcess(handle.as_raw_handle(), &mut code), 0);
            assert_eq!(code, 0);
        }
    }
}

fn process(core: &Core) -> OwnedHandle {
    let guard = core.lock();
    let State::Running(owner) = &*guard else {
        panic!("missing child")
    };
    owner.process.try_clone().unwrap()
}

#[test]
fn missing_child_fails_without_attaching_to_an_existing_service() {
    let missing = std::env::current_exe()
        .unwrap()
        .with_file_name("psvrp-no-such-test-binary.exe");
    assert!(Managed::spawn(&missing, &missing.with_extension("json"), false).is_err());
}

#[test]
#[ignore = "requires the debug psvrp-core.exe built by the root Cargo workspace"]
fn managed_restart() -> io::Result<()> {
    // No drivers, listening ports, personal settings or application singleton.
    let root = std::env::temp_dir().join(format!("psvrp-owner-{}", Uuid::new_v4()));
    fs::create_dir(&root)?;
    let exe = root.join("psvrp-core.exe");
    let path = root.join("panel-v1.json");
    fs::copy(companion()?, &exe)?;
    let start = || Core::at(exe.clone(), path.clone());
    let core = start();
    let original = core.pid(false).unwrap();
    assert_eq!(core.pid(true).unwrap(), original);
    crate::core::assert_serving(original);
    assert!(!core.independent().unwrap());
    assert!(!core.detach());
    let child = process(&core);
    {
        let guard = core.lock();
        let State::Running(owner) = &*guard else {
            panic!()
        };
        // SAFETY: terminate only the job created for this disposable test.
        assert_ne!(
            unsafe { TerminateJobObject(owner.job.as_raw_handle(), 1) },
            0
        );
    }
    wait_for_exit(&child, false);
    assert!(core.pid(false).is_err());
    assert!(core.pid(false).is_err());
    let replacement = core.pid(true).unwrap();
    crate::core::assert_serving(replacement);
    assert!(core.change(true).unwrap());
    let child = process(&core);
    assert!(core.detach());
    core.shutdown();
    assert!(core.pid(true).is_err());
    crate::core::assert_serving(replacement);
    let session = Settings::read(&path)?.session.unwrap();
    assert!(
        Managed::recover(
            &exe,
            Session {
                pid: std::process::id(),
                ..session
            },
            true
        )
        .is_err()
    );
    assert!(Managed::recover(&std::env::current_exe()?, session, true).is_err());
    let panel = start();
    assert_eq!(panel.pid(false).unwrap(), replacement);
    drop(panel); // the panel exits without sending a shutdown request
    crate::core::assert_serving(replacement);
    let panel = start();
    assert_eq!(panel.pid(false).unwrap(), replacement);
    assert!(!panel.change(false).unwrap());
    assert!(!panel.detach());
    drop(panel);
    wait_for_exit(&child, false);

    let panel = start();
    assert!(!panel.independent().unwrap());
    assert!(panel.change(true).unwrap());
    let child = process(&panel);
    panel.shutdown();
    wait_for_exit(&child, true);
    assert!(Settings::read(&path)?.independent);

    // Start already independent. Quit from a fresh process with no panel.
    let panel = start();
    assert!(panel.independent().unwrap());
    let child = process(&panel);
    let pid = panel.pid(false).unwrap();
    assert!(panel.detach());
    let background = Managed::start(&exe, &path, false)?.unwrap();
    assert_eq!(background.pid(), pid);
    background.shutdown(&path);
    wait_for_exit(&child, true);
    assert!(Managed::start(&exe, &path, false)?.is_none());

    let panel = start();
    assert!(!panel.change(false).unwrap());
    let child = process(&panel);
    panel.shutdown();
    wait_for_exit(&child, true);
    fs::remove_file(path)?;
    fs::remove_file(exe)?;
    fs::remove_dir(root)?;
    Ok(())
}
