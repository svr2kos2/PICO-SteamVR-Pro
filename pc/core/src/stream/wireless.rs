//! Wireless ADB belongs to the core, not the lifetime of a WebView or a
//! particular SteamVR session. All device I/O stays off the IPC thread.
use super::{Controller, Shared};
use crate::adb::{Failure, wireless::Request};
use serde::Serialize;
use std::{
    net::SocketAddrV4,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct Control(Arc<Mutex<Activity>>);

#[derive(Default)]
struct Activity {
    busy: bool,
    result: Option<Result<SocketAddrV4, Failure>>,
    retry: Option<Instant>,
}

#[derive(Serialize)]
pub(crate) struct Status {
    automatic: bool,
    busy: bool,
    message: Option<String>,
    error: Option<String>,
}

impl Shared {
    // With no stream, require a unique authorized USB headset. With a peer,
    // never fall back to an unrelated USB headset if the heartbeat expires.
    fn wireless_nonce(&self) -> Result<Option<[u8; 16]>, String> {
        // A sleeping session keeps its last IP, even across headset reboots.
        let phase = self.snapshot.lock().unwrap().phase;
        if !matches!(phase, "connected" | "streaming") {
            return Ok(None);
        }
        self.setup_target(self.headset().as_ref())
            .map(|t| Some(t.nonce))
            .ok_or_else(|| "请让头显回到串流前台，等待确认本次连接。".into())
    }
}

impl Controller {
    pub(crate) fn auto_wireless_adb(&self) -> bool {
        self.shared.preferences().auto_wireless_adb
    }

    pub(crate) fn wireless_status(&self) -> Status {
        let automatic = self.auto_wireless_adb();
        let state = self.wireless.0.lock().unwrap();
        let (message, error) = match &state.result {
            Some(Ok(endpoint)) => (
                Some(format!("无线 ADB 已连接并验证 {endpoint}，可拔下 USB 线。")),
                None,
            ),
            Some(Err(Failure::NoDevice(_))) if automatic => {
                (Some("等待通过 USB 连接头显并允许调试。".into()), None)
            }
            Some(Err(error)) => (None, Some(error.clone().message())),
            None => (None, None),
        };
        Status {
            automatic,
            busy: state.busy,
            message,
            error,
        }
    }

    pub(crate) fn set_auto_wireless_adb(&mut self, enabled: bool) -> Result<(), String> {
        if enabled != self.auto_wireless_adb() {
            if enabled && self.wireless.0.lock().unwrap().busy {
                return Err("请等待本次无线 ADB 操作结束。".into());
            }
            self.save_preferences(|p| p.auto_wireless_adb = enabled)?;
            // Invalidates pending work before it can issue tcpip or publish
            // a late result, including a rapid off/on sequence.
            self.wireless = Control::default();
        }
        Ok(())
    }

    pub(crate) fn enable_wireless_adb(&self) -> Result<(), String> {
        if self.auto_wireless_adb() {
            return Err("已开启自动模式。".into());
        }
        self.wireless.start(&self.shared, false, Request::run)
    }

    pub(crate) fn poll_wireless_adb(&self) {
        if self.auto_wireless_adb() {
            let _ = self.wireless.start(&self.shared, true, Request::run);
        }
    }
}

impl Control {
    fn start(
        &self,
        shared: &Arc<Shared>,
        automatic: bool,
        run: impl FnOnce(Request) -> Result<SocketAddrV4, Failure> + Send + 'static,
    ) -> Result<(), String> {
        let mut state = self.0.lock().unwrap();
        if state.busy {
            return Err("正在检查无线 ADB，请稍候。".into());
        }
        if automatic && state.retry.is_some_and(|at| at > Instant::now()) {
            return Ok(());
        }
        let nonce = match shared.wireless_nonce() {
            Ok(nonce) => nonce,
            Err(e) => {
                state.result = Some(Err(Failure::Other(e)));
                return Ok(());
            }
        };
        let owner = Arc::downgrade(&self.0);
        let session = Arc::downgrade(shared);
        let active = owner.clone();
        let request = Request::new(nonce, move || {
            active.strong_count() != 0
                && session
                    .upgrade()
                    .is_some_and(|s| s.wireless_nonce() == Ok(nonce))
        });
        if !automatic {
            state.result = None;
        }
        thread::Builder::new()
            .name("wireless-adb".into())
            .spawn(move || {
                let result = run(request);
                let Some(owner) = owner.upgrade() else { return };
                let mut state = owner.lock().unwrap();
                state.busy = false;
                state.retry = match &result {
                    Err(Failure::NoDevice(_)) => None,
                    Err(Failure::Auth(_)) => Some(Instant::now() + Duration::from_secs(5)),
                    _ => Some(Instant::now() + Duration::from_secs(12)),
                };
                state.result = Some(result);
            })
            .map_err(|_| {
                let message = "无法启动无线 ADB 检查。";
                state.result = Some(Err(Failure::Other(message.into())));
                message
            })?;
        state.busy = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Audio;
    use std::{fs, sync::mpsc};

    #[test]
    fn automatic_preference_persists_and_disabling_cancels_a_waiting_job() {
        let dir = std::env::temp_dir().join(format!("psvrp-wireless-{}", std::process::id()));
        let open = || Controller::new(dir.join("video-v1.json"), false, Audio::default());
        let mut core = open();
        assert!(!core.wireless_status().automatic);
        core.set_auto_wireless_adb(true).unwrap();
        core.save_private_steamvr(true).unwrap();
        assert!(open().auto_wireless_adb());
        assert!(core.enable_wireless_adb().is_err());

        let (send, recv) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        core.wireless
            .start(&core.shared, true, move |job| {
                send.send(job).unwrap();
                wait.recv_timeout(Duration::from_secs(2)).unwrap();
                Err(Failure::Other("obsolete".into()))
            })
            .unwrap();
        let pending = recv.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(pending.check().is_ok());
        assert!(core.wireless_status().busy);
        assert!(
            core.wireless
                .start(&core.shared, true, |_| unreachable!())
                .is_err()
        );
        core.set_auto_wireless_adb(false).unwrap();
        assert!(pending.check().is_err());
        release.send(()).unwrap();
        assert!(!core.wireless_status().busy);
        assert!(core.wireless_status().error.is_none());
        let reloaded = open();
        assert!(!reloaded.auto_wireless_adb());
        assert!(reloaded.private_steamvr());
        fs::remove_file(dir.join("settings-v1.json")).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn live_session_needs_a_matching_heartbeat_but_sleeping_peer_does_not() {
        let shared = Shared::default();
        assert_eq!(shared.wireless_nonce(), Ok(None));
        shared.update(|s| {
            s.phase = "streaming";
            s.peer = Some("192.168.2.42".parse().unwrap());
        });
        assert!(shared.wireless_nonce().is_err());
        shared.update(|s| s.phase = "reconnecting");
        assert_eq!(shared.wireless_nonce(), Ok(None));
    }
}
