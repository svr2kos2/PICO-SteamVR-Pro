//! Each launch gets a private job. Independent mode keeps one extra handle
//! alive in the core, so the same job survives replacement of the panel.
use crate::core::pipe;
#[cfg(all(test, debug_assertions))]
mod tests;
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs,
    io::{self, Write},
    os::windows::{
        ffi::OsStringExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use uuid::Uuid;
use windows_sys::Win32::{
    Foundation::{
        ERROR_ALREADY_EXISTS, ERROR_INVALID_PARAMETER, GetLastError, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectExtendedLimitInformation, OpenJobObjectW, SetInformationJobObject,
            TerminateJobObject,
        },
        SystemServices::{JOB_OBJECT_QUERY, JOB_OBJECT_TERMINATE},
        Threading::{
            CREATE_NO_WINDOW, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            QueryFullProcessImageNameW, WaitForSingleObject,
        },
    },
};

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Session {
    pid: u32,
    nonce: Uuid,
}

#[derive(Default, Serialize, Deserialize)]
struct Settings {
    independent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session: Option<Session>,
}

impl Settings {
    fn read(path: &Path) -> io::Result<Self> {
        match fs::read(path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    fn write(&self, path: &Path) -> io::Result<()> {
        let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        fs::create_dir_all(dir)?;
        let temp = dir.join(format!("panel-{}.tmp", Uuid::new_v4()));
        let bytes = serde_json::to_vec(self)?;
        let result = fs::write(&temp, bytes).and_then(|()| fs::rename(&temp, path));
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result
    }
}

fn job_name(nonce: Uuid) -> Vec<u16> {
    format!(r"Local\PSVRP.Pro.Core.Job.{}", nonce.simple())
        .encode_utf16()
        .chain([0])
        .collect()
}

fn private_job(nonce: Uuid) -> io::Result<OwnedHandle> {
    // SAFETY: the name is NUL-terminated. Never assign to a pre-existing job.
    let raw = unsafe { CreateJobObjectW(std::ptr::null(), job_name(nonce).as_ptr()) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateJobObjectW returned a fresh, non-inheritable handle.
    let job = unsafe { OwnedHandle::from_raw_handle(raw) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: job and its limits are live throughout the call.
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

pub(super) struct Managed {
    process: OwnedHandle,
    job: OwnedHandle,
    session: Session,
    pub independent: bool,
}

impl Managed {
    pub fn start(exe: &Path, path: &Path, launch: bool) -> io::Result<Option<Self>> {
        let prefs = Settings::read(path)?;
        if let Some(s) = prefs.session
            && let Some(owner) = Self::recover(exe, s, prefs.independent)?
        {
            return Ok(Some(owner));
        }
        if !launch {
            return Ok(None);
        }
        Self::spawn(exe, path, prefs.independent).map(Some)
    }

    fn spawn(exe: &Path, path: &Path, independent: bool) -> io::Result<Self> {
        let nonce = Uuid::new_v4();
        let job = private_job(nonce)?;
        let mut child = Command::new(exe)
            .args(["serve", "--managed", "--state-dir"])
            .arg(path.parent().ok_or(io::ErrorKind::InvalidInput)?)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .current_dir(exe.parent().ok_or(io::ErrorKind::InvalidInput)?)
            .spawn()?;
        let mut grant = child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
        let session = Session {
            pid: child.id(),
            nonce,
        };
        let process = OwnedHandle::from(child);
        // SAFETY: a fresh child cannot start serving until it receives the
        // complete grant. Any earlier failure closes its stdin.
        if unsafe { AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let owned = Self {
            process,
            job,
            session,
            independent,
        };
        if independent {
            owned.save(path, true)?;
        }
        let mut handshake = [0u8; 18];
        handshake[0] = 2;
        handshake[1..17].copy_from_slice(nonce.as_bytes());
        handshake[17] = u8::from(independent);
        grant.write_all(&handshake)?;
        // Wait for the core to retain its own handle before a user can
        // immediately choose to exit just the panel.
        if independent {
            owned.request("detach")?;
        }
        Ok(owned)
    }

    // The settings file is a hint. A stale PID or a diagnostic 'serve' is
    // never a reason to take ownership of a process or send it a command.
    fn recover(exe: &Path, session: Session, independent: bool) -> io::Result<Option<Self>> {
        // SAFETY: name is NUL-terminated. Request no job assignment rights.
        let raw = unsafe {
            OpenJobObjectW(
                JOB_OBJECT_QUERY | JOB_OBJECT_TERMINATE,
                0,
                job_name(session.nonce).as_ptr(),
            )
        };
        if raw.is_null() {
            let e = io::Error::last_os_error();
            return if e.kind() == io::ErrorKind::NotFound {
                Ok(None)
            } else {
                Err(e)
            };
        }
        // SAFETY: both non-null handles below are newly acquired.
        let job = unsafe { OwnedHandle::from_raw_handle(raw) };
        let raw = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                session.pid,
            )
        };
        if raw.is_null() {
            let e = io::Error::last_os_error();
            return if e.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
                Ok(None)
            } else {
                Err(e)
            };
        }
        let process = unsafe { OwnedHandle::from_raw_handle(raw) };
        let owner = Self {
            process,
            job,
            session,
            independent,
        };
        if !owner.alive()? {
            return Ok(None);
        }
        let mut member = 0;
        // SAFETY: both handles stay open while validating the process.
        if unsafe { IsProcessInJob(raw, owner.job.as_raw_handle(), &mut member) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if member == 0 {
            return Err(io::Error::other("已记录的进程不属于此核心，未接管。"));
        }
        let mut image = vec![0u16; 32768];
        let mut len = image.len() as u32;
        // SAFETY: len is the available UTF-16 capacity, updated on success.
        if unsafe { QueryFullProcessImageNameW(raw, 0, image.as_mut_ptr(), &mut len) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let path = PathBuf::from(OsString::from_wide(&image[..len as usize]));
        if path.canonicalize()? != exe.canonicalize()? {
            return Err(io::Error::other(
                "另一目录的串流核心仍在运行，请从原目录打开面板。",
            ));
        }
        // In addition to the job and path, check the private pipe's owner
        // and PID, then confirm this launch's nonce with the server.
        owner.request(if independent { "detach" } else { "attach" })?;
        Ok(Some(owner))
    }

    fn save(&self, path: &Path, independent: bool) -> io::Result<()> {
        Settings {
            independent,
            session: Some(self.session),
        }
        .write(path)
    }

    pub fn pid(&self) -> u32 {
        self.session.pid
    }

    pub fn alive(&self) -> io::Result<bool> {
        // SAFETY: process is a live, waitable handle even after process exit.
        match unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) } {
            WAIT_TIMEOUT => Ok(true),
            WAIT_OBJECT_0 => Ok(false),
            _ => Err(io::Error::last_os_error()),
        }
    }

    fn request(&self, action: &str) -> io::Result<()> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let name = format!("{}.{}", pipe::NAME, self.pid());
        let command = serde_json::json!({"op":"panel_owner","nonce":self.session.nonce.simple().to_string(),"action":action});
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_millis(1800), async {
                let mut conn = pipe::open(&name, Some(self.pid()))
                    .await
                    .map_err(io::Error::other)?;
                conn.write_all(format!("{command}\n").as_bytes()).await?;
                let mut line = Vec::new();
                BufReader::new(conn.take(4096))
                    .read_until(b'\n', &mut line)
                    .await?;
                let reply: serde_json::Value = serde_json::from_slice(&line)?;
                if reply["ok"] != true {
                    return Err(io::Error::other("串流核心未确认进程归属。"));
                }
                Ok(())
            })
            .await
            .map_err(|_| io::ErrorKind::TimedOut)?
        })
    }

    pub fn change(&mut self, path: &Path, enabled: bool) -> io::Result<()> {
        if self.independent == enabled {
            return Ok(());
        }
        // Persist the identity before the extra job handle can outlive us.
        // Even an interrupted transition can be reconciled at next startup.
        self.save(path, enabled)?;
        if let Err(error) = self.request(if enabled { "detach" } else { "attach" }) {
            self.save(path, self.independent)?;
            // A lost reply is ambiguous. Reassert the previous policy.
            self.request(if self.independent { "detach" } else { "attach" })?;
            return Err(error);
        }
        self.independent = enabled;
        Ok(())
    }

    pub fn shutdown(self, path: &Path) {
        if self.alive().unwrap_or(true) {
            let _ = self.request("stop");
            // SAFETY: the owned handles refer to this verified session only.
            if unsafe { WaitForSingleObject(self.process.as_raw_handle(), 4500) } == WAIT_TIMEOUT
                && unsafe { TerminateJobObject(self.job.as_raw_handle(), 1) } == 0
            {
                return;
            }
        }
        if let Ok(mut prefs) = Settings::read(path)
            && prefs.session.is_some_and(|s| s.nonce == self.session.nonce)
        {
            prefs.session = None;
            let _ = prefs.write(path);
        }
    }
}
