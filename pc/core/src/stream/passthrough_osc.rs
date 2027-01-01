//! One Lab-compatible Float per video connection, independent of face tracking.
use super::Shared;
use std::{
    io,
    net::{Ipv4Addr, SocketAddrV4, UdpSocket},
    time::{Duration, Instant},
};

const VRCHAT: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 9000);
const HANDS: f32 = 0.1;

#[derive(Default)]
pub(super) struct Mirror {
    level: f32,
    last: Option<(f32, Instant)>,
    socket: Option<UdpSocket>,
    warned: bool,
}

impl Mirror {
    // Only commit a level once the corresponding CTL1 has been written.
    pub(super) fn set_level(&mut self, arm_only: bool, room: f32) {
        self.level = if arm_only {
            HANDS
        } else if room > 0. {
            0.15 + 0.85 * room
        } else {
            0.
        };
    }

    pub(super) fn tick(&mut self, shared: &Shared, now: Instant) {
        let enabled = shared.preferences().passthrough.vrchat_osc;
        let focus = if enabled {
            shared
                .headset()
                .as_ref()
                .and_then(|link| link.xr_focused(now))
        } else {
            None
        };
        self.publish(enabled, focus, now);
    }

    fn publish(&mut self, enabled: bool, focused: Option<bool>, now: Instant) {
        if !enabled {
            self.reset();
            return;
        }
        let value = if focused == Some(false) {
            HANDS
        } else {
            self.level
        };
        if let Some((previous, at)) = self.last
            && previous == value
            && now.duration_since(at) < Duration::from_secs(1)
        {
            return;
        }
        self.last = Some((value, now));
        self.send(value);
    }

    fn reset(&mut self) {
        if self.last.take().is_some() {
            self.send(0.);
            self.socket = None;
        }
    }

    fn send(&mut self, value: f32) {
        if let Err(error) = self.try_send(value) {
            self.socket = None;
            if !self.warned {
                eprintln!("Passthrough OSC unavailable: {error}");
                self.warned = true;
            }
        }
    }

    fn try_send(&mut self, value: f32) -> io::Result<()> {
        let socket = match &self.socket {
            Some(socket) => socket,
            None => {
                let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
                socket.set_nonblocking(true)?;
                socket.connect(VRCHAT)?;
                self.socket.insert(socket)
            }
        };
        let mut message = *b"/avatar/parameters/PICO_Passthrough\0,f\0\0\0\0\0\0";
        message
            .last_chunk_mut::<4>()
            .unwrap()
            .copy_from_slice(&value.to_be_bytes());
        socket.send(&message)?;
        Ok(())
    }
}

impl Drop for Mirror {
    fn drop(&mut self) {
        self.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        gestures::{Controls, Environment},
        settings::{Dial, Passthrough},
    };

    #[test]
    fn mirrors_lab_detents_without_rounding_to_panel_percent() {
        let mut controls = Controls::default();
        controls.environment(Environment::new(
            Passthrough {
                enabled: true,
                arms: true,
                ..Default::default()
            },
            true,
            true,
        ));
        let mut mirror = Mirror::default();
        for (turn, expected) in [
            (-503, HANDS),
            (-276, 0.15 + 0.85 / 255.),
            (-4249, 1.),
            (5028, 0.),
        ] {
            controls.dial(Dial::default(), turn, false);
            controls.take().unwrap();
            mirror.set_level(controls.arm_only(), controls.room_amount());
            assert!((mirror.level - expected).abs() < 1e-6);
        }
    }

    #[test]
    fn loopback_refresh_focus_override_and_resets() {
        let sink = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        sink.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let read = |expected: f32| {
            let mut bytes = [0; 64];
            let n = sink.recv(&mut bytes).unwrap();
            assert_eq!(n, 44);
            assert_eq!(&bytes[..40], b"/avatar/parameters/PICO_Passthrough\0,f\0\0");
            assert_eq!(&bytes[40..44], &expected.to_be_bytes());
        };
        let mut mirror = Mirror::default();
        let now = Instant::now();
        mirror.publish(false, Some(false), now);
        assert!(mirror.socket.is_none());
        let attach = |mirror: &mut Mirror| {
            let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            socket.connect(sink.local_addr().unwrap()).unwrap();
            mirror.socket = Some(socket);
        };
        attach(&mut mirror);
        mirror.publish(true, None, now);
        read(0.);
        mirror.publish(true, Some(true), now + Duration::from_millis(999));
        mirror.publish(true, Some(false), now + Duration::from_secs(1));
        read(HANDS);
        mirror.set_level(false, 1.);
        mirror.publish(true, Some(false), now + Duration::from_secs(2));
        read(HANDS);
        mirror.publish(true, Some(true), now + Duration::from_secs(2));
        read(1.);
        mirror.publish(false, Some(false), now + Duration::from_secs(2));
        read(0.);
        assert!(mirror.socket.is_none());
        attach(&mut mirror);
        mirror.publish(true, None, now + Duration::from_secs(3));
        read(1.);
        drop(mirror);
        read(0.);
    }
}
