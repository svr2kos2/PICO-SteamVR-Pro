//! Only an authorized, identified USB headset can supply a new wireless address.
//! Never accept an address, port, serial number or shell command from the UI.
use super::{Failure, OPERATION, Shell, Target, WRONG_DEVICE, server, usb};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::Arc;

const WIFI: &str = "请将头显和电脑接入同一个可信的局域网，再重试。";
const MISMATCH: &str = "无法确认无线设备与 USB 头显一致，请检查连接。";
const IDENTITY: &str = r#"[ "$(getprop ro.product.model)" = B3110 ] || exit 1
"#;
const DEVICE_INFO: &str = r#"echo PSVRP_ADB
getprop ro.serialno
getprop service.adb.tcp.port
ip -o -4 addr show wlan0"#;

#[derive(Clone, Debug)]
pub(super) struct Device {
    pub(super) serial: String,
    pub(super) endpoint: SocketAddrV4,
    pub(super) enabled: bool,
}

#[derive(Clone)]
pub(crate) struct Request {
    nonce: Option<[u8; 16]>,
    current: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl Request {
    pub(crate) fn new(
        nonce: Option<[u8; 16]>,
        current: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Self {
        Self {
            nonce,
            current: Arc::new(current),
        }
    }

    pub(crate) fn run(self) -> Result<SocketAddrV4, Failure> {
        let _operation = OPERATION.lock().unwrap_or_else(|e| e.into_inner());
        self.check()?;
        let device = match server::endpoints()? {
            Some(ports) => server::enable_wireless(&self, &ports, server::local_server),
            None => {
                let device = usb::wireless(self.clone())?;
                server::connect_direct(&self, &device)?;
                Ok(device)
            }
        }?;
        Ok(device.endpoint)
    }

    pub(crate) fn check(&self) -> Result<(), Failure> {
        if !(self.current)() || self.nonce == Some([0; 16]) {
            return Err(Failure::Other("设置或头显连接已变化，请重试。".into()));
        }
        Ok(())
    }

    fn guard(&self) -> String {
        match self.nonce {
            Some(nonce) => Target {
                nonce,
                missing: 0,
                brightness: None,
            }
            .guard(),
            None => IDENTITY.into(),
        }
    }

    pub(super) fn inspect(&self, shell: &impl Shell) -> Result<Device, Failure> {
        self.check()?;
        let output = shell
            .run(&(self.guard() + DEVICE_INFO))
            .map_err(Failure::Other)?;
        let mut lines = output.lines().map(str::trim);
        if lines.next() != Some("PSVRP_ADB") {
            return Err(Failure::Other(WRONG_DEVICE.into()));
        }
        let serial = lines
            .next()
            .filter(|s| !s.is_empty() && s.len() <= 128)
            .ok_or_else(|| Failure::Other("无法核对头显序列号。".into()))?;
        let port = match lines.next() {
            Some("" | "-1" | "0") => None,
            s => Some(
                s.and_then(|v| v.parse::<u16>().ok())
                    .filter(|p| *p != 0)
                    .ok_or_else(|| Failure::Other("无法确认头显的 ADB 端口。".into()))?,
            ),
        };
        let ip = lines
            .find_map(|line| {
                let mut fields = line.split_ascii_whitespace();
                if fields.nth(1)? != "wlan0" || fields.next()? != "inet" {
                    return None;
                }
                fields
                    .next()?
                    .split_once('/')?
                    .0
                    .parse::<Ipv4Addr>()
                    .ok()
                    .filter(Ipv4Addr::is_private)
            })
            .ok_or_else(|| Failure::Other(WIFI.into()))?;
        Ok(Device {
            serial: serial.to_owned(),
            endpoint: SocketAddrV4::new(ip, port.unwrap_or(5555)),
            enabled: port.is_some(),
        })
    }

    pub(super) fn verify(&self, shell: &impl Shell, serial: &str) -> Result<(), Failure> {
        self.check()?;
        let actual = shell
            .run(&(self.guard() + "getprop ro.serialno"))
            .map_err(Failure::NoDevice)?;
        if actual.trim() != serial {
            return Err(Failure::Other(MISMATCH.into()));
        }
        Ok(())
    }
}
