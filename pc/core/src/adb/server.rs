//! Probe running local ADB servers without changing them. Only wireless
//! setup can start the CLI server, after identifying the headset.
use std::{
    collections::BTreeSet,
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::ERROR_INSUFFICIENT_BUFFER,
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID,
        TCP_TABLE_OWNER_PID_LISTENER,
    },
    Networking::WinSock::{AF_INET, AF_INET6},
};

use super::{Failure, NO_DEVICE, REQUEST_AUTH, Shell, Target};

mod cli;
mod wireless;
pub(super) use cli::local_server;
pub(super) use wireless::{connect_direct, enable as enable_wireless};

/// None permits USB. Even a running server with an empty device list rules out
/// direct USB. Failure to establish ownership must never count as "no ADB".
pub(super) fn endpoints() -> Result<Option<BTreeSet<SocketAddr>>, Failure> {
    let owners = crate::processes::matching(&["adb.exe", "adb64.exe", "adb-server.exe"])
        .map_err(|_| Failure::Other("无法检查已有 ADB 服务，请稍后重试。".into()))?;
    let mut ports = BTreeSet::new();
    let mut candidates = vec![5037u16, 15037];
    for name in ["ANDROID_ADB_SERVER_PORT", "ADB_SERVER_SOCKET"] {
        if let Ok(value) = std::env::var(name)
            && let Some(Ok(port)) = value.rsplit(':').next().map(str::parse::<u16>)
        {
            candidates.push(port);
        }
    }
    for af in [AF_INET, AF_INET6] {
        let rows = local_listeners(af)
            .map_err(|_| Failure::Other("无法查询 ADB 监听端口，请检查本机网络服务。".into()))?;
        for (pid, endpoint) in rows {
            if owners.iter().any(|p| p.0 == pid)
                || (candidates.contains(&endpoint.port()) && is_adb(endpoint))
            {
                ports.insert(endpoint);
            }
        }
    }
    if !ports.is_empty() {
        Ok(Some(ports))
    } else if owners.is_empty() {
        Ok(None)
    } else {
        Err(Failure::Other(
            "检测到已有 ADB 进程，但没有可用的本地服务。请检查 ADB 端口后重试。".into(),
        ))
    }
}

fn local_listeners(af: u16) -> io::Result<Vec<(u32, SocketAddr)>> {
    let mut words = vec![0u32; 1024];
    for _ in 0..3 {
        let mut bytes = (words.len() * 4) as u32;
        // SAFETY: the buffer is DWORD aligned, the byte count is its exact
        // capacity and the OS writes only the table for the requested family.
        let rc = unsafe {
            GetExtendedTcpTable(
                words.as_mut_ptr().cast(),
                &mut bytes,
                0,
                af.into(),
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if rc == ERROR_INSUFFICIENT_BUFFER && bytes < 16_777_216 {
            words.resize((bytes as usize).div_ceil(4), 0);
            continue;
        }
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc as i32));
        }
        let mut sockets = Vec::new();
        let count = words[0] as usize;
        let width = if af == AF_INET {
            size_of::<MIB_TCPROW_OWNER_PID>()
        } else {
            size_of::<MIB_TCP6ROW_OWNER_PID>()
        } / 4;
        if count > (words.len() - 1) / width {
            return Err(io::ErrorKind::InvalidData.into());
        }
        for row in words[1..].chunks_exact(width).take(count) {
            // SAFETY: both Windows structs are C-layout DWORD-aligned rows of
            // unsigned integers, and each chunk has the exact row length.
            let (pid, ip, port) = unsafe {
                if af == AF_INET {
                    let r = &*row.as_ptr().cast::<MIB_TCPROW_OWNER_PID>();
                    (
                        r.dwOwningPid,
                        IpAddr::V4(Ipv4Addr::from(r.dwLocalAddr.to_ne_bytes())),
                        r.dwLocalPort,
                    )
                } else {
                    let r = &*row.as_ptr().cast::<MIB_TCP6ROW_OWNER_PID>();
                    (
                        r.dwOwningPid,
                        IpAddr::V6(Ipv6Addr::from(r.ucLocalAddr)),
                        r.dwLocalPort,
                    )
                }
            };
            let local = match ip {
                IpAddr::V4(a) if a.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
                IpAddr::V6(a) if a.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
                a if a.is_loopback() => a,
                _ => continue,
            };
            sockets.push((pid, SocketAddr::new(local, u16::from_be(port as u16))));
        }
        return Ok(sockets);
    }
    Err(io::ErrorKind::WouldBlock.into())
}

fn connection(addr: SocketAddr, deadline: Instant) -> io::Result<TcpStream> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let stream = TcpStream::connect_timeout(&addr, left.min(Duration::from_millis(300)))?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(left.min(Duration::from_millis(1500))))?;
    stream.set_write_timeout(Some(left.min(Duration::from_millis(500))))?;
    Ok(stream)
}

fn request(stream: &mut TcpStream, service: &str) -> io::Result<()> {
    if service.len() > 0xffff {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    stream.write_all(format!("{:04x}{service}", service.len()).as_bytes())?;
    let mut ack = [0; 4];
    stream.read_exact(&mut ack)?;
    if &ack != b"OKAY" {
        return Err(io::ErrorKind::ConnectionRefused.into());
    }
    Ok(())
}

fn query(addr: SocketAddr, name: &str, deadline: Instant) -> io::Result<String> {
    let mut stream = connection(addr, deadline)?;
    request(&mut stream, name)?;
    let mut len = [0; 4];
    stream.read_exact(&mut len)?;
    let len = std::str::from_utf8(&len)
        .ok()
        .and_then(|s| u16::from_str_radix(s, 16).ok())
        .ok_or(io::ErrorKind::InvalidData)?;
    let mut buf = vec![0; len.into()];
    stream.read_exact(&mut buf)?;
    String::from_utf8(buf).map_err(|_| io::ErrorKind::InvalidData.into())
}

fn is_adb(addr: SocketAddr) -> bool {
    query(
        addr,
        "host:version",
        Instant::now() + Duration::from_millis(180),
    )
    .is_ok_and(|v| v.len() == 4 && u16::from_str_radix(&v, 16).is_ok())
}

struct Bridge {
    addr: SocketAddr,
    transport: String,
    deadline: Instant,
}
impl Shell for Bridge {
    fn run(&self, command: &str) -> Result<String, String> {
        let mut s = connection(self.addr, self.deadline).map_err(|_| "无法连接已有 ADB 服务。")?;
        request(&mut s, &self.transport).map_err(|_| "ADB 设备已离线，请重新连接头显。")?;
        request(&mut s, &format!("shell:{command}"))
            .map_err(|_| "无法在已连接的头显上执行配置。")?;
        let mut output = String::new();
        s.take(4097)
            .read_to_string(&mut output)
            .map_err(|_| "ADB 未及时响应，请检查头显连接。")?;
        if output.len() > 4096 {
            return Err("ADB 返回异常，请重试。".into());
        }
        Ok(output)
    }
}

pub(super) fn configure(target: &Target, ports: &BTreeSet<SocketAddr>) -> Result<(), Failure> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut auth_needed = false;
    let mut offline = false;
    let mut wrong_session = false;
    let mut unidentified = None;
    let mut failure = None;
    let mut inventory = false;
    for &addr in ports {
        let Ok(list) = query(addr, "host:devices-l", deadline) else {
            continue;
        };
        inventory = true;
        for line in list.lines() {
            let mut fields = line.split_ascii_whitespace();
            let (Some(serial), Some(state)) = (fields.next(), fields.next()) else {
                continue;
            };
            // Filter even disconnected transports before reporting a headset
            // error. ADB often omits the model until USB debugging is allowed.
            let mut models = fields.clone().filter_map(|p| p.strip_prefix("model:"));
            match models.next() {
                Some("B3110") if models.next().is_none() => {}
                Some(_) => continue,
                None => {
                    let hint = match state {
                        "unauthorized" => {
                            "有未授权的 ADB 设备，无法核对型号。请在当前头显中允许 USB 调试。"
                        }
                        "offline" => "有离线的 ADB 设备，无法核对型号。请重新连接当前头显后重试。",
                        "device" => {
                            "ADB 未提供设备型号，无法确认 B3110。请检查当前头显的调试连接。"
                        }
                        _ => continue,
                    };
                    unidentified.get_or_insert(hint);
                    continue;
                }
            }
            match state {
                "unauthorized" => {
                    auth_needed = true;
                    continue;
                }
                "offline" => {
                    offline = true;
                    continue;
                }
                "device" => {}
                _ => continue,
            }
            let id = fields.find_map(|v| v.strip_prefix("transport_id:")?.parse::<u64>().ok());
            let transport = id.map_or_else(
                || format!("host:transport:{serial}"),
                |v| format!("host:transport-id:{v}"),
            );
            let bridge = Bridge {
                addr,
                transport,
                deadline,
            };
            match target.identify(&bridge) {
                Ok(true) => return target.apply(&bridge).map_err(Failure::Other),
                Ok(false) => wrong_session = true,
                Err(e) => failure = Some(e),
            }
        }
    }
    if !inventory {
        return Err(Failure::Other(
            "已有 ADB 服务无法访问，请检查本机 ADB 端口后重试。".into(),
        ));
    }
    if let Some(e) = failure {
        return Err(Failure::Other(e));
    }
    if auth_needed {
        return Err(Failure::Auth(REQUEST_AUTH.into()));
    }
    if offline {
        return Err(Failure::Other(
            "头显 ADB 已离线，请重新连接 USB 并确认调试授权。".into(),
        ));
    }
    // Keep unrelated devices quiet during automatic sync. A manual request
    // still receives the reason why the current headset could not be selected.
    let hint = if wrong_session {
        super::WRONG_DEVICE
    } else {
        unidentified.unwrap_or(NO_DEVICE)
    };
    Err(Failure::NoDevice(hint.into()))
}

#[cfg(test)]
mod rollback;

#[cfg(test)]
#[test]
#[ignore = "requires an already connected B3110; echoes a fixed string only"]
fn live_transport_echo() {
    let deadline = Instant::now() + Duration::from_secs(5);
    for addr in endpoints().unwrap().unwrap() {
        let inventory = query(addr, "host:devices-l", deadline).unwrap();
        for line in inventory.lines() {
            let fields: Vec<_> = line.split_ascii_whitespace().collect();
            if fields.get(1) != Some(&"device") || !fields.contains(&"model:B3110") {
                continue;
            }
            let id = fields
                .iter()
                .find_map(|f| f.strip_prefix("transport_id:")?.parse::<u64>().ok())
                .unwrap();
            let bridge = Bridge {
                addr,
                transport: format!("host:transport-id:{id}"),
                deadline,
            };
            assert_eq!(
                bridge.run("s=PSVRP_ROUTE\necho \"$s\"").unwrap().trim(),
                "PSVRP_ROUTE"
            );
            return;
        }
    }
    panic!("Connect the B3110 to an existing ADB server to run this check.");
}
