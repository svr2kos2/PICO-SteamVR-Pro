//! The panel normally owns its core. When the user opts in, only a matching
//! managed instance may be resumed by a replacement panel.
#[cfg(windows)]
mod managed;
#[cfg(windows)]
use managed::Managed;
use std::{
    io,
    path::{Path, PathBuf},
    sync::Mutex,
};

fn companion() -> io::Result<PathBuf> {
    let file = std::env::current_exe()?.with_file_name("psvrp-core.exe");
    #[cfg(debug_assertions)]
    if !file.is_file() {
        return Ok(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../target/debug/psvrp-core.exe")
        );
    }
    Ok(file)
}

enum State {
    #[cfg(windows)]
    Running(Managed),
    Offline(String),
    Stopping,
}

impl State {
    fn start(exe: &Path, path: &Path) -> Self {
        #[cfg(windows)]
        match Managed::start(exe, path, true) {
            Ok(Some(process)) => Self::Running(process),
            Ok(None) => unreachable!("launch requested"),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                Self::Offline("未找到 psvrp-core.exe，请将它和 PSVRP.exe 放在同一目录。".into())
            }
            Err(e) => Self::Offline(format!("无法连接串流核心。{e}")),
        }
        #[cfg(not(windows))]
        Self::Offline("此版本仅支持 Windows。".into())
    }
}

/// Serialize launch, ownership changes, detach and shutdown. Regular media
/// and status requests never hold this lock while exchanging data.
pub struct Core {
    exe: PathBuf,
    path: PathBuf,
    state: Mutex<State>,
}

impl Core {
    fn path() -> io::Result<PathBuf> {
        Ok(
            PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(io::ErrorKind::NotFound)?)
                .join("PSVRP-Pro")
                .join("panel-v1.json"),
        )
    }
    pub fn start() -> io::Result<Self> {
        Ok(Self::at(companion()?, Self::path()?))
    }
    fn at(exe: PathBuf, path: PathBuf) -> Self {
        Self {
            state: Mutex::new(State::start(&exe, &path)),
            exe,
            path,
        }
    }

    pub fn quit_background() -> io::Result<()> {
        #[cfg(windows)]
        {
            let path = Self::path()?;
            if let Some(process) = Managed::start(&companion()?, &path, false)? {
                process.shutdown(&path);
            }
        }
        Ok(())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn pid(&self, retry: bool) -> Result<u32, String> {
        let mut state = self.lock();
        #[cfg(windows)]
        if let State::Running(process) = &*state {
            match process.alive() {
                Ok(true) => return Ok(process.pid()),
                Ok(false) => *state = State::Offline("串流核心已退出，请重新连接。".into()),
                Err(e) => return Err(format!("无法检查串流核心状态。{e}")),
            }
        }
        if retry && matches!(*state, State::Offline(_)) {
            *state = State::start(&self.exe, &self.path);
        }
        match &*state {
            #[cfg(windows)]
            State::Running(process) => Ok(process.pid()),
            State::Offline(reason) => Err(reason.clone()),
            State::Stopping => Err("PSVRP 正在退出。".into()),
        }
    }

    pub fn independent(&self) -> Result<bool, String> {
        match &*self.lock() {
            #[cfg(windows)]
            State::Running(process) => Ok(process.independent),
            State::Offline(reason) => Err(reason.clone()),
            State::Stopping => Err("PSVRP 正在退出。".into()),
        }
    }
    pub fn change(&self, enabled: bool) -> Result<bool, String> {
        match &mut *self.lock() {
            #[cfg(windows)]
            State::Running(process) => {
                process
                    .change(&self.path, enabled)
                    .map_err(|e| format!("无法切换核心独立运行。{e}"))?;
                Ok(process.independent)
            }
            State::Offline(reason) => Err(reason.clone()),
            State::Stopping => Err("PSVRP 正在退出。".into()),
        }
    }

    pub fn detach(&self) -> bool {
        #[cfg(windows)]
        {
            let mut state = self.lock();
            if let State::Running(process) = &*state
                && process.independent
            {
                *state = State::Stopping;
                return true;
            }
        }
        false
    }

    pub fn shutdown(&self) {
        let state = std::mem::replace(&mut *self.lock(), State::Stopping);
        #[cfg(windows)]
        if let State::Running(process) = state {
            process.shutdown(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polling_does_not_respawn_and_exit_rejects_restarts() {
        let core = Core {
            exe: PathBuf::new(),
            state: Mutex::new(State::Offline("offline".into())),
            path: PathBuf::new(),
        };
        assert_eq!(core.pid(false), Err("offline".into()));
        assert!(!core.detach());
        core.shutdown();
        core.shutdown();
        assert!(core.pid(true).is_err());
        assert!(core.change(true).is_err());
    }
}
