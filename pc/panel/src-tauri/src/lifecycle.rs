//! The app owns the core across WebView lifetimes. A standalone diagnostic
//! service is never adopted or stopped by this process.
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Mutex,
};
#[cfg(windows)]
use {
    std::os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    windows_sys::Win32::{
        Foundation::WAIT_OBJECT_0,
        System::{
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
                SetInformationJobObject,
            },
            Threading::{CREATE_NO_WINDOW, WaitForSingleObject},
        },
    },
};

#[cfg(windows)]
fn private_job() -> io::Result<OwnedHandle> {
    // SAFETY: unnamed, non-inheritable. This process is the sole owner.
    let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateJobObjectW returned a fresh, valid handle.
    let job = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: the buffer has the documented limits type and outlives the call.
    if unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&limits).cast(),
            size_of_val(&limits) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(job)
}

fn companion() -> io::Result<PathBuf> {
    let file = std::env::current_exe()?.with_file_name("psvrp-core.exe");
    // Tauri dev builds the panel separately from the root Cargo workspace.
    #[cfg(debug_assertions)]
    if !file.is_file() {
        return Ok(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../target/debug/psvrp-core.exe")
        );
    }
    Ok(file)
}

struct Managed {
    child: Child,
    #[cfg(windows)]
    job: OwnedHandle,
}

impl Managed {
    #[cfg(windows)]
    fn spawn(exe: &Path) -> io::Result<Self> {
        let job = private_job()?;
        let child = Command::new(exe)
            .args(["serve", "--managed"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .current_dir(exe.parent().ok_or(io::ErrorKind::InvalidInput)?)
            .spawn()?;
        let mut owned = Managed { child, job };
        // SAFETY: both handles belong to this instance. The child waits for
        // the grant below, so even a crash before assignment leaves it at EOF.
        if unsafe {
            AssignProcessToJobObject(owned.job.as_raw_handle(), owned.child.as_raw_handle())
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        owned
            .child
            .stdin
            .as_mut()
            .ok_or(io::ErrorKind::BrokenPipe)?
            .write_all(&[1])?;
        Ok(owned)
    }

    #[cfg(not(windows))]
    fn spawn(_: &Path) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

impl Drop for Managed {
    fn drop(&mut self) {
        // EOF lets the server stop accepting requests and drop its state.
        drop(self.child.stdin.take());
        #[cfg(windows)]
        {
            // SAFETY: the owned process handle remains live through this wait.
            if unsafe { WaitForSingleObject(self.child.as_raw_handle(), 4500) } != WAIT_OBJECT_0 {
                // Only our own handle, never a process located by name or PID.
                let _ = self.child.kill();
            }
            let _ = self.child.try_wait();
        }
        // On unexpected app termination Windows closes the job handle itself.
    }
}

enum State {
    Running(Managed),
    Offline(String),
    Stopping,
}

impl State {
    fn start() -> Self {
        match companion().and_then(|p| Managed::spawn(&p)) {
            Ok(process) => Self::Running(process),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                Self::Offline("未找到 psvrp-core.exe，请将它和 PSVRP.exe 放在同一目录。".into())
            }
            Err(e) => Self::Offline(format!("无法启动串流核心。{e}")),
        }
    }
}

/// All start/retry/stop decisions share the lock. IPC itself never holds it.
pub struct Core(Mutex<State>);

impl Core {
    pub fn start() -> Self {
        Self(Mutex::new(State::start()))
    }

    pub fn pid(&self, retry: bool) -> Result<u32, String> {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let State::Running(managed) = &mut *state {
            match managed.child.try_wait() {
                Ok(None) => return Ok(managed.child.id()),
                Ok(Some(status)) => {
                    *state = State::Offline(format!("串流核心已退出（{status}），请重新连接。"));
                }
                Err(e) => return Err(format!("无法检查串流核心状态。{e}")),
            }
        }
        if retry && matches!(*state, State::Offline(_)) {
            *state = State::start();
        }
        match &*state {
            State::Running(managed) => Ok(managed.child.id()),
            State::Offline(reason) => Err(reason.clone()),
            State::Stopping => Err("PSVRP 正在退出。".into()),
        }
    }

    pub fn shutdown(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = State::Stopping;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polling_does_not_respawn_and_exit_rejects_restarts() {
        let core = Core(Mutex::new(State::Offline("offline".into())));
        assert_eq!(core.pid(false), Err("offline".into()));
        core.shutdown();
        core.shutdown();
        assert!(core.pid(true).is_err());
    }

    #[cfg(all(windows, debug_assertions))]
    #[test]
    #[ignore = "requires the debug psvrp-core.exe built by the root Cargo workspace"]
    fn managed_restart() {
        let core = Core::start();
        let original = core.pid(false).unwrap();
        assert_eq!(core.pid(true).unwrap(), original);
        crate::core::assert_serving(original);
        {
            let mut state = core.0.lock().unwrap();
            let State::Running(managed) = &mut *state else {
                panic!("missing owned child")
            };
            managed.child.kill().unwrap();
            managed.child.wait().unwrap();
        }
        assert!(core.pid(false).is_err());
        assert!(core.pid(false).is_err());
        let replacement = core.pid(true).unwrap();
        assert_eq!(core.pid(true).unwrap(), replacement);
        crate::core::assert_serving(replacement);
        core.shutdown();
        assert!(core.pid(true).is_err());
    }

    #[test]
    fn missing_child_fails_without_attaching_to_an_existing_service() {
        let missing = std::env::current_exe()
            .unwrap()
            .with_file_name("psvrp-no-such-test-binary.exe");
        assert!(Managed::spawn(&missing).is_err());
    }
}
