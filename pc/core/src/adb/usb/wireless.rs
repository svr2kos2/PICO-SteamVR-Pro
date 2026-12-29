//! Use the same per-user authorization for USB and the verified TCP session.
use super::super::wireless::{Device, Request};
use super::{Begin, Direct, Failure, NO_DEVICE, Shell, connect, key_file, product_id, run};
use adb_client::{ADBDeviceExt, tcp::ADBTcpDevice};
use std::{
    io::Read,
    net::{Ipv4Addr, Ipv6Addr, TcpStream},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

const OPEN_FAILED: &str = "无法通过 USB 开启无线 ADB，请检查头显连接和调试授权。";
const UNVERIFIED: &str = "无法确认无线 ADB 连接，请检查局域网和头显调试授权。";

// Keep the authenticated socket, never reconnect to a remembered address.
// Setup jobs still identify the current session before every write.
static ACTIVE: Mutex<Option<(Direct<ADBTcpDevice>, Device)>> = Mutex::new(None);

pub(super) fn reuse<T: Send + 'static>(
    action: impl FnOnce(&Direct<ADBTcpDevice>, &Device, Begin<'_>) -> Result<T, Failure>
    + Send
    + 'static,
) -> Result<T, Failure> {
    let (mut tcp, device) = ACTIVE
        .lock()
        .unwrap()
        .take()
        .ok_or_else(|| Failure::NoDevice(NO_DEVICE.into()))?;
    let (tcp, device, result) = run(move |deadline, begin| {
        tcp.deadline = deadline;
        let result = action(&tcp, &device, begin);
        // An input permission or session mismatch does not invalidate the
        // transport. Drop it only if the device is no longer responding.
        if let Err(e) = &result
            && tcp.run("echo PSVRP_ALIVE").is_err()
        {
            return Err(e.clone());
        }
        Ok((tcp, device, result))
    })?;
    *ACTIVE.lock().unwrap() = Some((tcp, device));
    result
}

pub(super) fn enable(request: Request) -> Result<Device, Failure> {
    let id = match product_id() {
        Ok(id) => id,
        Err(Failure::NoDevice(_)) => {
            return reuse(move |tcp, device, _| {
                request.verify(tcp, &device.serial)?;
                Ok(device.clone())
            });
        }
        Err(e) => return Err(e),
    };
    let (tcp, device) = run(move |deadline, begin| {
        request.check()?;
        let usb = connect(deadline, id)?;
        let device = prepare(&request, &usb, begin, || {
            // adb_client opens the given ADB service on this exact USB
            // transport when a client connects to its loopback forward.
            let local = usb
                .device
                .forward("tcpip:5555", "tcp:0")
                .map_err(|_| Failure::Other(OPEN_FAILED.into()))?;
            let result = trigger(&request, &local, deadline);
            let _ = usb.device.forward_remove(&local);
            result
        })?;
        drop(usb);
        let previous = ACTIVE.lock().unwrap().take();
        if device.enabled
            && let Some((mut active, last)) = previous
            && last.serial == device.serial
            && last.endpoint == device.endpoint
        {
            active.deadline = deadline;
            if request.verify(&active, &device.serial).is_ok() {
                return Ok((active, device));
            }
        }
        let key = key_file()?;
        for attempt in 0..5 {
            if attempt != 0 {
                thread::sleep(Duration::from_millis(500));
            }
            request.check()?;
            if Instant::now() >= deadline {
                break;
            }
            let Ok(socket) = ADBTcpDevice::new_with_custom_private_key(device.endpoint, &key)
            else {
                continue;
            };
            let tcp = Direct {
                device: socket,
                deadline,
            };
            request.verify(&tcp, &device.serial)?;
            request.check()?;
            return Ok((tcp, device));
        }
        Err(Failure::Other(UNVERIFIED.into()))
    })?;
    *ACTIVE.lock().unwrap() = Some((tcp, device.clone()));
    Ok(device)
}

fn prepare(
    request: &Request,
    usb: &impl Shell,
    begin: Begin<'_>,
    restart: impl FnOnce() -> Result<(), Failure>,
) -> Result<Device, Failure> {
    let device = request.inspect(usb)?;
    if !device.enabled {
        begin()?;
        request.check()?;
        restart()?;
    }
    Ok(device)
}

fn trigger(request: &Request, local: &str, deadline: Instant) -> Result<(), Failure> {
    let fail = || Failure::Other(OPEN_FAILED.into());
    let port = local
        .strip_prefix("tcp:")
        .and_then(|p| p.parse::<u16>().ok())
        .filter(|p| *p != 0)
        .ok_or_else(fail)?;
    for addr in [
        (Ipv4Addr::LOCALHOST, port).into(),
        (Ipv6Addr::LOCALHOST, port).into(),
    ] {
        request.check()?;
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        if let Ok(mut stream) =
            TcpStream::connect_timeout(&addr, left.min(Duration::from_millis(200)))
        {
            // adbd can close USB before delivering the reply. Only the TCP
            // shell identity check can confirm success.
            stream
                .set_read_timeout(Some(left.min(Duration::from_secs(1))))
                .map_err(|_| fail())?;
            let _ = stream.read(&mut [0; 128]);
            return Ok(());
        }
    }
    Err(fail())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    struct FakeUsb(&'static str);
    impl Shell for FakeUsb {
        fn run(&self, _: &str) -> Result<String, String> {
            Ok(format!(
                "PSVRP_ADB\nB3110TEST\n{}\n15: wlan0 inet 192.168.2.4/24\n",
                self.0
            ))
        }
    }

    #[test]
    fn disabled_port_requires_clearance_before_restart() {
        let request = Request::new(None, || true);
        let stage = std::cell::Cell::new(0);
        let begin = || {
            stage.set(1);
            Ok(())
        };
        let info = prepare(&request, &FakeUsb(""), &begin, || {
            assert_eq!(stage.replace(2), 1);
            Ok(())
        })
        .unwrap();
        assert_eq!(stage.get(), 2);
        assert_eq!(info.endpoint.port(), 5555);
    }

    #[test]
    fn enabled_port_does_not_restart_adbd() {
        let request = Request::new(None, || true);
        let info = prepare(
            &request,
            &FakeUsb("5566"),
            &|| unreachable!(),
            || unreachable!(),
        )
        .unwrap();
        assert_eq!(info.endpoint.port(), 5566);
    }

    #[test]
    fn late_authorization_and_cancelled_jobs_cannot_open_tcpip() {
        let active = Arc::new(AtomicBool::new(true));
        let request = Request::new(None, {
            let active = active.clone();
            move || active.load(Ordering::Acquire)
        });
        let timeout = || Err(Failure::Auth("timeout".into()));
        assert!(prepare(&request, &FakeUsb(""), &timeout, || unreachable!()).is_err());
        let cancel = || {
            active.store(false, Ordering::Release);
            Ok(())
        };
        assert!(prepare(&request, &FakeUsb("-1"), &cancel, || unreachable!()).is_err());
    }

    #[test]
    fn forward_rejects_expired_and_nonlocal_addresses() {
        let request = Request::new(None, || true);
        assert!(trigger(&request, "tcp:1234", Instant::now()).is_err());
        let deadline = Instant::now() + Duration::from_secs(1);
        for local in ["tcp:0", "tcp:192.168.2.4:5555", "tcpip:5555", "tcp:70000"] {
            assert!(trigger(&request, local, deadline).is_err());
        }
    }
}
