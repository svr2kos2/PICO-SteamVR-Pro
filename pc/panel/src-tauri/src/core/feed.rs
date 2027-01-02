//! Independent subscriptions for the desktop and the SteamVR panel.
use serde::{Deserialize, Serialize};
use std::{net::IpAddr, sync::Mutex, time::Duration};
use tauri::{async_runtime::JoinHandle, ipc::Channel};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

#[derive(Deserialize, Serialize)]
pub struct Update {
    #[serde(skip_serializing)]
    dashboard: Option<(u32, u128)>,
    phase: String,
    peer: Option<IpAddr>,
    fps: f32,
    encode_us: u32,
    frames: u64,
    dropped: u64,
    telemetry: Option<serde_json::Value>,
}

#[derive(Deserialize, Serialize)]
pub struct InputUpdate {
    peer: Option<IpAddr>,
    fusion_sources: Option<[Option<u8>; 2]>,
    controller_buttons: [Option<u16>; 2],
    headset_buttons: Option<u8>,
    dial_turn: Option<i8>,
    passthrough_pct: Option<u8>,
    #[serde(default)]
    arm_only: bool,
    #[serde(default)]
    room_only: bool,
    arm_active: Option<bool>,
    arm_unavailable: Option<bool>,
    passthrough_shown: Option<bool>,
    gaze_sampling: Option<bool>,
    xr_focused: Option<bool>,
    hands_active: [bool; 2],
    gaze_active: bool,
    gestures: Vec<(String, u16, u16)>,
    face: Option<super::face::Report>,
}

#[derive(Default)]
struct Subscription(Mutex<Option<JoinHandle<()>>>);

#[derive(Default)]
pub struct Feeds {
    desktop: Feed,
    dashboard: Feed,
}

impl Feeds {
    pub fn get(&self, label: &str) -> &Feed {
        if label == "dashboard" {
            &self.dashboard
        } else {
            &self.desktop
        }
    }
}

#[derive(Default)]
pub struct Feed {
    stream: Subscription,
    inputs: Subscription,
}

impl Feed {
    pub fn stop(&self) {
        self.stream.stop();
        self.inputs.stop();
    }
}

impl Subscription {
    fn stop(&self) {
        if let Some(task) = self.0.lock().unwrap().take() {
            task.abort();
        }
    }
    fn start<T: super::Payload + Serialize + Send + Sync + 'static>(
        &self,
        core: &crate::lifecycle::Core,
        request: super::Request,
        channel: Channel<Option<T>>,
    ) -> Result<(), String> {
        self.stop();
        let pid = core.pid(false)?;
        *self.0.lock().unwrap() = Some(tauri::async_runtime::spawn(async move {
            #[cfg(windows)]
            let _ = forward(pid, request, &channel).await;
            let _ = channel.send(None);
        }));
        Ok(())
    }
}

impl super::Payload for Update {
    fn valid(&self) -> bool {
        matches!(
            self.phase.as_str(),
            "idle"
                | "listening"
                | "connected"
                | "streaming"
                | "reconnecting"
                | "stopping"
                | "error"
        ) && self.fps.is_finite()
            && self.fps >= 0.0
    }
}

impl super::Payload for InputUpdate {
    fn valid(&self) -> bool {
        self.gestures.len() <= 8
            && self
                .gestures
                .iter()
                .all(|(id, held, recent)| id.len() <= 48 && *held < 4096 && *recent < 4096)
            && self.controller_buttons.iter().flatten().all(|b| *b < 2048)
            && self.headset_buttons.is_none_or(|b| b < 16)
            && self.dial_turn.is_none_or(|d| (-1..=1).contains(&d))
            && self.passthrough_pct.is_none_or(|pct| pct <= 100)
            && self.face.as_ref().is_none_or(|face| face.settings.valid())
    }
}

async fn read_update<T: super::Payload>(reader: &mut (impl AsyncBufRead + Unpin)) -> Result<T, ()> {
    let mut line = Vec::new();
    reader
        .take(8192)
        .read_until(b'\n', &mut line)
        .await
        .map_err(|_| ())?;
    if !line.ends_with(b"\n") {
        return Err(());
    }
    let update: T = serde_json::from_slice(&line).map_err(|_| ())?;
    update.valid().then_some(update).ok_or(())
}

#[cfg(windows)]
async fn subscribe(
    pid: u32,
    command: super::Request,
) -> Result<BufReader<tokio::net::windows::named_pipe::NamedPipeClient>, ()> {
    tokio::time::timeout(Duration::from_millis(1800), async {
        let name = format!("{}.{pid}", super::pipe::NAME);
        let mut pipe = super::pipe::open(&name, Some(pid)).await.map_err(|_| ())?;
        let mut request = serde_json::to_vec(&command).map_err(|_| ())?;
        request.push(b'\n');
        pipe.write_all(&request).await.map_err(|_| ())?;
        let mut reader = BufReader::new(pipe);
        // Keep the initial response deadline even when no further events arrive.
        if reader.fill_buf().await.map_err(|_| ())?.is_empty() {
            return Err(());
        }
        Ok::<_, ()>(reader)
    })
    .await
    .map_err(|_| ())?
}

#[cfg(windows)]
pub async fn current_dashboard_session(pid: u32) -> Result<Option<(u32, u128)>, ()> {
    let mut reader = subscribe(pid, super::Request::WatchStream).await?;
    Ok(read_update::<Update>(&mut reader).await?.dashboard)
}

#[cfg(windows)]
pub async fn dashboard_session(pid: u32) -> Result<(u32, u128), ()> {
    let mut reader = subscribe(pid, super::Request::WatchStream).await?;
    loop {
        let update = read_update::<Update>(&mut reader).await?;
        if let Some(session) = update.dashboard {
            return Ok(session);
        }
    }
}

#[cfg(windows)]
async fn forward<T: super::Payload + Serialize>(
    pid: u32,
    command: super::Request,
    channel: &Channel<Option<T>>,
) -> Result<(), ()> {
    let mut reader = subscribe(pid, command).await?;
    // An idle service may stay silent indefinitely. Closing the pipe ends the read.
    loop {
        channel
            .send(Some(read_update(&mut reader).await?))
            .map_err(|_| ())?;
    }
}

#[tauri::command]
pub fn watch_stream(
    window: tauri::Window,
    feeds: tauri::State<'_, Feeds>,
    core: tauri::State<'_, crate::lifecycle::Core>,
    channel: Channel<Option<Update>>,
) -> Result<(), String> {
    feeds
        .get(window.label())
        .stream
        .start(&core, super::Request::WatchStream, channel)
}

#[tauri::command]
pub fn unwatch_stream(window: tauri::Window, feeds: tauri::State<'_, Feeds>) {
    feeds.get(window.label()).stream.stop();
}

#[tauri::command]
pub fn watch_inputs(
    window: tauri::Window,
    feeds: tauri::State<'_, Feeds>,
    core: tauri::State<'_, crate::lifecycle::Core>,
    channel: Channel<Option<InputUpdate>>,
) -> Result<(), String> {
    feeds
        .get(window.label())
        .inputs
        .start(&core, super::Request::WatchInputs, channel)
}

#[tauri::command]
pub fn unwatch_inputs(window: tauri::Window, feeds: tauri::State<'_, Feeds>) {
    feeds.get(window.label()).inputs.stop();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiple_updates_share_one_reader_and_truncated_records_fail() {
        tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async {
            let line = b"{\"phase\":\"streaming\",\"peer\":\"127.0.0.1\",\"fps\":90,\"encode_us\":1250,\"frames\":42,\"dropped\":0}\n";
            let data = [line.as_slice(), line, &line[..line.len()-1]].concat();
            let mut reader = BufReader::new(data.as_slice());
            assert_eq!(read_update::<Update>(&mut reader).await.unwrap().frames, 42);
            assert_eq!(read_update::<Update>(&mut reader).await.unwrap().fps, 90.0);
            assert!(read_update::<Update>(&mut reader).await.is_err());
        });
    }
}
