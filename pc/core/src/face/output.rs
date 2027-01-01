//! OSCQuery may spend seconds waiting on VRChat. The discovery thread only
//! publishes destinations and cannot send expressions or hold the video pump.
use super::{Frame, GAZE, LOWER, Output, Route, Settings, UPPER, osc, parameters, query};
use std::{
    io,
    net::{Ipv4Addr, UdpSocket},
    sync::Arc,
    sync::mpsc::{self, Receiver, Sender as Tx},
    thread,
    time::Duration,
};

struct Watch {
    results: Receiver<Option<query::Avatar>>,
    _until_drop: Tx<()>,
    avatar: Option<query::Avatar>,
}
impl Watch {
    fn start() -> io::Result<Self> {
        let (tx, results) = mpsc::sync_channel(1);
        let (until_drop, stop) = mpsc::channel();
        thread::Builder::new()
            .name("face-discovery".into())
            .spawn(move || {
                let mut query = query::Discovery::default();
                while tx.send(query.poll()).is_ok() {
                    if !matches!(
                        stop.recv_timeout(Duration::from_millis(600)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                }
            })?;
        Ok(Self {
            results,
            _until_drop: until_drop,
            avatar: None,
        })
    }

    fn update(&mut self) -> Option<&query::Avatar> {
        loop {
            match self.results.try_recv() {
                Ok(current) => self.avatar = current,
                Err(mpsc::TryRecvError::Empty) => return self.avatar.as_ref(),
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.avatar = None;
                    return None;
                }
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Sender {
    watch: Option<Watch>,
    udp: Option<UdpSocket>,
    last: Option<Destination>,
    updates: parameters::Updates,
}

#[derive(PartialEq, Eq)]
struct Destination {
    port: u16,
    avatar: Option<String>,
    channels: u8,
    parameters: Option<Arc<parameters::Bindings>>,
}
const FACE: u8 = 1;
const LOOK: u8 = 2;
const LIDS: u8 = 4;
const EXTERNAL: u8 = 8;
const PARAMETERS: u8 = 16;

impl Sender {
    fn socket(&mut self) -> io::Result<(&UdpSocket, &mut parameters::Updates)> {
        if self.udp.is_none() {
            let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
            socket.set_nonblocking(true)?;
            self.udp = Some(socket);
        }
        Ok((self.udp.as_ref().unwrap(), &mut self.updates))
    }

    fn release(&mut self) {
        if let Some(old) = self.last.take()
            && let Some(udp) = &self.udp
        {
            let _ = transmit(
                udp,
                &old,
                &Frame::default(),
                &[0; 102],
                &mut parameters::Updates::default(),
            );
            if old.channels & PARAMETERS != 0 {
                self.updates = parameters::Updates::default();
            }
        }
    }

    pub(super) fn parameter_count(&self) -> Option<usize> {
        self.last.as_ref()?.parameters.as_ref().map(|p| p.count())
    }

    pub(super) fn stop(&mut self) {
        self.release();
        self.watch = None;
        self.udp = None;
    }

    pub(super) fn send(
        &mut self,
        frame: &Frame,
        blob: &[u8; 102],
        settings: Settings,
    ) -> (Route, Option<bool>, Option<bool>) {
        if settings.output == Output::Paused {
            self.stop();
            return (Route::None, None, None);
        }
        if settings.output == Output::External {
            self.watch = None;
            let target = Destination {
                port: 29765,
                avatar: None,
                channels: EXTERNAL,
                parameters: None,
            };
            return (
                self.publish(target, Route::External, frame, blob),
                None,
                None,
            );
        }
        if self.watch.is_none() {
            self.watch = Watch::start().ok();
        }
        let Some(watch) = &mut self.watch else {
            self.release();
            return (Route::Error, None, None);
        };
        let Some(avatar) = watch.update() else {
            self.release();
            return (Route::Waiting, None, None);
        };
        let eye = avatar.eye_active;
        let face = avatar.face_active;
        let (target, route) = vrchat(avatar, frame.flags, settings.direct_gaze);
        (self.publish(target, route, frame, blob), eye, face)
    }

    fn publish(
        &mut self,
        target: Destination,
        route: Route,
        frame: &Frame,
        blob: &[u8; 102],
    ) -> Route {
        if let Some(old) = &mut self.last {
            // Clear only channels which are about to disappear. A newly sent
            // blob already clears all invalid regions and all stale look keys.
            if old.port == target.port
                && old.avatar == target.avatar
                && old.parameters == target.parameters
            {
                old.channels &= !target.channels;
            }
            if old.channels != 0 {
                self.release();
            }
        }
        if target.channels == 0 {
            self.last = None;
            return Route::None;
        }
        let sent = self
            .socket()
            .and_then(|(udp, updates)| transmit(udp, &target, frame, blob, updates));
        if sent.is_err() {
            self.updates = parameters::Updates::default();
        }
        self.last = Some(target);
        if sent.is_ok() { route } else { Route::Error }
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        self.stop();
    }
}

fn vrchat(avatar: &query::Avatar, flags: u32, direct: bool) -> (Destination, Route) {
    let mut channels = 0;
    if avatar.full {
        // Even when only gaze is available, expression-only avatars need the
        // EyeLook keys. Direct gaze never replaces those bytes in our output.
        if flags & (UPPER | LOWER | GAZE) != 0 {
            channels |= FACE;
        }
        if flags & GAZE != 0 && direct {
            channels |= LOOK;
        }
    } else {
        let controls = avatar.parameters.as_deref();
        if controls.is_some() && flags & (UPPER | LOWER | GAZE) != 0 {
            channels |= PARAMETERS;
        }
        if flags & UPPER != 0 && !controls.is_some_and(|p| p.lids) {
            channels |= LIDS;
        }
        if flags & GAZE != 0 && !controls.is_some_and(|p| p.gaze) {
            channels |= LOOK;
        }
    }
    (
        Destination {
            port: avatar.port,
            avatar: Some(avatar.id.clone()),
            channels,
            parameters: avatar.parameters.clone(),
        },
        if avatar.full {
            Route::Native
        } else if avatar.parameters.is_some() {
            Route::Parameters
        } else {
            Route::Eyes
        },
    )
}

fn transmit(
    socket: &UdpSocket,
    dst: &Destination,
    frame: &Frame,
    blob: &[u8; 102],
    updates: &mut parameters::Updates,
) -> io::Result<()> {
    let send = |msg: &[u8]| socket.send_to(msg, (Ipv4Addr::LOCALHOST, dst.port));
    if dst.channels & FACE != 0 {
        send(&osc::face(blob))?;
    }
    if dst.channels & PARAMETERS != 0
        && let Some(bindings) = &dst.parameters
    {
        updates.send(socket, dst.port, bindings, blob)?;
    }
    if dst.channels & LOOK != 0 {
        send(&osc::gaze(frame.pitch, frame.yaw))?;
    }
    if dst.channels & LIDS != 0 {
        send(&osc::blink(
            (f32::from(blob[8]) + f32::from(blob[9])) / 510.,
        ))?;
    }
    if dst.channels & EXTERNAL != 0 {
        send(&external(frame))?;
    }
    Ok(())
}

// Space Pro 1.0.1 wire order, not OpenXR order. The external module owns
// its own wink latch, expression corrections and directional gains.
const PICO_TO_XR: [usize; 52] = [
    6, 19, 7, 2, 1, 24, 44, 50, 46, 40, 25, 14, 13, 20, 38, 49, 0, 39, 37, 29, 41, 30, 42, 34, 27,
    47, 10, 31, 5, 22, 3, 9, 48, 35, 26, 16, 4, 23, 12, 45, 32, 17, 36, 21, 8, 15, 18, 11, 28, 33,
    43, 51,
];

fn external(frame: &Frame) -> [u8; 908] {
    let mut bytes = [0; 908];
    bytes[2] = 2;
    bytes[6] = 1;
    bytes[8..16].copy_from_slice(&frame.ns.to_le_bytes());
    bytes[16..24].copy_from_slice(&frame.ns.to_le_bytes());
    let x = (frame.yaw / 35.).clamp(-1., 1.);
    let y = (frame.pitch / 30.).clamp(-1., 1.);
    for (slot, index) in PICO_TO_XR.into_iter().enumerate() {
        let value = match slot {
            2 | 45 => x.max(0.),
            44 | 11 => (-x).max(0.),
            31 | 35 => (-y).max(0.),
            0 | 12 => y.max(0.),
            _ => frame.weights[index],
        };
        bytes[24 + slot * 4..28 + slot * 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes
}

#[cfg(test)]
mod tests;
