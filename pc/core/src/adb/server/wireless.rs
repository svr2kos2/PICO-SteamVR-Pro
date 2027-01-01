//! Only the USB owner may send tcpip. Connect Wi-Fi on the server used
//! by the CLI, which may be different from the USB owner.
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
    job: &Request,
    ports: &BTreeSet<SocketAddr>,
    cli: impl FnOnce() -> Result<Option<SocketAddr>, Failure>,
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
                job.check()?;
                if let Some(target) = cli()?
                    && target != addr
                {
                    connect_verified(job, &device, target, None)?;
                }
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
    job.check()?;
    let target = cli()?.unwrap_or(wired.addr);
    let restart = (!device.enabled && !existing.contains_key(&device.endpoint)).then_some(&wired);
    connect_verified(job, &device, target, restart)?;
    Ok(device)
}

fn start_tcpip(job: &Request, wired: &Bridge) -> Result<(), Failure> {
    let fail = |_| Failure::Other("无法通过 USB 开启无线 ADB，请检查调试授权。".into());
    let mut stream = connection(wired.addr, wired.deadline).map_err(fail)?;
    request(&mut stream, &wired.transport).map_err(fail)?;
    job.check()?;
    // Restarting adbd can drop USB even before the OKAY arrives.
    match request(&mut stream, "tcpip:5555") {
        Ok(()) => {
            let _ = stream.read(&mut [0; 128]);
        }
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => return Err(fail(e)),
        Err(_) => (),
    }
    Ok(())
}

// A private adb_client socket isn't visible to adb devices.
pub(in crate::adb) fn connect_direct(job: &Request, device: &Device) -> Result<(), Failure> {
    job.check()?;
    if let Some(addr) = super::local_server()? {
        connect_verified(job, device, addr, None)?;
    }
    Ok(())
}

fn connect_verified(
    job: &Request,
    device: &Device,
    addr: SocketAddr,
    restart: Option<&Bridge>,
) -> Result<(), Failure> {
    let endpoint = device.endpoint;
    let mut wifi = Bridge {
        addr,
        transport: format!("host:transport:{endpoint}"),
        deadline: Instant::now() + Duration::from_secs(2),
    };
    // Never restart an already working debug connection.
    match job.verify(&wifi, &device.serial) {
        Err(Failure::NoDevice(_)) => (),
        result => return result,
    }
    if let Some(wired) = restart {
        start_tcpip(job, wired)?;
    }
    let deadline = Instant::now() + Duration::from_secs(8);
    wifi.deadline = deadline;
    // A successful host:connect reply can contain an error. Only a verified
    // shell on the new transport counts, and no retry issues another tcpip.
    for delay in [0, 350, 650, 1000, 1500] {
        job.check()?;
        if Instant::now() + Duration::from_millis(delay) >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(delay));
        job.check()?;
        let _ = query(addr, &format!("host:connect:{endpoint}"), deadline);
        match job.verify(&wifi, &device.serial) {
            Ok(()) => return Ok(()),
            Err(Failure::NoDevice(_)) => (),
            Err(e) => return Err(e),
        }
    }
    Err(Failure::Other(format!(
        "未能验证无线 ADB {endpoint}，请检查 Wi-Fi 和调试授权。"
    )))
}
