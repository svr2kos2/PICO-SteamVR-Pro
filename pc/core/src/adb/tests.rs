use super::*;
mod wireless;
use std::{
    cell::RefCell,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    thread,
    time::Duration,
};

struct Fake(RefCell<Vec<String>>);
impl Shell for Fake {
    fn run(&self, command: &str) -> Result<String, String> {
        self.0.borrow_mut().push(command.into());
        if command.ends_with("echo PSVRP_MATCH") {
            Ok("PSVRP_MATCH\r\n".into())
        } else if command.ends_with("echo PSVRP_POWER_OK") {
            Ok("PSVRP_POWER_OK\r\n".into())
        } else {
            Ok("PSVRP_SENT\r\n".into())
        }
    }
}

fn target(missing: u8) -> Target {
    Target {
        nonce: [0xab; 16],
        brightness: None,
        missing,
    }
}

#[test]
fn never_write_without_matching_connection_and_valid_mask() {
    assert!(matches!(configure([0; 16], 7), Err(Failure::Other(_))));
    assert!(matches!(
        configure([0; 16], POWER_ALLOWLIST),
        Err(Failure::Other(_))
    ));
    for invalid in [
        128,
        REBIND | ACCESSIBILITY,
        REBIND | RESTORE,
        REBIND | MASK_ON,
        REBIND | POWER_ALLOWLIST,
        RESTORE | MASK_ON,
        RESTORE | ACCESSIBILITY,
        RESTORE | POWER_ALLOWLIST,
        POWER_ALLOWLIST | CAN_OPEN,
        POWER_ALLOWLIST | MASK_ON,
        POWER_ALLOWLIST | ACCESSIBILITY | MASK_OFF,
    ] {
        assert!(matches!(
            configure([1; 16], invalid),
            Err(Failure::Other(_))
        ));
    }
    assert!(matches!(
        configure([1; 16], MASK_ON | MASK_OFF),
        Err(Failure::Other(_))
    ));
}

#[test]
fn power_setup_is_separate_guarded_and_can_run_after_accessibility() {
    for mask in [POWER_ALLOWLIST, ACCESSIBILITY | POWER_ALLOWLIST] {
        let shell = Fake(RefCell::default());
        let t = target(mask);
        t.apply(&shell).unwrap();
        let calls = shell.0.borrow();
        assert_eq!(calls.len(), if mask == POWER_ALLOWLIST { 1 } else { 2 });
        for call in calls.iter() {
            assert!(call.starts_with(&t.input_command("")));
            assert!(call.contains("/Android/data/moe.svr.psvrp.headset/files/psvrp-session-id"));
            assert!(call.contains("${session%/*}/psvrp-input-id"));
            assert!(call.contains("pkg=moe.svr.psvrp.input\n"));
            assert!(!call.contains("pkg=moe.svr.psvrp.headset"));
            assert!(!call.contains("moe.svr.psvrpinput"));
        }
        if mask & ACCESSIBILITY != 0 {
            assert!(calls[0].contains("enabled_accessibility_services"));
            assert!(!calls[0].contains("deviceidle"));
        }
        let power = calls.last().unwrap();
        assert!(power.starts_with(&t.guard()));
        assert!(power.len() + "shell:".len() < 4096);
        assert!(!power.contains(['@', '\r']));
        assert!(!power.contains("settings ") && !power.contains("setprop "));
        assert!(power.contains(r#"dumpsys deviceidle whitelist "+$pkg""#));
        assert!(!power.contains("whitelist -"));
    }
}

#[test]
fn missing_companion_explains_how_to_fix_both_actions() {
    struct Missing;
    impl Shell for Missing {
        fn run(&self, _: &str) -> Result<String, String> {
            Ok("PSVRP_NO_INPUT\r\n".into())
        }
    }
    for flags in [
        ACCESSIBILITY,
        REBIND,
        POWER_ALLOWLIST,
        ACCESSIBILITY | POWER_ALLOWLIST,
    ] {
        assert_eq!(target(flags).apply(&Missing).unwrap_err(), NO_INPUT);
    }
}

#[test]
fn rebind_is_one_guarded_request_and_does_not_enable_other_features() {
    struct Reply(&'static str);
    impl Shell for Reply {
        fn run(&self, cmd: &str) -> Result<String, String> {
            assert!(cmd.starts_with(&target(REBIND).input_command("")));
            assert!(cmd.contains("dumpsys accessibility"));
            assert!(!cmd.contains("deviceidle") && !cmd.contains("setprop "));
            assert!(cmd.len() + "shell:".len() < 4096);
            assert!(!cmd.contains(['@', '\r']));
            Ok(self.0.into())
        }
    }
    for reply in [
        "",
        "PSVRP_SENT",
        "PSVRP_GRANT",
        "PSVRP_NOT_STOPPED",
        "other/.Private",
    ] {
        let error = target(REBIND).apply(&Reply(reply)).unwrap_err();
        assert!(!error.contains("Private"));
    }
    target(REBIND).apply(&Reply("PSVRP_REBIND\r\n")).unwrap();
}

#[test]
fn power_requires_its_own_confirmation_and_keeps_device_output_private() {
    struct Reply(Result<String, String>);
    impl Shell for Reply {
        fn run(&self, _: &str) -> Result<String, String> {
            self.0.clone()
        }
    }
    for reply in [
        Ok(String::new()),
        Ok("PSVRP_SENT".into()),
        Ok("user,some.other.app,1234\nPSVRP_POWER_OK".into()),
        Err("timeout".into()),
    ] {
        let error = target(POWER_ALLOWLIST).apply(&Reply(reply)).unwrap_err();
        assert!(error.contains("电池优化"));
        assert!(!error.contains("some.other.app"));
    }
}

// Shell built-ins and mocks only. Keep traces on stderr separate from ADB replies.
const MOCK_INPUT: &str = r#"
exec 3>&2
session=/fake/psvrp-session-id
am() { echo 10; }
cmd() {
    [ "$*" = 'package query-services --components --user 10 -a android.accessibilityservice.AccessibilityService -p moe.svr.psvrp.input' ] || return 1
    echo "$FOUND"
}
cat() {
    case "$1" in
        /fake/psvrp-session-id) echo "$SESSION" ;;
        /fake/psvrp-input-id) echo "$INPUT_ID" ;;
        *) return 1 ;;
    esac
}
settings() {
    if [ "$*" = '--user 10 get secure enabled_accessibility_services' ]; then
        echo "$SERVICES"
    else
        echo "$*" >&3
    fi
}
dumpsys() {
    echo "$*" >&3
    if [ "$#" = 2 ]; then
        printf '%s\n' "$ROWS"
    else
        echo "Added: moe.svr.psvrp.input"
        ROWS=$AFTER
    fi
}
"#;

fn mock_input_command(action: &str) -> std::process::Command {
    let sh = std::env::var_os("PSVRP_TEST_SH").unwrap();
    let cmd = (MOCK_INPUT.to_owned() + INPUT_SERVICE + action).replace("@nonce@", "current");
    let mut process = std::process::Command::new(sh);
    process
        .args(["-c", &cmd])
        .env("FOUND", "moe.svr.psvrp.input/.CrownService")
        .env("INPUT_ID", "current")
        .env("SESSION", "current");
    process
}

#[test]
#[ignore = "set PSVRP_TEST_SH to a POSIX sh executable, e.g. Git for Windows"]
fn rebind_script_checks_the_current_user_and_crash_then_restores_only_our_grant() {
    // Run the detached body in a subshell. No Android commands or device access.
    let script = r#"
setsid() {
    [ "$1" = /system/bin/sh ] && [ "$2" = -c ] || exit 1
    code=$3
    shift 4
    eval "$code"
}
settings() {
    case "$*" in
        '--user 10 get secure enabled_accessibility_services') echo "$SERVICES" ;;
        '--user 10 put secure enabled_accessibility_services '*)
            echo "write=$6" >&3
            SERVICES=$6 ;;
        *) echo "unexpected settings command" >&3; return 1 ;;
    esac
}
sleep() {
    if [ "$1" = 1 ]; then
        SESSION=gone
        if [ -n "$CHANGE" ]; then SERVICES=$CHANGE; fi
    fi
    return 0
}
dumpsys() {
    [ "$*" = accessibility ] || return 1
    echo "currentUserId=$CURRENT
User state[
    attributes:{id=10, other=false}
    Binding services:{$BINDING}
    Crashed services:{other/.Foo, $CRASHED}
User state[
    attributes:{id=0, other=false}
    Crashed services:{$FOUND}"
}
"#
    .to_string()
        + REBIND_SERVICE
        + "\nwait\n";
    let ours = "moe.svr.psvrp.input/.CrownService";
    let full = "moe.svr.psvrp.input/moe.svr.psvrp.input.CrownService";
    let old = format!("other/.A:{ours}:other/.B");
    let check = |services: &str, vars: &[(&str, &str)], expected: &str| {
        let out = mock_input_command(&script)
            .env("SERVICES", services)
            .env("CURRENT", "10")
            .env("CRASHED", full)
            .envs(vars.iter().copied())
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8(out.stderr).unwrap().replace('\r', ""),
            expected,
            "{vars:?}"
        );
        assert!(!String::from_utf8(out.stdout).unwrap().contains("other/"));
    };
    for (key, value) in [
        ("CURRENT", "0"),
        ("INPUT_ID", "old"),
        ("SESSION", "old"),
        ("FOUND", "other/.Foo"),
        ("BINDING", ours),
        ("CRASHED", ""),
        ("CRASHED", "moe.svr.psvrp.input/.CrownServiceExtra"),
    ] {
        check(&old, &[(key, value)], "");
    }
    for invalid in [
        "null",
        "other/.A",
        "Permission denied",
        &format!("{ours}:{full}"),
    ] {
        check(invalid, &[], "");
    }
    check(
        &old,
        &[],
        &format!("write=other/.A:other/.B\nwrite={old}\n"),
    );
    check(
        full,
        &[("CRASHED", ours)],
        &format!("write=\nwrite={full}\n"),
    );
    check(
        &old,
        &[("CHANGE", "other/.C")],
        &format!("write=other/.A:other/.B\nwrite=other/.C:{ours}\n"),
    );
    check(&old, &[("CHANGE", full)], "write=other/.A:other/.B\n");
}

#[test]
#[ignore = "set PSVRP_TEST_SH to a POSIX sh executable, e.g. Git for Windows"]
fn input_script_requires_the_companion_and_preserves_other_services() {
    let short = "moe.svr.psvrp.input/.CrownService";
    let full = "moe.svr.psvrp.input/moe.svr.psvrp.input.CrownService";
    for (found, marker) in [
        (short, ""),
        (short, "stale"),
        ("No services found", "current"),
        ("moe.svr.psvrpinput/.HeadsetService", "current"),
        ("moe.svr.psvrp.headset/.CrownService", "current"),
        ("moe.svr.psvrp.input/.CrownServiceExtra", "current"),
    ] {
        for script in [ADD_SERVICE, ADD_POWER_ALLOWLIST] {
            let out = mock_input_command(script)
                .env("FOUND", found)
                .env("INPUT_ID", marker)
                .output()
                .unwrap();
            assert!(out.stderr.is_empty());
            assert_eq!(
                String::from_utf8(out.stdout).unwrap().trim(),
                "PSVRP_NO_INPUT"
            );
        }
    }
    let other = "moe.svr.psvrpinput/.HeadsetService:example/.Other";
    let write = "--user 10 put secure enabled_accessibility_services";
    for (services, session, trace) in [
        ("null", "current", format!("{write} {full}\n")),
        (other, "current", format!("{write} {other}:{full}\n")),
        (short, "current", String::new()),
        (full, "current", String::new()),
        (other, "stale", String::new()),
        ("Permission denied", "current", String::new()),
    ] {
        let out = mock_input_command(ADD_SERVICE)
            .env("FOUND", full)
            .env("SERVICES", services)
            .env("SESSION", session)
            .output()
            .unwrap();
        assert!(out.stdout.is_empty());
        assert_eq!(
            String::from_utf8(out.stderr).unwrap().replace('\r', ""),
            trace
        );
    }
}

#[test]
#[ignore = "set PSVRP_TEST_SH to a POSIX sh executable, e.g. Git for Windows"]
fn power_script_checks_exact_full_exemption_and_reads_back_after_add() {
    let check = "deviceidle whitelist\n";
    let write = "deviceidle whitelist +moe.svr.psvrp.input\n";
    let add = format!("{check}{write}{check}");
    let ready = "user,moe.svr.psvrp.input,10118";
    let other = "user,moe.svr.psvrpinput,10101\nuser,moe.svr.psvrp.headset,10117\nuser,moe.svr.psvrp.input.extra,10102\nsystem-excidle,moe.svr.psvrp.input,10118";
    for (rows, after, session, trace, success) in [
        (ready, "", "current", check, true),
        (
            "system,moe.svr.psvrp.input,10118",
            "",
            "current",
            check,
            true,
        ),
        (other, ready, "current", add.as_str(), true),
        (other, other, "current", add.as_str(), false),
        ("Permission denied", ready, "current", check, false),
        (other, ready, "stale", check, false),
    ] {
        let out = mock_input_command(ADD_POWER_ALLOWLIST)
            .env("ROWS", rows)
            .env("AFTER", after)
            .env("SESSION", session)
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8(out.stderr).unwrap().replace('\r', ""),
            trace
        );
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().trim(),
            if success { "PSVRP_POWER_OK" } else { "" }
        );
    }
}

#[test]
fn only_missing_values_are_written_no_adb_readback() {
    for mask in (0u8..16).filter(|m| m & (MASK_ON | MASK_OFF) != (MASK_ON | MASK_OFF)) {
        let shell = Fake(RefCell::default());
        let t = target(mask);
        assert!(t.identify(&shell).unwrap());
        t.apply(&shell).unwrap();
        let calls = shell.0.borrow();
        assert_eq!(calls.len(), 1 + usize::from(mask != 0));
        for script in calls.iter() {
            assert!(script.contains(&"ab".repeat(16)));
            assert!(script.len() + "shell:".len() < 4096);
            assert!(!script.contains(['@', '\r']));
            assert!(!script.contains("dumpsys"));
            assert!(!script.contains("settings delete"));
        }
        assert!(!calls[0].contains("getprop debug."));
        if mask == 0 {
            continue;
        }
        let s = &calls[1];
        let arms = mask & (CAN_OPEN | MASK_ON | MASK_OFF) != 0;
        assert_eq!(s.contains("setsid "), arms);
        assert_eq!(
            s.matches("getprop debug.").count(),
            if arms { 2 } else { 0 }
        );
        if arms {
            assert!(s.contains("pid=$(pidof moe.svr.psvrp.headset)"));
            assert!(s.contains("can=$(getprop debug.pxr.seg.mask.canopenbyapp)"));
            assert!(s.contains("mask=$(getprop debug.pxr.seg.mask.enable)"));
            assert!(s.contains("restore=0\n"));
            assert!(s.find("mv pending snapshot").unwrap() < s.find("setsid ").unwrap());
        }
        assert_eq!(
            s.contains("enabled_accessibility_services"),
            mask & ACCESSIBILITY != 0
        );
        assert_eq!(s.contains("psvrp-input-id"), mask & ACCESSIBILITY != 0);
        assert_eq!(
            s.contains("setprop debug.pxr.seg.mask.canopenbyapp 0"),
            mask & CAN_OPEN != 0
        );
        assert_eq!(
            s.contains("setprop debug.pxr.seg.mask.enable 1"),
            mask & MASK_ON != 0
        );
        assert_eq!(
            s.contains("setprop debug.pxr.seg.mask.enable 0"),
            mask & MASK_OFF != 0
        );
        if mask & CAN_OPEN != 0 && mask & (MASK_ON | MASK_OFF) != 0 {
            assert!(s.find("canopenbyapp 0").unwrap() < s.rfind("mask.enable ").unwrap());
        }
    }
}

#[test]
fn release_only_stops_the_current_device_session_and_has_no_fixed_defaults() {
    let shell = Fake(RefCell::default());
    target(RESTORE).apply(&shell).unwrap();
    let calls = shell.0.borrow();
    let s = &calls[0];
    assert!(s.contains(&format!("nonce={}\nrestore=1\n", "ab".repeat(16))));
    assert!(!s.contains("enabled_accessibility_services"));
    let writes: Vec<_> = s
        .lines()
        .filter(|line| line.starts_with("setprop "))
        .collect();
    assert_eq!(writes.len(), 2);
    assert!(writes[0].contains(r#"enable "$mask""#));
    assert!(writes[1].contains(r#"canopenbyapp "$can""#));
    assert!(!s.contains("echo \"$mask\"") && !s.contains("echo \"$can\""));
}

fn smart_request(s: &mut TcpStream) -> String {
    s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let mut len = [0; 4];
    s.read_exact(&mut len).unwrap();
    let mut data = vec![0; usize::from_str_radix(std::str::from_utf8(&len).unwrap(), 16).unwrap()];
    s.read_exact(&mut data).unwrap();
    s.write_all(b"OKAY").unwrap();
    String::from_utf8(data).unwrap()
}

fn list(listener: &TcpListener, devices: &str) {
    let (mut s, _) = listener.accept().unwrap();
    assert_eq!(smart_request(&mut s), "host:devices-l");
    write!(s, "{:04x}{devices}", devices.len()).unwrap();
}

#[test]
fn running_servers_route_by_nonce_even_when_another_device_appears_first() {
    let listeners = [
        TcpListener::bind("127.0.0.1:0").unwrap(),
        TcpListener::bind("127.0.0.1:0").unwrap(),
    ];
    let ports = listeners.iter().map(|s| s.local_addr().unwrap()).collect();
    let [a, b] = listeners;
    let (first, second) = if a.local_addr().unwrap() < b.local_addr().unwrap() {
        (a, b)
    } else {
        (b, a)
    };
    let mock = thread::spawn(move || {
        list(&first, "");
        list(
            &second,
            "PHONE\tdevice model:OTHER transport_id:4\n\
             UNKNOWN\tdevice transport_id:5\n\
             DEV1\tdevice model:B3110 transport_id:6\n\
             DEV2\tdevice model:B3110 transport_id:7\n",
        );
        for (transport, answer) in [(6, ""), (7, "PSVRP_MATCH\n"), (7, "PSVRP_SENT\n")] {
            let (mut stream, _) = second.accept().unwrap();
            assert_eq!(
                smart_request(&mut stream),
                format!("host:transport-id:{transport}")
            );
            let cmd = smart_request(&mut stream);
            assert!(cmd.starts_with("shell:"));
            assert_eq!(cmd.contains("setprop"), answer.starts_with("PSVRP_SENT"));
            stream.write_all(answer.as_bytes()).unwrap();
        }
    });
    server::configure(&target(7), &ports).unwrap();
    mock.join().unwrap();
}

#[test]
fn session_probe_matches_without_applying_settings() {
    assert!(!session_connected([0; 16]));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let ports = [listener.local_addr().unwrap()].into_iter().collect();
    let mock = thread::spawn(move || {
        list(&listener, "HEADSET\tdevice model:B3110 transport_id:8\n");
        let (mut stream, _) = listener.accept().unwrap();
        assert_eq!(smart_request(&mut stream), "host:transport-id:8");
        assert_eq!(
            smart_request(&mut stream),
            format!("shell:{}echo PSVRP_MATCH", target(0).guard())
        );
        stream.write_all(b"PSVRP_MATCH\n").unwrap();
    });
    server::configure(&target(0), &ports).unwrap();
    mock.join().unwrap();
}

#[test]
fn online_server_classifies_no_device_auth_and_offline_errors() {
    for (devices, expected_kind, hint) in [
        ("", "no_device", "USB 调试"),
        ("phone\tunauthorized model:OTHER\n", "no_device", NO_DEVICE),
        ("phone\toffline model:OTHER\n", "no_device", NO_DEVICE),
        ("unk\tunauthorized transport_id:9\n", "no_device", "允许"),
        ("unknown\toffline transport_id:2\n", "no_device", "离线"),
        ("unknown\tdevice transport_id:7\n", "no_device", "型号"),
        ("device1\tunauthorized model:B3110\n", "auth", "允许"),
        ("device2\toffline model:B3110\n", "other", "离线"),
        (
            "phone\tunauthorized model:OTHER\nheadset\toffline model:B3110\n",
            "other",
            "离线",
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ports = [listener.local_addr().unwrap()].into_iter().collect();
        let mock = thread::spawn(move || list(&listener, devices));
        let err = server::configure(&target(7), &ports).unwrap_err();
        match expected_kind {
            "no_device" => assert!(matches!(err, Failure::NoDevice(_))),
            "auth" => assert!(matches!(err, Failure::Auth(_))),
            _ => assert!(matches!(err, Failure::Other(_))),
        }
        assert!(err.message().contains(hint));
        mock.join().unwrap();
    }
}

#[test]
fn different_headset_session_is_quiet_but_explains_manual_failure() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let ports = [listener.local_addr().unwrap()].into_iter().collect();
    let mock = thread::spawn(move || {
        list(&listener, "OTHER\tdevice model:B3110 transport_id:8\n");
        let (mut stream, _) = listener.accept().unwrap();
        assert_eq!(smart_request(&mut stream), "host:transport-id:8");
        let cmd = smart_request(&mut stream);
        assert!(cmd.starts_with("shell:") && cmd.contains(&"ab".repeat(16)));
        assert!(!cmd.contains("setprop") && !cmd.contains("settings"));
        // The nonce guard exits without a PSVRP_MATCH response.
    });
    let err = server::configure(&target(MASK_ON), &ports).unwrap_err();
    mock.join().unwrap();
    assert_eq!(err, Failure::NoDevice(WRONG_DEVICE.into()));
}

#[test]
#[ignore = "requires a running system ADB server, probes its host inventory only"]
fn local_server_inventory() {
    let servers = server::endpoints().unwrap().expect("no running ADB server");
    assert!(!servers.is_empty());
    for addr in &servers {
        println!("local server port {}", addr.port());
    }
}

#[test]
#[ignore = "requires PSVRP_TEST_SESSION from the connected headset, read only"]
fn live_session_probe() {
    let raw = std::env::var("PSVRP_TEST_SESSION").unwrap();
    assert!(raw.len() == 32 && raw.bytes().all(|b| b.is_ascii_hexdigit()));
    let mut nonce =
        std::array::from_fn(|i| u8::from_str_radix(&raw[i * 2..i * 2 + 2], 16).unwrap());
    assert!(session_connected(nonce));
    nonce[0] ^= 1;
    assert!(!session_connected(nonce));
}

#[test]
fn display_service_requires_current_session_and_bounded_level() {
    assert!(set_brightness([0; 16], 51).is_err());
    for level in [0, 3, 101, 255] {
        assert!(set_brightness([1; 16], level).is_err());
    }
    let shell = Fake(RefCell::new(Vec::new()));
    let mut t = target(0);
    t.brightness = Some(51);
    t.apply(&shell).unwrap();
    let cmds = shell.0.borrow();
    assert!(cmds[0].starts_with(&t.guard()));
    assert!(cmds[0].ends_with("cmd display set-brightness 0.5078740 && echo PSVRP_SENT"));
}
