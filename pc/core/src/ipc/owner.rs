//! A named panel job can be kept alive by the core across panel restarts.
//! Only the panel's private startup pipe supplies the job identity.
use serde::Deserialize;
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
};
use windows_sys::Win32::System::{
    JobObjects::{IsProcessInJob, OpenJobObjectW},
    SystemServices::JOB_OBJECT_QUERY,
    Threading::GetCurrentProcess,
};

pub(super) enum Grant {
    Legacy(tokio::sync::oneshot::Receiver<()>),
    Named(Panel),
}

pub(super) struct Panel {
    nonce: String,
    keepalive: Option<OwnedHandle>,
    pub(super) stopping: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Action {
    Attach,
    Detach,
    Stop,
}

fn job_name(nonce: &str) -> Vec<u16> {
    format!(r"Local\PSVRP.Pro.Core.Job.{nonce}")
        .encode_utf16()
        .chain(Some(0))
        .collect()
}

fn own_job(nonce: &str) -> io::Result<OwnedHandle> {
    let name = job_name(nonce);
    // SAFETY: the NUL-terminated job name lives through the call. The handle
    // is non-inheritable, so spawning SteamVR cannot extend the job lifetime.
    let raw = unsafe { OpenJobObjectW(JOB_OBJECT_QUERY, 0, name.as_ptr()) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the successful open returned a new, owned handle.
    let job = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut member = 0;
    // SAFETY: both handles are valid and member is writable for the call.
    if unsafe { IsProcessInJob(GetCurrentProcess(), job.as_raw_handle(), &mut member) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if member == 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(job)
}

impl Panel {
    pub(super) fn command(&mut self, nonce: &str, action: Action) -> Result<(), &'static str> {
        if self.nonce != nonce {
            return Err("控制面板身份不匹配。");
        }
        match action {
            // The panel holds its own handle before requesting attachment.
            Action::Attach => self.keepalive = None,
            Action::Detach if self.keepalive.is_none() => {
                self.keepalive = Some(own_job(&self.nonce).map_err(|_| "无法保留串流核心。")?);
            }
            Action::Detach => (),
            Action::Stop => self.stopping = true,
        }
        Ok(())
    }
}

/// Wait for the panel to assign the Windows job before listening or launching
/// any workers. Only the original one-byte grant uses EOF as a stop signal.
pub(super) fn grant(mut input: impl io::Read + Send + 'static) -> io::Result<Grant> {
    let mut token = [0];
    input.read_exact(&mut token)?;
    match token {
        [1] => {
            let (stop, signal) = tokio::sync::oneshot::channel();
            std::thread::Builder::new()
                .name("core-owner".into())
                .spawn(move || {
                    let _ = input.read(&mut token);
                    let _ = stop.send(());
                })?;
            Ok(Grant::Legacy(signal))
        }
        [2] => {
            let mut bytes = [0; 16];
            input.read_exact(&mut bytes)?;
            input.read_exact(&mut token)?;
            if token[0] > 1 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let nonce = format!("{:032x}", u128::from_be_bytes(bytes));
            let job = own_job(&nonce)?;
            Ok(Grant::Named(Panel {
                nonce,
                keepalive: (token == [1]).then_some(job),
                stopping: false,
            }))
        }
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::Write,
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };
    use windows_sys::Win32::System::{
        JobObjects::{AssignProcessToJobObject, CreateJobObjectW},
        Threading::CREATE_NO_WINDOW,
    };

    #[test]
    fn legacy_grant_stops_at_eof_and_malformed_grants_are_rejected() {
        assert!(grant(io::empty()).is_err());
        assert!(grant(&[0_u8][..]).is_err());
        let Grant::Legacy(stop) = grant(&[1_u8][..]).unwrap() else {
            panic!("expected legacy grant");
        };
        stop.blocking_recv().unwrap();
        let mut bytes = [2; 18];
        for len in [1, 16, 17, 18] {
            assert!(grant(io::Cursor::new(bytes[..len].to_vec())).is_err());
        }
        bytes[17] = 0;
        assert!(grant(io::Cursor::new(bytes)).is_err());
    }

    #[test]
    fn named_grant_requires_membership_and_transfers_ownership() -> io::Result<()> {
        // Never put the shared test runner into a job. Only a disposable
        // instance of this one test receives the v2 grant through stdin.
        const CHILD: &str = "PSVRP_TEST_CORE_JOB";
        if let Ok(nonce) = std::env::var(CHILD) {
            let Grant::Named(mut panel) = grant(io::stdin())? else {
                panic!("expected named grant");
            };
            assert_eq!(panel.nonce, nonce);
            assert_eq!(panel.keepalive.is_some(), nonce.ends_with('1'));
            for action in [Action::Detach, Action::Attach, Action::Stop] {
                assert!(panel.command(&nonce.to_uppercase(), action).is_err());
            }
            assert!(!panel.stopping);
            for _ in 0..2 {
                panel.command(&nonce, Action::Detach).unwrap();
                assert!(panel.keepalive.is_some());
            }
            panel.command(&nonce, Action::Attach).unwrap();
            assert!(panel.keepalive.is_none());
            panel.command(&nonce, Action::Stop).unwrap();
            assert!(panel.stopping);
            return Ok(());
        }
        for independent in [0u8, 1] {
            let id = (u128::from(std::process::id()) << 64) | 0xab00 | u128::from(independent);
            let nonce = format!("{id:032x}");
            let name = job_name(&nonce);
            // SAFETY: this fresh job is non-inheritable, with no kill limits.
            let raw = unsafe { CreateJobObjectW(std::ptr::null(), name.as_ptr()) };
            if raw.is_null() {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: the successful creation returned an owned handle.
            let job = unsafe { OwnedHandle::from_raw_handle(raw) };
            let bytes = [&[2][..], &id.to_be_bytes(), &[independent]].concat();
            assert_eq!(
                grant(io::Cursor::new(bytes.clone())).err().unwrap().kind(),
                io::ErrorKind::PermissionDenied
            );
            let mut child = Command::new(std::env::current_exe()?)
                .args([
                    "--exact",
                    "ipc::owner::tests::named_grant_requires_membership_and_transfers_ownership",
                ])
                .env(CHILD, &nonce)
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::piped())
                .spawn()?;
            // SAFETY: the job and child handles stay live for the assignment.
            if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0
            {
                return Err(io::Error::last_os_error());
            }
            child.stdin.take().unwrap().write_all(&bytes)?;
            assert!(child.wait()?.success());
        }
        Ok(())
    }

    #[tokio::test(flavor = "current_thread")]
    async fn only_valid_owner_commands_can_stop_the_private_listener() -> io::Result<()> {
        use crate::ipc::{listen, tests::exchange};
        use serde_json::json;
        use tokio::{io::AsyncWriteExt, net::windows::named_pipe::ClientOptions};

        let name = format!(r"\\.\pipe\PSVRP.Pro.Owner.Test.{}", std::process::id());
        let nonce = "ab".repeat(16);
        let panel = Panel {
            nonce: nonce.clone(),
            keepalive: None,
            stopping: false,
        };
        let pipe = name.clone();
        let path = std::env::temp_dir()
            .join(format!("psvrp-owner-{}", std::process::id()))
            .join("audio-v1.json");
        // Exercise the real pipe but never start the streaming worker.
        let listener = tokio::spawn(async move { listen(&pipe, &path, false, Some(panel)).await });
        tokio::task::yield_now().await;
        for invalid in [
            json!({"op":"panel_owner","action":"stop","nonce":nonce.to_uppercase()}),
            json!({"op":"panel_owner","action":"stop"}),
            json!({"op":"panel_owner","action":"stop","nonce":nonce,"extra":true}),
            json!({"op":"panel_owner","action":"quit","nonce":nonce}),
        ] {
            let reply = exchange(&name, format!("{invalid}\n").as_bytes()).await?;
            assert_eq!(reply["ok"], false);
            assert!(reply["error"].is_string());
        }
        let attach = json!({"op":"panel_owner","action":"attach","nonce":nonce});
        assert_eq!(
            exchange(&name, format!("{attach}\n").as_bytes()).await?,
            json!({"ok":true})
        );
        let stop = json!({"op":"panel_owner","action":"stop","nonce":nonce});
        let mut client = ClientOptions::new().open(&name)?;
        client.write_all(format!("{stop}\n").as_bytes()).await?;
        tokio::time::timeout(std::time::Duration::from_secs(3), listener).await??
    }
}
