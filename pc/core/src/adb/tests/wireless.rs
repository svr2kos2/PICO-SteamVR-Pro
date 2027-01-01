use super::*;
use crate::adb::wireless::Request;

const USB: &str = "PSP\tdevice product:swan model:B3110 transport_id:8\n";

fn job() -> Request {
    Request::new(Some([0xab; 16]), || true)
}

fn usb_info(listener: &TcpListener, port: &str) {
    list(listener, USB);
    let (mut s, _) = listener.accept().unwrap();
    assert_eq!(smart_request(&mut s), "host:transport-id:8");
    let command = smart_request(&mut s);
    assert!(command.starts_with(&format!("shell:{}", target(0).guard())));
    assert!(command.contains("getprop service.adb.tcp.port"));
    assert!(!command.contains("setprop"));
    write!(
        s,
        "PSVRP_ADB\r\nPSP\r\n{port}\r\n16: wlan0 inet 192.168.2.42/24 scope global wlan0\r\n"
    )
    .unwrap();
}

fn wifi(listener: &TcpListener, port: u16, reply: Option<&str>) {
    let (mut s, _) = listener.accept().unwrap();
    assert_eq!(
        smart_request(&mut s),
        format!("host:transport:192.168.2.42:{port}")
    );
    if let Some(answer) = reply {
        let command = smart_request(&mut s);
        assert!(command.ends_with("getprop ro.serialno"));
        assert!(command.contains("ro.product.model"));
        assert!(command.contains("psvrp-session-id"));
        writeln!(s, "{answer}").unwrap();
    }
}

#[test]
fn wireless_setup_requires_one_authorized_physical_headset() {
    for inventory in [
        "",
        "emulator-5554 device model:B3110",
        "adb-foo._adb-tls-connect._tcp device model:B3110",
        "192.168.2.42:5555 offline model:B3110",
        "192.168.2.42:5555 device model:B3110\n192.168.2.43:5555 device model:B3110",
        "phone device model:Other",
        "PSP unauthorized",
        "PSP offline model:B3110",
        "PSP device model:B3110\nother device model:B3110",
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ports = [listener.local_addr().unwrap()].into_iter().collect();
        let mock = thread::spawn(move || list(&listener, inventory));
        let error = server::enable_wireless(&job(), &ports, || Ok(None)).unwrap_err();
        assert_eq!(
            matches!(error, Failure::Auth(_)),
            inventory.contains("unauthorized")
        );
        mock.join().unwrap();
    }
}

#[test]
fn wireless_tcpip_only_after_usb_check_then_verify_even_when_connect_reports_success() {
    for (port, expected, remote) in [("", 5555, "PSP"), ("5566", 5566, "OTHER")] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ports = [listener.local_addr().unwrap()].into_iter().collect();
        let mock = thread::spawn(move || {
            usb_info(&listener, port);
            wifi(&listener, expected, None);
            if port.is_empty() {
                let (mut s, _) = listener.accept().unwrap();
                assert_eq!(smart_request(&mut s), "host:transport-id:8");
                assert_eq!(smart_request(&mut s), "tcpip:5555");
            }
            let (mut s, _) = listener.accept().unwrap();
            assert_eq!(
                smart_request(&mut s),
                format!("host:connect:192.168.2.42:{expected}")
            );
            s.write_all(b"0009connected").unwrap();
            wifi(&listener, expected, Some(remote));
        });
        let result = server::enable_wireless(&job(), &ports, || Ok(None));
        mock.join().unwrap();
        if remote == "PSP" {
            assert_eq!(result.unwrap().endpoint.to_string(), "192.168.2.42:5555");
        } else {
            assert!(result.unwrap_err().message().contains("一致"));
        }
    }
}

#[test]
fn wireless_connect_uses_cli_server_even_when_another_server_owns_usb() {
    let owner = TcpListener::bind("127.0.0.1:0").unwrap();
    let cli = TcpListener::bind("127.0.0.1:0").unwrap();
    let target = cli.local_addr().unwrap();
    let ports = [owner.local_addr().unwrap(), target].into_iter().collect();
    let inventory = thread::spawn(move || usb_info(&owner, "5566"));
    let mock = thread::spawn(move || {
        list(&cli, "");
        wifi(&cli, 5566, None);
        let (mut s, _) = cli.accept().unwrap();
        assert_eq!(smart_request(&mut s), "host:connect:192.168.2.42:5566");
        s.write_all(b"0009connected").unwrap();
        wifi(&cli, 5566, Some("PSP"));
    });
    let device = server::enable_wireless(&job(), &ports, || Ok(Some(target))).unwrap();
    assert_eq!(device.endpoint.port(), 5566);
    inventory.join().unwrap();
    mock.join().unwrap();
}

#[test]
fn wireless_usb_dropped_before_ack_still_connects_and_retries_only_wifi() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let ports = [listener.local_addr().unwrap()].into_iter().collect();
    let mock = thread::spawn(move || {
        usb_info(&listener, "");
        wifi(&listener, 5555, None);
        let (mut s, _) = listener.accept().unwrap();
        assert_eq!(smart_request(&mut s), "host:transport-id:8");
        let mut command = [0; 14];
        s.read_exact(&mut command).unwrap();
        assert_eq!(&command, b"000atcpip:5555");
        drop(s);
        for reply in [None, Some("PSP")] {
            let (mut s, _) = listener.accept().unwrap();
            assert_eq!(smart_request(&mut s), "host:connect:192.168.2.42:5555");
            s.write_all(b"0009connected").unwrap();
            wifi(&listener, 5555, reply);
        }
    });
    let device = server::enable_wireless(&job(), &ports, || Ok(None)).unwrap();
    assert_eq!(device.endpoint.port(), 5555);
    mock.join().unwrap();
}

#[test]
fn wireless_existing_connection_is_verified_without_a_restart_or_connect() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let ports = [listener.local_addr().unwrap()].into_iter().collect();
    let mock = thread::spawn(move || {
        usb_info(&listener, "");
        wifi(&listener, 5555, Some("PSP"));
    });
    let result = server::enable_wireless(&job(), &ports, || Ok(None));
    mock.join().unwrap();
    assert_eq!(result.unwrap().endpoint.port(), 5555);
}

#[test]
fn wireless_after_unplug_and_mode_change_reuses_only_an_online_matching_address() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let ports = [listener.local_addr().unwrap()].into_iter().collect();
    let mock = thread::spawn(move || {
        list(&listener, "192.168.2.42:5555 device model:B3110");
        let (mut s, _) = listener.accept().unwrap();
        assert_eq!(smart_request(&mut s), "host:transport:192.168.2.42:5555");
        let inspect = smart_request(&mut s);
        assert!(inspect.starts_with("shell:"));
        assert!(inspect.contains("ro.product.model") && inspect.contains("service.adb.tcp.port"));
        write!(s, "PSVRP_ADB\nPSP\n5555\n16: wlan0 inet 192.168.2.42/24\n").unwrap();
    });
    let after_unplug =
        server::enable_wireless(&Request::new(None, || true), &ports, || Ok(None)).unwrap();
    mock.join().unwrap();
    assert_eq!(after_unplug.endpoint.port(), 5555);
}

#[test]
fn wireless_rejects_mismatches_before_tcpip() {
    struct Reply(&'static str);
    impl Shell for Reply {
        fn run(&self, _: &str) -> Result<String, String> {
            Ok(self.0.into())
        }
    }
    for invalid in [
        "",
        "PSVRP_ADB\n\n5555\n16: wlan0 inet 192.168.2.42/24",
        "PSVRP_ADB\nPSP\n70000\n16: wlan0 inet 192.168.2.42/24",
        "PSVRP_ADB\nPSP\n\n16: wlan0 inet 127.0.0.1/8",
        "PSVRP_ADB\nPSP\n\n16: wlan0 inet 203.0.113.1/24",
        "PSVRP_ADB\nPSP\n\n16: eth0 inet 192.168.2.42/24",
    ] {
        assert!(job().inspect(&Reply(invalid)).is_err());
    }
    let device = Reply("PSVRP_ADB\nPSP\n-1\n16: wlan0 inet 10.0.0.7/24");
    assert!(Request::new(None, || false).inspect(&device).is_err());
    assert!(
        Request::new(Some([0; 16]), || true)
            .inspect(&device)
            .is_err()
    );
    let matched = job().inspect(&device).unwrap();
    assert!(!matched.enabled);
    assert_eq!(matched.endpoint.to_string(), "10.0.0.7:5555");
}
