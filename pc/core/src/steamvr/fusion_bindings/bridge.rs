//! Optional, session-scoped copy of SteamVR's already serialized autosave.
//! Keep the original promise, POST, callbacks and Workshop selection intact.
use super::{Duration, Instant, Path, PathBuf, TYPE, Value, checked, fs, invalid, io};
use std::{
    io::Write,
    net::{Ipv4Addr, TcpListener, TcpStream},
};

const SCRIPT: &str = "resources/webinterface/dashboard/controllerbindingui.js";
const STOCK: &str = "e3cb03aade6a03140424f9115e7eddbb2881326bb8e4f879b07e77b423ec0ebd";
const ANCHOR: &str = r#"const r=(0,m.E)(l);return console.log("Saving binding "#;
const BEGIN: &str = "/*PSVRP-preview-v1*/";
const END: &str = "/*PSVRP-end*/";
const LIMIT: usize = 256 * 1024;

fn is_stock(text: &str) -> bool {
    use ring::digest::{SHA256, digest};
    digest(&SHA256, text.as_bytes())
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
        == STOCK
}

fn patched(stock: &str, endpoint: &str) -> io::Result<String> {
    if !is_stock(stock) || stock.matches(ANCHOR).count() != 1 {
        return Err(invalid());
    }
    let at = stock.find(ANCHOR).unwrap() + "const r=(0,m.E)(l);".len();
    let mut out = stock.to_owned();
    let snippet = include_str!("preview.js")
        .trim()
        .replace("ENDPOINT", endpoint);
    out.insert_str(at, &format!("{BEGIN}{snippet}{END}"));
    Ok(out)
}

// Only undo our exact insertion. Never overwrite a Steam update or user edit.
fn unpatched(current: &str) -> Option<String> {
    let (start, rest) = current.split_once(BEGIN)?;
    let (snippet, end) = rest.split_once(END)?;
    let endpoint = snippet.split_once("ws://localhost:")?.1.split_once('"')?.0;
    let (port, nonce) = endpoint.split_once('/')?;
    port.parse::<u16>().ok()?;
    u128::from_str_radix(nonce, 16).ok()?;
    let original = format!("{start}{end}");
    (patched(&original, endpoint).ok()? == current).then_some(original)
}

fn replace(path: &Path, expected: &str, new: &str) -> io::Result<()> {
    let temp = path.with_extension(format!("psvrp-{}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&temp)?;
    let result = (|| {
        file.write_all(new.as_bytes())?;
        file.sync_all()?;
        drop(file);
        if !path.symlink_metadata()?.is_file() || fs::read(path)? != expected.as_bytes() {
            return Err(invalid());
        }
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

pub(in crate::steamvr) struct Session {
    path: PathBuf,
    stock: String,
    installed: String,
}
impl Drop for Session {
    fn drop(&mut self) {
        if let Err(e) = replace(&self.path, &self.installed, &self.stock) {
            eprintln!("SteamVR gesture editor restore skipped: {e}");
        }
    }
}

pub(in crate::steamvr) fn recover(runtime: &Path) {
    let path = runtime.join(SCRIPT);
    if let Ok(current) = fs::read_to_string(&path)
        && let Some(original) = unpatched(&current)
        && let Err(e) = replace(&path, &current, &original)
    {
        eprintln!("SteamVR gesture editor recovery skipped: {e}");
    }
}

pub(in crate::steamvr) fn start(runtime: &Path) -> io::Result<(Session, Inbox)> {
    let path = runtime.join(SCRIPT);
    let stock = fs::read_to_string(&path)?;
    let inbox = Inbox::bind()?;
    let installed = patched(&stock, &inbox.endpoint)?;
    replace(&path, &stock, &installed)?;
    eprintln!("PSVRP gesture preview enabled for this session");
    Ok((
        Session {
            path,
            stock,
            installed,
        },
        inbox,
    ))
}

pub(in crate::steamvr) struct Inbox {
    listener: TcpListener,
    endpoint: String,
    latest: f64,
    pending: Option<(Instant, Value)>,
}

impl Inbox {
    fn bind() -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let endpoint = format!(
            "{}/{:032x}",
            listener.local_addr()?.port(),
            rand::random::<u128>()
        );
        Ok(Self {
            listener,
            endpoint,
            latest: 0.0,
            pending: None,
        })
    }

    fn receive(&self, stream: &mut TcpStream) -> io::Result<(f64, Value)> {
        use tungstenite::{
            Message, accept_hdr_with_config,
            handshake::server::{ErrorResponse, Request, Response},
            protocol::WebSocketConfig,
        };
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(Duration::from_millis(150)))?;
        stream.set_write_timeout(Some(Duration::from_millis(100)))?;
        let mut serial = 0.0;
        let check = |req: &Request, response: Response| {
            let uri = req.uri();
            let origin = req.headers().get("Origin").and_then(|v| v.to_str().ok());
            serial = uri
                .query()
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or_default();
            if !matches!(
                origin,
                Some("http://127.0.0.1:27062" | "http://localhost:27062")
            ) || uri.path().strip_prefix('/') != self.endpoint.split_once('/').map(|(_, p)| p)
                || !serial.is_finite()
                || serial <= self.latest
            {
                let mut error = ErrorResponse::new(None);
                *error.status_mut() = tungstenite::http::StatusCode::FORBIDDEN;
                return Err(error);
            }
            Ok(response)
        };
        let config = WebSocketConfig::default()
            .read_buffer_size(8192)
            .max_frame_size(Some(LIMIT))
            .max_message_size(Some(LIMIT));
        let mut ws = accept_hdr_with_config(stream, check, Some(config)).map_err(|_| invalid())?;
        let Message::Text(body) = ws.read().map_err(|_| invalid())? else {
            return Err(invalid());
        };
        let mut msg: Value = serde_json::from_str(&body)?;
        let app = msg["app_key"].as_str().ok_or_else(invalid)?;
        if msg["controller_type"] != TYPE
            || msg["save_type"] != "autosave"
            || msg["binding"]["category"] != "steamvr_input"
        {
            return Err(invalid());
        }
        checked(&msg["binding"], app, TYPE)?;
        let _ = ws.close(None);
        Ok((serial, msg["binding"].take()))
    }

    pub(super) fn poll(&mut self) -> bool {
        let mut changed = false;
        for _ in 0..4 {
            let Ok((mut stream, _)) = self.listener.accept() else {
                break;
            };
            if let Ok((serial, draft)) = self.receive(&mut stream) {
                self.latest = serial;
                self.pending = Some((Instant::now(), draft));
                changed = true;
            }
        }
        changed
    }

    pub(super) fn waiting(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn take(&mut self) -> Option<Value> {
        if self.pending.as_ref()?.0.elapsed() < Duration::from_millis(120) {
            return None;
        }
        self.pending.take().map(|(_, v)| v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_latest_valid_gesture_autosave_is_forwarded() -> io::Result<()> {
        let mut inbox = Inbox::bind()?;
        let mut send = |origin: &str,
                        token: bool,
                        seq: u64,
                        mode: &str,
                        kind: &str|
         -> io::Result<bool> {
            let stream = TcpStream::connect(inbox.listener.local_addr()?)?;
            let path = if token {
                inbox.endpoint.split_once('/').unwrap().1
            } else {
                "expired"
            };
            let app = match seq {
                4 => super::super::DASH,
                5 => "openvr.component.other",
                _ => "steam.app.123",
            };
            let body=json!({"controller_type":TYPE,"save_type":mode,"app_key":app,
                "binding":{"app_key":app,"controller_type":kind,"category":"steamvr_input","bindings":{},"revision":seq}}).to_string();
            use tungstenite::client::IntoClientRequest;
            let mut req = format!("ws://localhost/{path}?{seq}")
                .into_client_request()
                .unwrap();
            req.headers_mut().insert("Origin", origin.parse().unwrap());
            let client = std::thread::spawn(move || {
                if let Ok((mut ws, _)) = tungstenite::client(req, stream) {
                    ws.send(tungstenite::Message::text(body)).unwrap();
                    let _ = ws.read();
                }
            });
            let accepted = inbox.poll();
            client.join().unwrap();
            Ok(accepted)
        };
        let local = "http://127.0.0.1:27062";
        assert!(!send("http://example.com", true, 2, "autosave", TYPE)?);
        assert!(!send(local, false, 2, "autosave", TYPE)?);
        assert!(!send(local, true, 2, "personal", TYPE)?);
        assert!(!send(local, true, 2, "autosave", "knuckles")?);
        assert!(send(local, true, 2, "autosave", TYPE)?);
        assert!(send(local, true, 4, "autosave", TYPE)?);
        assert!(!send(local, true, 5, "autosave", TYPE)?);
        assert!(!send(local, true, 3, "autosave", TYPE)?);
        assert!(inbox.take().is_none());
        inbox.pending.as_mut().unwrap().0 -= Duration::from_millis(130);
        let draft = inbox.take().unwrap();
        assert_eq!(draft["revision"], 4);
        assert_eq!(draft["app_key"], super::super::DASH);
        assert!(inbox.take().is_none());
        Ok(())
    }

    #[test]
    #[ignore = "requires a local SteamVR 2.19.7 installation and headless Edge"]
    fn editor_copy_roundtrip() -> io::Result<()> {
        let runtime = PathBuf::from(std::env::var_os("PSVRP_TEST_STEAMVR").unwrap());
        crate::steamvr::tests::with_user_fixture(|temp| {
            let js = temp.join(SCRIPT);
            fs::create_dir_all(js.parent().unwrap())?;
            fs::copy(runtime.join(SCRIPT), &js)?;
            let before = fs::read(&js)?;
            let (session, mut inbox) = start(temp)?;
            let patched = fs::read_to_string(&js)?;
            assert_eq!(unpatched(&patched).unwrap().as_bytes(), before);
            assert!(unpatched(&(patched.clone() + " ")).is_none());
            let probe = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tools/lighthouse-probe/test-gesture-preview.mjs");
            let mut node = std::process::Command::new("node")
                .arg(probe)
                .arg(&js)
                .spawn()?;
            let deadline = Instant::now() + Duration::from_secs(25);
            let mut received = 0;
            loop {
                if inbox.poll() {
                    received += 1;
                }
                if let Some(status) = node.try_wait()? {
                    assert!(status.success());
                    break;
                }
                if Instant::now() > deadline {
                    let _ = node.kill();
                    return Err(io::ErrorKind::TimedOut.into());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(received, 1);
            assert_eq!(inbox.pending.unwrap().1["name"], "手势测试");
            drop(session);
            assert_eq!(fs::read(&js)?, before);
            fs::write(&js, &patched)?;
            recover(temp);
            assert_eq!(fs::read(&js)?, before);
            fs::write(&js, "unknown release")?;
            assert!(start(temp).is_err());
            assert_eq!(fs::read_to_string(&js)?, "unknown release");
            Ok(())
        })
    }
}
