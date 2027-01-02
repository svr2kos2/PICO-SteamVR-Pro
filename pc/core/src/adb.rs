//! The APK reports input readiness. Explicit input setup and automatic arm-flag
//! synchronization use separate, bounded ADB jobs. Wireless setup can restart
//! adbd, so never do it in the middle of a settings operation.
mod server;
mod usb;
pub(crate) mod wireless;

static OPERATION: std::sync::Mutex<()> = std::sync::Mutex::new(());

const NO_DEVICE: &str = "没有可用的头显调试连接。请开启 USB 调试，用数据线连接电脑并允许调试。";
const REQUEST_AUTH: &str = "请在头显中允许这台电脑进行 USB 调试，然后重试。";
const WRONG_DEVICE: &str = "无法匹配正在串流的头显。请连接同一台 B3110，确认已开启 USB 调试。";
const NO_INPUT: &str =
    "无法确认头显输入组件。请安装签名一致的 PSVRP 主程序和输入 APK，再从头显重新连接电脑。";
pub(crate) const ACCESSIBILITY: u8 = 1;
pub(crate) const CAN_OPEN: u8 = 2;
pub(crate) const MASK_ON: u8 = 4;
pub(crate) const MASK_OFF: u8 = 8;
pub(crate) const RESTORE: u8 = 16;
pub(crate) const POWER_ALLOWLIST: u8 = 32;
pub(crate) const REBIND: u8 = 64;
const REBIND_SERVICE: &str = include_str!("adb/rebind.sh");
const ARM_SESSION: &str = include_str!("adb/arm-session.sh");
const MATCH: &str = r#"session=/sdcard/Android/data/moe.svr.psvrp.headset/files/psvrp-session-id
[ "$(getprop ro.product.model)" = B3110 ] || exit 1
[ "$(cat "$session" 2>/dev/null)" = '@nonce@' ] || exit 1
"#;

// The main APK publishes the second nonce only after checking the companion's
// signature. Require it for all input actions, including power-only repairs.
const INPUT_SERVICE: &str = r#"[ "$(cat "${session%/*}/psvrp-input-id" 2>/dev/null)" = '@nonce@' ] || { echo PSVRP_NO_INPUT; exit 0; }
user=$(am get-current-user) || exit 1
case "$user" in ''|*[!0-9]*) exit 1;; esac
pkg=moe.svr.psvrp.input
component="$pkg/$pkg.CrownService"
found=$(cmd package query-services --components --user "$user" -a android.accessibilityservice.AccessibilityService -p "$pkg" 2>/dev/null) || found=''
case "$found" in
    "$pkg/.CrownService"|"$component") ;;
    *) echo PSVRP_NO_INPUT; exit 0 ;;
esac
"#;

// The list is merged inside Android. Never send existing accessibility
// selections to the PC, replace another service, or read back our changes.
// Reject unexpected output from "settings" rather than writing it back.
const ADD_SERVICE: &str = r#"services() { settings --user "$user" get secure enabled_accessibility_services; }
old=$(services) || exit 1
case "$old" in
    null|'') previous='' ;;
    *[!a-zA-Z0-9._:/\$-]*) exit 1 ;;
    */*) previous="$old:" ;;
    *) exit 1 ;;
esac
case ":$old:" in
    *":$component:"*|*":$pkg/.CrownService:"*) ;;
    *)
        [ "$(services)" = "$old" ] || exit 1
        [ "$(cat "$session" 2>/dev/null)" = '@nonce@' ] || exit 1
        settings --user "$user" put secure enabled_accessibility_services "$previous$component" || exit 1 ;;
esac
"#;

// Keep package names on-device. Only full exemptions count, not system-excidle.
// USB treats a nonzero exit as a session mismatch. A missing success marker
// instead reports a power-specific configuration failure on both transports.
const ADD_POWER_ALLOWLIST: &str = r#"listed() {
    rows=$(dumpsys deviceidle whitelist 2>/dev/null) || exit 0
    valid=0
    while IFS=, read -r kind name id; do
        case "$kind" in system|user) ;; *) continue ;; esac
        case "$id" in ''|*[!0-9]*) continue ;; esac
        valid=1
        [ "$name" = "$pkg" ] && return 0
    done <<EOF
$rows
EOF
    [ "$valid" = 1 ] || exit 0
    return 1
}
if ! listed; then
    [ "$(cat "$session" 2>/dev/null)" = '@nonce@' ] || exit 1
    dumpsys deviceidle whitelist "+$pkg" >/dev/null 2>&1 || exit 0
    listed || exit 0
fi
echo PSVRP_POWER_OK"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Failure {
    NoDevice(String),
    Auth(String),
    Other(String),
}

impl Failure {
    pub(crate) fn message(self) -> String {
        match self {
            Self::NoDevice(m) | Self::Auth(m) | Self::Other(m) => m,
        }
    }
}

trait Shell {
    fn run(&self, command: &str) -> Result<String, String>;
}

struct Target {
    nonce: [u8; 16],
    brightness: Option<u8>,
    missing: u8,
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(result, "{b:02x}").unwrap();
    }
    result
}

impl Target {
    fn guard(&self) -> String {
        MATCH.replace("@nonce@", &hex(&self.nonce))
    }

    fn input_command(&self, action: &str) -> String {
        (MATCH.to_owned() + INPUT_SERVICE + action).replace("@nonce@", &hex(&self.nonce))
    }

    /// Identify the ADB transport, not the settings. A fresh file is produced
    /// by the user-launched APK for precisely this connection. Do not select
    /// by IP, a stale USB serial, the first "device", or model name alone.
    fn identify(&self, shell: &impl Shell) -> Result<bool, String> {
        let cmd = self.guard() + "echo PSVRP_MATCH";
        let output = shell.run(&cmd)?;
        Ok(output.trim() == "PSVRP_MATCH")
    }

    fn apply(&self, shell: &impl Shell) -> Result<(), String> {
        if let Some(percent) = self.brightness {
            // Only the display service accepts brightness on some PICO firmware.
            // Re-check the session in the shell performing the write.
            let raw = (f32::from(percent) * 2.55).round();
            let value = (raw - 1.) / 254.;
            let cmd =
                self.guard() + &format!("cmd display set-brightness {value:.7} && echo PSVRP_SENT");
            return match shell.run(&cmd)?.trim() {
                "PSVRP_SENT" => Ok(()),
                _ => Err("头显未接受亮度调整。".into()),
            };
        }
        if self.missing == REBIND {
            let cmd = self.input_command(REBIND_SERVICE);
            return match shell.run(&cmd)?.trim() {
                "PSVRP_REBIND" => Ok(()),
                "PSVRP_NO_INPUT" => Err(NO_INPUT.into()),
                "PSVRP_GRANT" => {
                    Err("无障碍授权已变化。请等待头显回报，授权已关闭时可重新开启。".into())
                }
                "PSVRP_NOT_STOPPED" => Err(
                    "系统未确认输入服务已停止，未更改授权。请让串流回到前台或从头显重新连接。"
                        .into(),
                ),
                _ => Err("无法请求重新绑定。请检查头显的 USB 调试连接和无障碍授权后重试。".into()),
            };
        }
        if self.missing & !POWER_ALLOWLIST != 0 {
            self.apply_settings(shell)?;
        }
        if self.missing & POWER_ALLOWLIST != 0 {
            // Re-check the session on a separate request so the two deviceidle
            // reads do not share the accessibility command's read timeout.
            let cmd = self.input_command(ADD_POWER_ALLOWLIST);
            let output = shell
                .run(&cmd)
                .map_err(|e| format!("无法确认电池优化例外。{e}"))?;
            match output.trim() {
                "PSVRP_POWER_OK" => (),
                "PSVRP_NO_INPUT" => return Err(NO_INPUT.into()),
                _ => return Err("未能确认电池优化例外，请保持头显连接并单独重试。".into()),
            }
        }
        Ok(())
    }

    fn apply_settings(&self, shell: &impl Shell) -> Result<(), String> {
        // Repeat the connection guard in the same process as the mutations.
        // Only the fixed byte array's lowercase hex ever enters the script.
        let mut cmd = if self.missing & ACCESSIBILITY != 0 {
            self.input_command(ADD_SERVICE)
        } else {
            self.guard()
        };
        if self.missing & (CAN_OPEN | MASK_ON | MASK_OFF | RESTORE) != 0 {
            // Start the on-device rollback helper before the first write.
            // Leave restoration to the same helper if the transport goes away.
            let script = ARM_SESSION
                .replace("@nonce@", &hex(&self.nonce))
                .replace("@restore@", if self.missing == RESTORE { "1" } else { "0" });
            for line in script.lines().map(str::trim) {
                if !line.is_empty() && !line.starts_with('#') {
                    cmd.push_str(line);
                    cmd.push('\n');
                }
            }
        }
        if self.missing & CAN_OPEN != 0 {
            cmd.push_str("setprop debug.pxr.seg.mask.canopenbyapp 0 || exit 1\n");
        }
        if self.missing & MASK_ON != 0 {
            cmd.push_str("setprop debug.pxr.seg.mask.enable 1 || exit 1\n");
        }
        if self.missing & MASK_OFF != 0 {
            cmd.push_str("setprop debug.pxr.seg.mask.enable 0 || exit 1\n");
        }
        cmd.push_str("echo PSVRP_SENT");
        match shell.run(&cmd)?.trim() {
            "PSVRP_SENT" => Ok(()),
            "PSVRP_NO_INPUT" => Err(NO_INPUT.into()),
            _ => Err("配置指令未完成，请保持头显连接并重试。实际状态以头显回报为准。".into()),
        }
    }
}

pub(crate) fn configure(nonce: [u8; 16], missing: u8) -> Result<(), Failure> {
    let allowed = if missing & POWER_ALLOWLIST != 0 {
        POWER_ALLOWLIST | ACCESSIBILITY
    } else {
        ACCESSIBILITY | CAN_OPEN | MASK_ON | MASK_OFF
    };
    if nonce == [0; 16]
        || (!matches!(missing, RESTORE | REBIND) && missing & !allowed != 0)
        || (missing & (MASK_ON | MASK_OFF)) == (MASK_ON | MASK_OFF)
    {
        return Err(Failure::Other("请从头显连接页重新连接电脑。".into()));
    }
    run_target(Target {
        nonce,
        missing,
        brightness: None,
    })
}

/// Only inspect existing transports. Opening direct USB could request authorization.
pub(crate) fn session_connected(nonce: [u8; 16]) -> bool {
    if nonce == [0; 16] {
        return false;
    }
    let Ok(Some(ports)) = server::endpoints() else {
        return false;
    };
    let probe = Target {
        nonce,
        missing: 0,
        brightness: None,
    };
    server::configure(&probe, &ports).is_ok()
}

pub(crate) fn set_brightness(nonce: [u8; 16], percent: u8) -> Result<(), Failure> {
    if nonce == [0; 16] || !(4..=100).contains(&percent) {
        return Err(Failure::Other(WRONG_DEVICE.into()));
    }
    run_target(Target {
        nonce,
        missing: 0,
        brightness: Some(percent),
    })
}

fn run_target(target: Target) -> Result<(), Failure> {
    let _operation = if target.missing == REBIND || target.brightness.is_some() {
        // Rebinding requires a fresh heartbeat. Don't delay a previously
        // admitted request behind a USB authorization dialog.
        OPERATION
            .try_lock()
            .map_err(|_| Failure::Other("正在检查 ADB 连接，请稍后重试。".into()))?
    } else {
        OPERATION.lock().unwrap_or_else(|e| e.into_inner())
    };
    match server::endpoints()? {
        Some(ports) => server::configure(&target, &ports),
        None if target.brightness.is_some() => Err(Failure::NoDevice(NO_DEVICE.into())),
        None => usb::configure(target),
    }
}

#[cfg(test)]
mod tests;
