//! One local OpenVR observer per stream. Only the worker uses this pipe.
//! Neither a slow pose capture nor a stalled runtime blocks a video frame.
use super::{Source, transform::Rigid};
use serde::Deserialize;
use std::{
    io::{self, BufRead, BufReader, Write},
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, SetEvent};

/// The receive thread can revoke an in-flight command without waiting on
/// the observer's blocking OpenVR sample or the control pipe.
pub(super) struct Permit(OwnedHandle);
impl Permit {
    pub fn new(server: u32) -> io::Result<Self> {
        let name: Vec<_> = format!("Local\\PSVRP_Pro_AlignPermit_1_{server}\0")
            .encode_utf16()
            .collect();
        // SAFETY: NUL-terminated name, default security, non-inherited handle.
        let raw = unsafe { CreateEventW(std::ptr::null(), 1, 0, name.as_ptr()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: CreateEventW returned a fresh reference owned by this worker.
        let permit = Self(unsafe { OwnedHandle::from_raw_handle(raw) });
        permit.revoke(); // A reconnect may still have a receiver in vrserver.
        Ok(permit)
    }
    pub fn allow(&self) -> io::Result<()> {
        // SAFETY: the owned handle is valid throughout this call.
        if unsafe { SetEvent(self.0.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    pub fn revoke(&self) {
        // SAFETY: the event cannot be dropped until the borrow ends.
        unsafe {
            ResetEvent(self.0.as_raw_handle());
        }
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        self.revoke();
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Reply {
    pub ok: bool,
    pub error: String,
    pub universe: u64,
    pub devices: u32,
    pub targets: Vec<super::manual::Target>,
    pub head: Option<Rigid>,
    pub marker: bool,
    pub online_stations: Option<usize>,
    pub applied: bool,
    pub effective: Option<Rigid>,
    pub level_serial: Option<String>,
    pub delta: Option<Rigid>,
    pub stations: Vec<super::rooms::Station>,
    pub station_states: Vec<super::stations::Device>,
    pub openhouse_bases: Vec<super::stations::Base>,
}

pub(super) struct Agent {
    child: Child,
    input: Option<ChildStdin>,
    replies: Receiver<Reply>,
}
impl Agent {
    pub fn open(source: &Source) -> io::Result<Self> {
        let mut child = Command::new(source.module.join("alignment-agent.exe"))
            .arg("--pid")
            .arg(source.pid.to_string())
            .env(
                "VR_PATHREG_OVERRIDE",
                source.session.join("openvrpaths.vrpath"),
            )
            .env("VR_OVERRIDE", &source.runtime)
            .env("VR_CONFIG_PATH", &source.config)
            .env("VR_LOG_PATH", source.session.join("logs"))
            .env_remove("VR_FORCE_TEST_DRIVER")
            .env_remove("VR_SETTINGS_FILE")
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let input = child.stdin.take();
        let stdout = child.stdout.take().unwrap();
        let (tx, replies) = mpsc::sync_channel(1);
        let agent = Self {
            child,
            input,
            replies,
        };
        thread::Builder::new()
            .name("alignment-output".into())
            .spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    let Ok(line) = line else { break };
                    let Ok(reply) = serde_json::from_str(&line) else {
                        break;
                    };
                    if tx.send(reply).is_err() {
                        break;
                    }
                }
            })?;
        Ok(agent)
    }
    pub fn request(&mut self, command: &str) -> io::Result<Reply> {
        writeln!(self.input.as_mut().unwrap(), "{command}")?;
        self.replies
            .recv_timeout(Duration::from_secs(5))
            .map_err(io::Error::other)
    }
    pub fn origin(&mut self, valid: impl Fn() -> bool) -> io::Result<Reply> {
        writeln!(self.input.as_mut().unwrap(), "origin")?;
        let deadline = Instant::now() + Duration::from_secs(18);
        loop {
            match self.replies.recv_timeout(Duration::from_millis(75)) {
                Ok(reply) => return Ok(reply),
                Err(mpsc::RecvTimeoutError::Timeout) if !valid() => {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => continue,
                Err(e) => return Err(io::Error::other(e)),
            }
        }
    }
    pub fn apply(
        &mut self,
        universe: u64,
        pose: Rigid,
        level: Option<(String, Rigid)>,
        check: impl Fn(),
    ) -> io::Result<Reply> {
        if universe <= 1 || !pose.valid() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut cmd = format!("apply {universe}");
        for x in pose.0 {
            cmd.push(' ');
            cmd.push_str(&x.to_string());
        }
        if let Some((serial, reference)) = level {
            if !reference.valid()
                || !serial.starts_with("LHB-")
                || serial.len() != 12
                || !serial.as_bytes()[4..].iter().all(u8::is_ascii_hexdigit)
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
            cmd.push_str(" level ");
            cmd.push_str(&serial);
            for x in reference.0 {
                cmd.push(' ');
                cmd.push_str(&x.to_string());
            }
        }
        writeln!(self.input.as_mut().unwrap(), "{cmd}")?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match self.replies.recv_timeout(Duration::from_millis(50)) {
                Ok(reply) => return Ok(reply),
                Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => check(),
                Err(e) => return Err(io::Error::other(e)),
            }
        }
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        self.input.take(); // EOF normally releases the lease and calls VR_Shutdown.
        for _ in 0..25 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
