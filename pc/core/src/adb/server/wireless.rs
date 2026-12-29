//! Use the local server which already owns the USB transport. Do not start
//! a second server, disconnect other devices, or send tcpip over Wi-Fi.
use super::{Bridge, connection, query, request};
use crate::adb::{
    Failure, NO_DEVICE, REQUEST_AUTH,
    wireless::{Device, Request},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    net::{SocketAddr, SocketAddrV4},
    thread,
    time::{Duration, Instant},
};

pub(in crate::adb) fn enable(
    job: Request,
    ports: &BTreeSet<SocketAddr>,
) -> Result<Device, Failure> {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut usb = None;
    let mut existing = BTreeMap::new();
    let mut auth = false;
    let mut listed = false;
    for &addr in ports {
        let Ok(list) = query(addr, "host:devices-l", deadline) else {
            continue;
        };
        listed = true;
        for line in list.lines() {
            let mut fields = line.split_ascii_whitespace();
            let (Some(serial), Some(state)) = (fields.next(), fields.next()) else {
                continue;
            };
            let mut models = fields.clone().filter_map(|p| p.strip_prefix("model:"));
            let model = models.next();
            if model.is_some_and(|m| m != "B3110") || models.next().is_some() {
                continue;
            }
            // Even after a restart or mode switch, the local server may
            // already have a working connection. Only inspect online routes.
            if serial.contains(':') {
                if state == "device"
                    && model.is_some()
                    && let Ok(endpoint) = serial.parse::<SocketAddrV4>()
                    && endpoint.ip().is_private()
                {
                    existing.entry(endpoint).or_insert(addr);
                }
                continue;
            }
            // Windows often omits usb:... even for a physical USB transport.
            if serial.starts_with("adb-") || serial.starts_with("emulator-") {
                continue;
            }
            auth |= state == "unauthorized";
            if state != "device" || model.is_none() {
                continue;
            }
            if let Some((ref previous, _)) = usb {
                if previous != serial {
                    return Err(Failure::Other("请只通过 USB 连接一台 PICO 头显。".into()));
                }
                continue;
            }
            let id = fields.find_map(|p| p.strip_prefix("transport_id:")?.parse::<u64>().ok());
            let transport = id.map_or_else(
                || format!("host:transport:{serial}"),
                |id| format!("host:transport-id:{id}"),
            );
            usb = Some((
                serial.to_owned(),
                Bridge {
                    addr,
                    transport,
                    deadline,
                },
            ));
        }
    }
    let Some((serial, wired)) = usb else {
        if existing.len() == 1
            && let Some((endpoint, addr)) = existing.pop_first()
        {
            let wifi = Bridge {
                addr,
                transport: format!("host:transport:{endpoint}"),
                deadline,
            };
            let device = job.inspect(&wifi)?;
            if device.endpoint == endpoint {
                return Ok(device);
            }
            return Err(Failure::Other(
                "无线 ADB 地址已变化，请通过 USB 重新连接。".into(),
            ));
        }
        return Err(if !listed {
            Failure::Other("无法读取本机 ADB 设备列表。".into())
        } else if auth {
            Failure::Auth(REQUEST_AUTH.into())
        } else {
            Failure::NoDevice(NO_DEVICE.into())
        });
    };
    let device = job.inspect(&wired)?;
    if device.serial != serial {
        return Err(Failure::Other("USB 头显序列号不一致，请重新连接。".into()));
    }
    let endpoint = device.endpoint;
    let wifi = Bridge {
        addr: wired.addr,
        transport: format!("host:transport:{endpoint}"),
        deadline,
    };
    // A verified route takes precedence even if the firmware left the port
    // property empty. Never restart an already working debug connection.
    match job.verify(&wifi, &serial) {
        Ok(()) => return Ok(device),
        Err(Failure::NoDevice(_)) => (),
        Err(e) => return Err(e),
    }
    if !device.enabled {
        let fail = |_| Failure::Other("无法通过 USB 开启无线 ADB，请检查调试授权。".into());
        let mut stream = connection(wired.addr, deadline).map_err(fail)?;
        request(&mut stream, &wired.transport).map_err(fail)?;
        job.check()?;
        request(&mut stream, "tcpip:5555").map_err(fail)?;
        // The restart may close USB before the reply is fully received.
        let _ = stream.read(&mut [0; 128]);
    }

    // A successful host:connect reply can contain an error. Only a verified
    // shell on the new transport counts, and no retry issues another tcpip.
    for delay in [0, 350, 650, 1000, 1500] {
        job.check()?;
        if Instant::now() + Duration::from_millis(delay) >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(delay));
        job.check()?;
        let _ = query(wired.addr, &format!("host:connect:{endpoint}"), deadline);
        match job.verify(&wifi, &serial) {
            Ok(()) => return Ok(device),
            Err(Failure::NoDevice(_)) => (),
            Err(e) => return Err(e),
        }
    }
    Err(Failure::Other(format!(
        "未能验证无线 ADB {endpoint}，请检查 Wi-Fi 和调试授权。"
    )))
}
