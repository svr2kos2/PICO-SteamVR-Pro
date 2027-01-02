//! Exercise the real legacy ADB shell, mksh file descriptors and session
//! handoff on a B3110. Only files in a unique test directory may be changed.
use super::super::{CAN_OPEN, MASK_OFF, MASK_ON, RESTORE, hex};
use super::{Bridge, Duration, Instant, Shell, Target};

struct Sandbox {
    bridge: Bridge,
    dir: String,
}

impl Sandbox {
    fn command(&self, body: &str) -> String {
        self.bridge
            .run(&format!("cd {} || exit 1\n{body}", self.dir))
            .unwrap()
            .trim()
            .into()
    }

    fn start(&self, nonce: [u8; 16]) {
        self.command(&format!("printf {} >session", hex(&nonce)));
    }

    fn check(&self, expected: &str) {
        let command = r#"printf '%s/%s' "$(cat can)" "$(cat mask)""#;
        assert_eq!(self.command(command), expected);
    }
}

impl Shell for Sandbox {
    fn run(&self, command: &str) -> Result<String, String> {
        let script = command
            .replace("/data/local/tmp/psvrp-arm-v1", &self.dir)
            .replace(
                "/sdcard/Android/data/moe.svr.psvrp.headset/files/psvrp-session-id",
                &format!("{}/session", self.dir),
            )
            .replace("getprop debug.pxr.seg.mask.canopenbyapp", "cat can")
            .replace("getprop debug.pxr.seg.mask.enable", "cat mask")
            .replace("setprop debug.pxr.seg.mask.canopenbyapp ", "echo >can ")
            .replace("setprop debug.pxr.seg.mask.enable ", "echo >mask ");
        assert!(!script.contains("setprop") && !script.contains("getprop debug."));
        assert!(!script.contains("/sdcard/") && !script.contains("settings "));
        assert!(script.contains(&format!("store={}\n", self.dir)));
        self.bridge.run(&script)
    }
}

#[test]
#[ignore = "set PSVRP_TEST_ADB_PORT and PSVRP_TEST_TRANSPORT to a B3110 with the APK running"]
fn on_device_rollback_with_file_backed_properties() {
    let port: u16 = std::env::var("PSVRP_TEST_ADB_PORT")
        .unwrap()
        .parse()
        .unwrap();
    let id: u64 = std::env::var("PSVRP_TEST_TRANSPORT")
        .unwrap()
        .parse()
        .unwrap();
    let bridge = Bridge {
        addr: ([127, 0, 0, 1], port).into(),
        transport: format!("host:transport-id:{id}"),
        deadline: Instant::now() + Duration::from_secs(20),
    };
    let dir = bridge
        .run(r#"[ "$(getprop ro.product.model)" = B3110 ] && pidof moe.svr.psvrp.headset >/dev/null && mktemp -d /data/local/tmp/psvrp-test.XXXXXX"#)
        .unwrap().trim().to_owned();
    let suffix = dir.strip_prefix("/data/local/tmp/psvrp-test.").unwrap();
    assert!(suffix.len() == 6 && suffix.bytes().all(|b| b.is_ascii_alphanumeric()));
    let s = Sandbox { bridge, dir };
    let apply = |nonce, missing| {
        Target {
            nonce,
            missing,
            brightness: None,
        }
        .apply(&s)
    };
    let a = [0x12; 16];
    let b = [0x34; 16];
    s.command("echo 1 >can; echo 0 >mask");
    s.start(a);
    apply(a, CAN_OPEN | MASK_ON).unwrap();
    s.check("0/1");
    apply(a, MASK_OFF).unwrap();
    s.check("0/0");
    s.start(b);
    assert!(apply(a, RESTORE).is_err());
    apply(b, MASK_ON).unwrap();
    s.check("1/1");
    apply(b, RESTORE).unwrap();
    s.check("1/0");
    // A failed cleanup or a killed helper must not become the new baseline.
    s.command(
        "echo orphan >owner; (cat /proc/sys/kernel/random/boot_id; echo 0; echo 1) >snapshot",
    );
    apply(b, RESTORE).unwrap();
    s.check("0/1");
    s.command("printf 'previous-boot\\n1\\n0\\n' >snapshot");
    apply(b, RESTORE).unwrap();
    s.check("0/1");
    assert_eq!(s.command("test ! -e snapshot && echo clean"), "clean");
    s.command(": >can; echo 1 >mask");
    apply(b, CAN_OPEN | MASK_OFF).unwrap();
    s.check("0/0");
    // No further ADB jobs participate in rollback after this disconnect.
    s.command("rm session");
    assert_eq!(
        s.command("exec 9>>session.lock; flock 9 9>&9 && echo stopped"),
        "stopped"
    );
    s.check("/1");
    s.command(&format!(
        "rm can mask owner edit.lock session.lock && cd .. && rmdir {}",
        s.dir
    ));
}
