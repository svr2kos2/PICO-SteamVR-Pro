//! Direct transports are a last resort, only when there is no system server.
mod wireless;
use super::{
    Failure, NO_DEVICE, REQUEST_AUTH, Shell, Target, WRONG_DEVICE, server, wireless::Request,
};
use adb_client::{
    ADBDeviceExt,
    usb::{ADBUSBDevice, find_all_connected_adb_devices},
};
use rsa::pkcs8::{EncodePrivateKey, LineEnding};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

static IN_PROGRESS: AtomicBool = AtomicBool::new(false);
const PICO_VENDOR: u16 = 0x2d40;
const DRIVER: &str = "无法打开头显的 ADB 接口，请检查 USB 调试、数据线和 Windows ADB 驱动。";
const KEY: &str = "无法准备 PSVRP 的本地 USB 调试授权，请检查当前账户的应用数据目录。";

// adb_client uses a new temporary key for every session if no key exists.
// Keep one private to this Windows user's app data. Never overwrite adbkey.
fn key_file() -> Result<PathBuf, Failure> {
    let dir =
        PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or_else(|| Failure::Other(KEY.into()))?)
            .join("PSVRP-Pro")
            .join("usb");
    let path = dir.join("adbkey");
    if path.is_file() {
        return Ok(path);
    }
    fs::create_dir_all(&dir).map_err(|_| Failure::Other(KEY.into()))?;
    let key = rsa::PrivateKey::new(&mut rand::rngs::SysRng, 2048)
        .map_err(|_| Failure::Other(KEY.into()))?;
    let pem = key
        .to_pkcs8_pem(LineEnding::LF)
        .map_err(|_| Failure::Other(KEY.into()))?;
    let temp = dir.join(format!(".pending-{}", std::process::id()));
    let mut f = fs::File::create_new(&temp).map_err(|_| Failure::Other(KEY.into()))?;
    let written = f.write_all(pem.as_bytes()).and_then(|_| f.sync_all());
    drop(f);
    // Link without replacing a valid key created concurrently.
    let linked = written.and_then(|_| fs::hard_link(&temp, &path));
    let _ = fs::remove_file(&temp);
    if linked.is_err() && !path.is_file() {
        return Err(Failure::Other(KEY.into()));
    }
    Ok(path)
}

struct Direct<D> {
    device: D,
    deadline: Instant,
}
impl<D: ADBDeviceExt> Shell for Direct<D> {
    fn run(&self, command: &str) -> Result<String, String> {
        if Instant::now() >= self.deadline {
            return Err(REQUEST_AUTH.into());
        }
        // Use the same response limit as the local server transport.
        let mut buffer = [0; 4096];
        let mut output = buffer.as_mut_slice();
        let code = self
            .device
            .shell_command(command, Some(&mut output), None)
            .map_err(|_| "头显没有响应 ADB 命令，请重新连接并允许调试。")?;
        if code.is_some_and(|v| v != 0) {
            return Err(WRONG_DEVICE.into());
        }
        let remaining = output.len();
        std::str::from_utf8(&buffer[..buffer.len() - remaining])
            .map(str::to_owned)
            .map_err(|_| "头显调试响应无效。".into())
    }
}

// Opening a USB transport may itself prompt for authorization. Filter before
// creating a key or starting the handshake, even for a single attached device.
fn pico_product(devices: impl IntoIterator<Item = (u16, u16)>) -> Result<u16, Failure> {
    let mut pico = devices
        .into_iter()
        .filter_map(|(vendor, product)| (vendor == PICO_VENDOR).then_some(product));
    let product = pico
        .next()
        .ok_or_else(|| Failure::NoDevice(NO_DEVICE.into()))?;
    if pico.next().is_some() {
        return Err(Failure::Other(
            "发现多个 PICO USB 调试设备。请仅连接当前头显，或通过已有 ADB 服务配置。".into(),
        ));
    }
    Ok(product)
}

fn product_id() -> Result<u16, Failure> {
    let devices = find_all_connected_adb_devices().map_err(|_| Failure::Other(DRIVER.into()))?;
    pico_product(devices.iter().map(|d| (d.vendor_id, d.product_id)))
}

fn connect(deadline: Instant, product_id: u16) -> Result<Direct<ADBUSBDevice>, Failure> {
    let key = key_file()?;
    if Instant::now() >= deadline {
        return Err(Failure::Auth(REQUEST_AUTH.into()));
    }
    if server::endpoints()?.is_some() {
        return Err(Failure::Other(
            "已有 ADB 服务启动，请重试以使用该服务。".into(),
        ));
    }
    let device = ADBUSBDevice::new_with_custom_private_key(PICO_VENDOR, product_id, &key)
        .map_err(|_| Failure::Auth(REQUEST_AUTH.into()))?;
    Ok(Direct { device, deadline })
}

enum Progress<T> {
    Applying,
    Finished(Result<T, Failure>),
}

fn wait_for_result<T>(recv: mpsc::Receiver<Progress<T>>, deadline: Instant) -> Result<T, Failure> {
    let mut applying = false;
    loop {
        match recv.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Progress::Applying) => applying = true,
            Ok(Progress::Finished(result)) => return result,
            Err(_) if applying => {
                // The device may already have changed one or both properties.
                // Keep rollback armed even if the reply never reaches us.
                return Err(Failure::Other(
                    "未收到 ADB 配置结果，可能已写入部分设置。请检查连接和头显回报。".into(),
                ));
            }
            Err(_) => return Err(Failure::Auth(REQUEST_AUTH.into())),
        }
    }
}

type Begin<'a> = &'a dyn Fn() -> Result<(), Failure>;

fn run<T: Send + 'static>(
    action: impl FnOnce(Instant, Begin<'_>) -> Result<T, Failure> + Send + 'static,
) -> Result<T, Failure> {
    // Some firmware waits for the authorization dialog indefinitely. A late
    // response must never apply a change to a session that already timed out.
    if IN_PROGRESS.swap(true, Ordering::AcqRel) {
        return Err(Failure::Auth(REQUEST_AUTH.into()));
    }
    // A zero-capacity channel makes Applying a rendezvous. If the caller
    // already timed out during authorization, the worker cannot start a write.
    let (send, recv) = mpsc::sync_channel(0);
    let deadline = Instant::now() + Duration::from_secs(15);
    let started = thread::Builder::new()
        .name("headset-usb".into())
        .spawn(move || {
            struct Guard;
            impl Drop for Guard {
                fn drop(&mut self) {
                    IN_PROGRESS.store(false, Ordering::Release);
                }
            }
            let guard = Guard;
            let result = action(deadline, &|| {
                if Instant::now() >= deadline {
                    return Err(Failure::Auth(REQUEST_AUTH.into()));
                }
                send.send(Progress::Applying)
                    .map_err(|_| Failure::Auth(REQUEST_AUTH.into()))
            });
            drop(guard);
            let _ = send.send(Progress::Finished(result));
        });
    if started.is_err() {
        IN_PROGRESS.store(false, Ordering::Release);
        return Err(Failure::Other(DRIVER.into()));
    }
    wait_for_result(recv, deadline)
}

fn apply(target: &Target, shell: &impl Shell, begin: Begin<'_>) -> Result<(), Failure> {
    match target.identify(shell) {
        Ok(true) => {
            if target.missing != 0 || target.brightness.is_some() {
                begin()?;
            }
            target.apply(shell).map_err(Failure::Other)
        }
        Ok(false) => Err(Failure::NoDevice(WRONG_DEVICE.into())),
        Err(e) if e == WRONG_DEVICE => Err(Failure::NoDevice(e)),
        Err(e) if e == REQUEST_AUTH => Err(Failure::Auth(e)),
        Err(e) => Err(Failure::Other(e)),
    }
}

pub(super) fn configure(target: Target) -> Result<(), Failure> {
    match product_id() {
        Ok(id) => run(move |deadline, begin| apply(&target, &connect(deadline, id)?, begin)),
        Err(Failure::NoDevice(_)) => {
            wireless::reuse(move |shell, _, begin| apply(&target, shell, begin))
        }
        Err(e) => Err(e),
    }
}

pub(super) fn wireless(request: Request) -> Result<super::wireless::Device, Failure> {
    wireless::enable(request)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeout_before_apply_rejects_late_authorization() {
        let (send, recv) = mpsc::sync_channel(0);
        let result = wait_for_result::<()>(recv, Instant::now());
        assert_eq!(result, Err(Failure::Auth(REQUEST_AUTH.into())));
        assert!(send.send(Progress::Applying).is_err());
    }

    #[test]
    fn timeout_after_apply_keeps_rollback_armed() {
        // Queue the boundary in advance to test a timeout without sleeping.
        let (send, recv) = mpsc::sync_channel(1);
        send.send(Progress::Applying).unwrap();
        let result = wait_for_result::<()>(recv, Instant::now());
        assert!(matches!(result, Err(Failure::Other(_))));
    }

    #[test]
    fn completed_write_returns_its_actual_result() {
        let (send, recv) = mpsc::sync_channel(0);
        let worker = thread::spawn(move || {
            send.send(Progress::Applying).unwrap();
            send.send(Progress::Finished(Ok(()))).unwrap();
        });
        assert_eq!(
            wait_for_result(recv, Instant::now() + Duration::from_secs(2)),
            Ok(())
        );
        worker.join().unwrap();
    }

    #[test]
    fn usb_selection_requires_exactly_one_pico_before_authorization() {
        let phone = (0x1234, 0x5678);
        let headset = (0x2d40, 0x5678);
        assert!(matches!(pico_product([]), Err(Failure::NoDevice(_))));
        assert!(matches!(pico_product([phone]), Err(Failure::NoDevice(_))));
        assert_eq!(pico_product([phone, headset]), Ok(headset.1));
        assert_eq!(pico_product([headset, phone]), Ok(headset.1));
        for other in [headset, (0x2d40, 0xabcd)] {
            assert!(matches!(
                pico_product([headset, phone, other]),
                Err(Failure::Other(_))
            ));
        }
    }
}
