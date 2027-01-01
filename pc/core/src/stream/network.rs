//! Interface identity is stable across DHCP changes. Only the listening worker
//! owns sockets. Saving a new policy never changes a running session.
use super::PORT;
use crate::settings;
pub use crate::settings::ListenInterface as Interface;
use serde::Serialize;
use socket2::{Domain, Socket, Type};
use std::{
    io,
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    os::windows::io::AsRawSocket,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp},
    Networking::WinSock::*,
};

const REFRESH: Duration = Duration::from_secs(2);

#[derive(Clone, Serialize)]
pub struct Adapter {
    #[serde(flatten)]
    interface: Interface,
    addresses: Vec<Ipv4Addr>,
    #[serde(skip)]
    index: u32,
    #[serde(skip)]
    hardware: bool,
}

fn enumerate() -> io::Result<Vec<Adapter>> {
    let mut table = std::ptr::null_mut();
    // SAFETY: On success IP Helper owns a variable-length table of IPv4
    // rows. Copy all data before releasing it, including the interface alias.
    unsafe {
        let error = GetUnicastIpAddressTable(AF_INET, &mut table);
        if error != 0 {
            return Err(io::Error::from_raw_os_error(error as i32));
        }
        let rows = std::slice::from_raw_parts(
            std::ptr::addr_of!((*table).Table).cast::<MIB_UNICASTIPADDRESS_ROW>(),
            (*table).NumEntries as usize,
        );
        let mut adapters = Vec::<Adapter>::new();
        for row in rows {
            let ip = Ipv4Addr::from(row.Address.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes());
            // Match the headset's lanAddress check. Loopback is not a PC
            // address that a separate headset can connect to.
            if row.DadState != IpDadStatePreferred || !ip.is_private() {
                continue;
            }
            if let Some(adapter) = adapters.iter_mut().find(|a| a.index == row.InterfaceIndex) {
                adapter.addresses.push(ip);
                continue;
            }
            let mut info = MIB_IF_ROW2 {
                InterfaceLuid: row.InterfaceLuid,
                ..Default::default()
            };
            if GetIfEntry2Ex(MibIfEntryNormalWithoutStatistics, &mut info) != 0
                || info.OperStatus != IfOperStatusUp
                || info.Type == IF_TYPE_SOFTWARE_LOOPBACK
            {
                continue;
            }
            let guid = info.InterfaceGuid;
            let id = format!(
                "{:08x}{:04x}{:04x}{:016x}",
                guid.data1,
                guid.data2,
                guid.data3,
                u64::from_be_bytes(guid.data4)
            );
            let end = info
                .Alias
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.Alias.len());
            let name = String::from_utf16_lossy(&info.Alias[..end]);
            adapters.push(Adapter {
                interface: Interface { id, name },
                index: row.InterfaceIndex,
                // HardwareInterface is the low bit in MIB_IF_ROW2.
                hardware: info.InterfaceAndOperStatusFlags._bitfield & 1 != 0,
                addresses: vec![ip],
            });
        }
        FreeMibTable(table.cast());
        Ok(adapters)
    }
}

fn rank(adapters: &mut [Adapter], last: Option<Ipv4Addr>) {
    for adapter in adapters.iter_mut() {
        adapter.addresses.sort_by_key(|ip| (Some(*ip) != last, *ip));
        adapter.addresses.dedup();
    }
    adapters.sort_by_key(|a| (Some(a.addresses[0]) != last, !a.hardware, a.index));
}

#[derive(Default)]
pub struct Inventory {
    cache: Mutex<Option<(Instant, Vec<Adapter>)>>,
    last: Mutex<Option<Ipv4Addr>>,
    path: Option<PathBuf>,
}

impl Inventory {
    pub fn load(path: PathBuf) -> Self {
        let last = std::fs::read(&path)
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok());
        Self {
            last: Mutex::new(last),
            path: Some(path),
            ..Default::default()
        }
    }

    pub fn list(&self, force: bool) -> Vec<Adapter> {
        let mut cache = self.cache.lock().unwrap();
        if force || cache.as_ref().is_none_or(|(at, _)| at.elapsed() >= REFRESH) {
            let mut adapters = enumerate().unwrap_or_default();
            rank(&mut adapters, *self.last.lock().unwrap());
            *cache = Some((Instant::now(), adapters));
        }
        cache.as_ref().unwrap().1.clone()
    }

    pub fn remember(&self, ip: Ipv4Addr) {
        if ip.is_loopback() || self.last.lock().unwrap().replace(ip) == Some(ip) {
            return;
        }
        *self.cache.lock().unwrap() = None;
        if let Some(path) = &self.path
            && let Err(e) = settings::persist(&ip, path)
        {
            eprintln!("Cannot save last streaming address: {e}");
        }
    }
}

#[derive(Serialize)]
pub struct Report {
    pub adapters: Vec<Adapter>,
    pub selected: Option<Interface>,
    pub active: Option<Interface>,
}

impl Report {
    pub fn primary(&self) -> Option<Ipv4Addr> {
        self.adapters
            .iter()
            .find(|a| self.active.as_ref().is_none_or(|s| s.id == a.interface.id))
            .map(|a| a.addresses[0])
    }
}

pub fn selection(inventory: &Inventory, id: String) -> Result<Option<Interface>, String> {
    if id.is_empty() {
        return Ok(None);
    }
    inventory
        .list(true)
        .into_iter()
        .find(|a| a.interface.id == id)
        .map(|a| Some(a.interface))
        .ok_or_else(|| "监听接口不可用，请检查网络。".into())
}

fn discovery_socket(index: Option<u32>, port: u16) -> io::Result<UdpSocket> {
    // A unicast bind misses the headset's limited broadcast. Restrict ingress
    // before bind and route replies over the same interface.
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, None)?;
    if let Some(index) = index {
        for (option, value) in [
            (IP_IFLIST, 1u32),
            (IP_ADD_IFLIST, index),
            (IP_UNICAST_IF, index.to_be()),
        ] {
            // SAFETY: all three options take a DWORD, copied during the call.
            if unsafe {
                setsockopt(
                    socket.as_raw_socket() as _,
                    IPPROTO_IP,
                    option,
                    (&value as *const u32).cast(),
                    size_of::<u32>() as i32,
                )
            } == SOCKET_ERROR
            {
                return Err(io::Error::last_os_error());
            }
        }
    }
    socket.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)).into())?;
    socket.set_nonblocking(true)?;
    Ok(socket.into())
}

#[derive(Default)]
pub(super) struct Listeners {
    tcp: Vec<TcpListener>,
    pub udp: Option<UdpSocket>,
    bound: Option<(u32, Vec<Ipv4Addr>)>,
    checked: Option<Instant>,
}

impl Listeners {
    #[cfg(test)]
    pub fn test(tcp: TcpListener) -> Self {
        Self {
            tcp: vec![tcp],
            ..Default::default()
        }
    }

    pub fn start(inventory: &Inventory, active: Option<&Interface>) -> io::Result<Self> {
        let mut sockets = Self::default();
        if let Some(choice) = active {
            sockets.refresh(inventory, choice)?;
        } else {
            sockets.bind(None, &[Ipv4Addr::UNSPECIFIED], PORT)?;
        }
        Ok(sockets)
    }

    fn bind(&mut self, index: Option<u32>, addresses: &[Ipv4Addr], port: u16) -> io::Result<()> {
        for &ip in addresses {
            let socket = TcpListener::bind((ip, port)).map_err(|e| {
                io::Error::other(format!(
                    "无法监听 TCP {ip}:{port}，请检查网络或端口占用。{e}"
                ))
            })?;
            socket.set_nonblocking(true)?;
            self.tcp.push(socket);
        }
        // Keep manual TCP connections available if UDP is occupied.
        self.udp = discovery_socket(index, port)
            .map_err(|e| eprintln!("UDP discovery unavailable: {e}"))
            .ok();
        Ok(())
    }

    pub fn refresh(&mut self, inventory: &Inventory, choice: &Interface) -> io::Result<bool> {
        if self.checked.is_some_and(|at| at.elapsed() < REFRESH) {
            return Ok(false);
        }
        self.checked = Some(Instant::now());
        let next = inventory
            .list(true)
            .into_iter()
            .find(|a| a.interface.id == choice.id)
            .map(|a| (a.index, a.addresses));
        if next == self.bound {
            return Ok(false);
        }
        self.tcp.clear();
        self.udp = None;
        if let Some((index, addresses)) = &next {
            self.bind(Some(*index), addresses, PORT)?;
        }
        self.bound = next;
        Ok(true)
    }

    pub fn accept(&self) -> io::Result<(TcpStream, SocketAddr)> {
        for socket in &self.tcp {
            match socket.accept() {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                result => return result,
            }
        }
        Err(io::ErrorKind::WouldBlock.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(index: u32, hardware: bool, ips: &[&str]) -> Adapter {
        Adapter {
            index,
            hardware,
            interface: Interface {
                id: index.to_string(),
                name: format!("device {index}"),
            },
            addresses: ips.iter().map(|s| s.parse().unwrap()).collect(),
        }
    }

    #[test]
    fn prefer_hardware_until_a_successful_address_is_known() {
        let mut adapters = vec![
            adapter(1, false, &["192.168.137.1", "10.0.0.1"]),
            adapter(2, true, &["192.168.1.2"]),
        ];
        rank(&mut adapters, None);
        assert_eq!(adapters[0].index, 2);
        let last = "192.168.137.1".parse().unwrap();
        rank(&mut adapters, Some(last));
        let mut report = Report {
            adapters,
            selected: None,
            active: None,
        };
        assert_eq!(report.primary(), Some(last));
        report.active = Some(report.adapters[1].interface.clone());
        assert_eq!(report.primary(), Some("192.168.1.2".parse().unwrap()));
        report.adapters.pop();
        assert_eq!(report.primary(), None);
    }

    #[test]
    fn missing_interface_never_opens_wildcard_sockets() -> io::Result<()> {
        let inventory = Inventory::default();
        let missing = adapter(0, false, &[]).interface;
        let listeners = Listeners::start(&inventory, Some(&missing))?;
        assert!(listeners.tcp.is_empty() && listeners.udp.is_none());
        assert!(selection(&inventory, missing.id).is_err());
        assert!(selection(&inventory, String::new()).unwrap().is_none());
        Ok(())
    }

    #[test]
    fn selected_interface_accepts_discovery_and_replies() -> io::Result<()> {
        let mut index = 0;
        // SAFETY: the index out parameter is valid for the duration of the call.
        let error = unsafe {
            GetBestInterface(u32::from_ne_bytes(Ipv4Addr::LOCALHOST.octets()), &mut index)
        };
        assert_eq!(error, 0);
        let server = discovery_socket(Some(index), 0)?;
        server.set_nonblocking(false)?;
        server.set_read_timeout(Some(Duration::from_secs(1)))?;
        let client = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
        client.set_read_timeout(Some(Duration::from_secs(1)))?;
        client.send_to(
            b"PSVRP_DISCOVER_1",
            (Ipv4Addr::LOCALHOST, server.local_addr()?.port()),
        )?;
        super::super::discovery(&server);
        let mut reply = [0; 64];
        let n = client.recv(&mut reply)?;
        assert_eq!(&reply[..n], b"PSVRP_HOST_1");
        Ok(())
    }

    #[test]
    fn real_interface_filters_discovery_and_binds_tcp() -> io::Result<()> {
        let inventory = Inventory::default();
        let adapters = inventory.list(true);
        for a in &adapters {
            assert!(!a.interface.id.is_empty());
            assert!(!a.interface.name.is_empty());
            assert!(a.addresses.iter().all(Ipv4Addr::is_private));
        }
        let Some(adapter) = adapters.first() else {
            return Ok(());
        };
        let mut listeners = Listeners::default();
        listeners.bind(Some(adapter.index), &adapter.addresses, 0)?;
        for (tcp, &ip) in listeners.tcp.iter().zip(&adapter.addresses) {
            assert_eq!(tcp.local_addr()?.ip(), ip);
        }
        let udp = listeners.udp.unwrap();
        let local = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
        local.send_to(
            b"PSVRP_DISCOVER_1",
            (Ipv4Addr::LOCALHOST, udp.local_addr()?.port()),
        )?;
        udp.set_nonblocking(false)?;
        udp.set_read_timeout(Some(Duration::from_millis(120)))?;
        let e = udp.recv_from(&mut [0; 64]).unwrap_err();
        assert!(matches!(
            e.kind(),
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
        ));
        Ok(())
    }
}
