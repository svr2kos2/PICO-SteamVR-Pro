//! The CLI may use a different local server from the tool that owns USB.
use super::{Failure, is_adb};
use std::{
    env,
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener},
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

fn local_address(host: &str, port: &str) -> Option<SocketAddr> {
    let ip: IpAddr = match host {
        "" | "localhost" => Ipv4Addr::LOCALHOST.into(),
        other => other.trim_matches(['[', ']']).parse().ok()?,
    };
    let port = port.parse().ok()?;
    (ip.is_loopback() && port != 0).then_some(SocketAddr::new(ip, port))
}

fn cli_address() -> Option<SocketAddr> {
    if let Ok(socket) = env::var("ADB_SERVER_SOCKET") {
        let tcp = socket.strip_prefix("tcp:")?;
        let (host, port) = tcp.rsplit_once(':').unwrap_or(("", tcp));
        return local_address(host, port);
    }
    local_address(
        &env::var("ANDROID_ADB_SERVER_ADDRESS").unwrap_or_default(),
        &env::var("ANDROID_ADB_SERVER_PORT").unwrap_or_else(|_| "5037".into()),
    )
}

fn adb_path() -> Option<PathBuf> {
    let path = env::var_os("PATH").unwrap_or_default();
    let sdk = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
        .into_iter()
        .filter_map(env::var_os)
        .map(PathBuf::from)
        .chain(env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Android/Sdk")));
    env::split_paths(&path)
        .chain(sdk.map(|p| p.join("platform-tools")))
        .filter(|p| p.is_absolute())
        .map(|p| p.join("adb.exe"))
        .find(|p| p.is_file())
}

pub(in crate::adb) fn local_server() -> Result<Option<SocketAddr>, Failure> {
    let Some(addr) = cli_address() else {
        // Never send the headset address to a remote ADB service.
        return Ok(None);
    };
    if is_adb(addr) {
        return Ok(Some(addr));
    }
    let Some(adb) = adb_path() else {
        return Ok(None); // Keep standalone support without platform-tools.
    };
    let failed = || Failure::Other(format!("无法连接本机 ADB 服务 {addr}，请检查端口后重试。"));
    // Do not let a CLI version check replace an already running server.
    drop(TcpListener::bind(addr).map_err(|_| failed())?);
    let mut child = Command::new(adb)
        .args(["-L", &format!("tcp:{addr}"), "start-server"])
        .env_remove("ADB_SERVER_SOCKET")
        .env_remove("ANDROID_ADB_SERVER_ADDRESS")
        .env_remove("ANDROID_ADB_SERVER_PORT")
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| failed())?;
    let deadline = Instant::now() + Duration::from_secs(4);
    while child.try_wait().map_err(|_| failed())?.is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            return Err(failed());
        }
        thread::sleep(Duration::from_millis(50));
    }
    is_adb(addr).then_some(Some(addr)).ok_or_else(failed)
}

#[cfg(test)]
#[test]
fn wireless_cli_only_targets_loopback() {
    for host in ["", "localhost", "127.0.0.1", "[::1]"] {
        assert_eq!(local_address(host, "15037").unwrap().port(), 15037);
    }
    for host in ["0.0.0.0", "192.168.2.42", "server"] {
        assert!(local_address(host, "5037").is_none());
    }
    assert!(local_address("", "0").is_none());
}
