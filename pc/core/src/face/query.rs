//! Read-only OSCQuery discovery for the local VRChat client. Run on a worker,
//! never on the tracking/OSC thread. No listener on VRChat's output port.

use super::parameters::Bindings;
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write},
    net::{Ipv4Addr, TcpStream},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone, Debug)]
pub(super) struct Avatar {
    /// OSC UDP port from HOST_INFO, distinct from the HTTP discovery port.
    pub port: u16,
    pub id: String,
    pub full: bool,
    pub parameters: Option<Arc<Bindings>>,
    pub eye_active: Option<bool>,
    pub face_active: Option<bool>,
}

pub(super) struct Discovery {
    folder: Option<PathBuf>,
    log: PathBuf,
    offset: u64,
    service: Option<u16>,
}

impl Default for Discovery {
    fn default() -> Self {
        Self {
            folder: std::env::var_os("USERPROFILE")
                .map(|home| PathBuf::from(home).join("AppData/LocalLow/VRChat/VRChat")),
            log: PathBuf::new(),
            offset: 0,
            service: None,
        }
    }
}

impl Discovery {
    pub(super) fn poll(&mut self) -> Option<Avatar> {
        let port = self.service_port()?;
        Client {
            port,
            deadline: Instant::now() + Duration::from_millis(700),
        }
        .avatar()
    }

    fn service_port(&mut self) -> Option<u16> {
        let (_, path) = fs::read_dir(self.folder.as_ref()?)
            .ok()?
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name();
                let name = name.to_str()?;
                if !name.starts_with("output_log")
                    || !name.ends_with(".txt")
                    || !entry.file_type().ok()?.is_file()
                {
                    return None;
                }
                Some((entry.metadata().ok()?.modified().ok()?, entry.path()))
            })
            .max()?;
        let mut file = File::open(&path).ok()?;
        let length = file.metadata().ok()?.len();
        if self.log != path || length < self.offset {
            self.log = path;
            self.offset = 0;
            self.service = None;
        }
        if self.offset == length {
            return self.service;
        }

        // Re-read a short tail for adverts split across writes or read buffers.
        // Process older log data once, with bounded memory and no log retention.
        let mut buf = vec![0; 64 * 1024];
        while self.offset < length {
            let from = self.offset.saturating_sub(256);
            file.seek(SeekFrom::Start(from)).ok()?;
            let n = (length - from).min(buf.len() as u64) as usize;
            file.read_exact(&mut buf[..n]).ok()?;
            for line in buf[..n].split_inclusive(|&byte| byte == b'\n') {
                if line.ends_with(b"\n")
                    && let Ok(line) = std::str::from_utf8(line)
                    && let Some(port) = advertisement(line)
                {
                    self.service = Some(port);
                }
            }
            self.offset = from + n as u64;
        }
        self.service
    }
}

fn advertisement(line: &str) -> Option<u16> {
    let (_, announcement) = line.split_once("Advertising Service VRChat-Client-")?;
    let (client, port) = announcement
        .trim_end()
        .split_once(" of type OSCQuery on ")?;
    if client.is_empty()
        || !client
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return None;
    }
    port.parse::<u16>().ok().filter(|&n| n != 0)
}

struct Client {
    port: u16,
    deadline: Instant,
}

const CHANGED: &str = "/avatar/change";
const MAX_RESPONSE: usize = 64 * 1024;

impl Client {
    fn avatar(&self) -> Option<Avatar> {
        let host = self.get("/?HOST_INFO").ok()?;
        let name = host.get("NAME")?.as_str()?;
        if !name.starts_with("VRChat-Client-") && name != "VRChat" {
            return None;
        }
        let port = u16::try_from(host.get("OSC_PORT")?.as_u64()?).ok()?;
        let id = self.value(CHANGED).ok()?.as_str()?.to_owned();
        if port == 0 || id.trim().is_empty() {
            return None;
        }
        let full = match self.value("/avatar/avatarfullfacetracking") {
            Ok(value) => value.as_bool()?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Err(_) => return None,
        };
        // An avatar can expose writable shape controls even when the native
        // face flag is false. Only discover controls for non-native avatars.
        let parameters = if full {
            None
        } else {
            self.get("/avatar/parameters")
                .ok()
                .as_ref()
                .and_then(Bindings::discover)
        };
        // These are read-only tracking activity indicators, not capabilities.
        // Custom OSC mappings may omit either one.
        let active = |path| self.value(path).ok()?.as_bool();
        let eye_active = active("/avatar/parameters/UserEyeTracking");
        let face_active = active("/avatar/parameters/UserFaceTracking");
        if self.value(CHANGED).ok()?.as_str()? != id {
            // Never route according to an avatar that unloaded during discovery.
            return None;
        }
        Some(Avatar {
            port,
            id,
            full,
            parameters,
            eye_active,
            face_active,
        })
    }

    fn value(&self, path: &str) -> io::Result<Value> {
        let node = self.get(path)?;
        if node["FULL_PATH"] != path || node["VALUE"].as_array().is_none_or(|v| v.len() != 1) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(node["VALUE"][0].clone())
    }

    fn get(&self, path: &str) -> io::Result<Value> {
        // Never use a host/IP from a log, redirect, HTTP proxy or the headset.
        let mut tcp = TcpStream::connect_timeout(
            &(Ipv4Addr::LOCALHOST, self.port).into(),
            remaining(self.deadline)?,
        )?;
        tcp.set_write_timeout(Some(remaining(self.deadline)?))?;
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
            self.port
        );
        tcp.write_all(request.as_bytes())?;
        let response = Response {
            tcp,
            deadline: self.deadline,
        };
        json_response(BufReader::new(response.take(MAX_RESPONSE as u64)))
    }
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    Ok(left.min(Duration::from_millis(250)))
}

struct Response {
    tcp: TcpStream,
    deadline: Instant,
}

impl Read for Response {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.tcp.set_read_timeout(Some(remaining(self.deadline)?))?;
        self.tcp.read(buffer)
    }
}

// Bound the parameter tree as well as the individual leaves before
// parsing headers, so malformed lengths cannot drive unbounded allocations.
fn json_response(mut input: impl BufRead) -> io::Result<Value> {
    let invalid = io::ErrorKind::InvalidData;
    let mut line = String::new();
    input.read_line(&mut line)?;
    let mut status = line.split_ascii_whitespace();
    if !matches!(status.next(), Some("HTTP/1.0" | "HTTP/1.1")) {
        return Err(invalid.into());
    }
    match status.next() {
        Some("200") => {}
        Some("404") => return Err(io::ErrorKind::NotFound.into()),
        _ => return Err(invalid.into()),
    }
    let mut length = None;
    let mut chunked = false;
    loop {
        line.clear();
        input.read_line(&mut line)?;
        if line == "\r\n" {
            break;
        }
        let (key, value) = line.split_once(':').ok_or(invalid)?;
        if key.eq_ignore_ascii_case("Content-Length") {
            length = Some(value.trim().parse::<usize>().map_err(|_| invalid)?);
        } else if key.eq_ignore_ascii_case("Transfer-Encoding") {
            if !value.trim().eq_ignore_ascii_case("chunked") {
                return Err(invalid.into());
            }
            chunked = true;
        }
    }
    let mut body = Vec::new();
    if chunked {
        loop {
            line.clear();
            input.read_line(&mut line)?;
            let hex = line.trim().split(';').next().ok_or(invalid)?;
            let size = usize::from_str_radix(hex, 16).map_err(|_| invalid)?;
            if size == 0 {
                break;
            }
            let pos = body.len();
            if size > MAX_RESPONSE - pos {
                return Err(invalid.into());
            }
            body.resize(pos + size, 0);
            input.read_exact(&mut body[pos..])?;
            let mut end = [0; 2];
            input.read_exact(&mut end)?;
            if end != *b"\r\n" {
                return Err(invalid.into());
            }
        }
    } else if let Some(n) = length {
        if n > MAX_RESPONSE {
            return Err(invalid.into());
        }
        body.resize(n, 0);
        input.read_exact(&mut body)?;
    } else {
        input.read_to_end(&mut body)?;
    }
    Ok(serde_json::from_slice(&body)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{net::TcpListener, thread};

    #[test]
    fn bounded_http_and_optional_endpoints() {
        let bytes =
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\ntr\r\n2\r\nue\r\n0\r\n\r\n";
        assert_eq!(json_response(bytes.as_slice()).unwrap(), true);
        for bad in [
            "HTTP/1.1 200 OK\r\nContent-Length: 999999999\r\n\r\ntrue",
            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\ntrue",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffff\r\n",
            "HTTP/1.1 302 Found\r\nLocation: http://example.invalid/\r\n\r\ntrue",
        ] {
            assert!(json_response(bad.as_bytes()).is_err());
        }
        let missing = b"HTTP/1.0 404 Not Found\r\n\r\n";
        assert_eq!(
            json_response(missing.as_slice()).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    // Each mock handles one complete discovery pass, on a private TCP port.
    fn serve(full: Option<bool>, change_to: &str) -> (u16, thread::JoinHandle<()>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut replies = vec![
            (
                "/?HOST_INFO",
                Some(json!({"NAME":"VRChat-Client-Mock","OSC_PORT":23456})),
            ),
            (CHANGED, Some(json!("test-avatar"))),
            ("/avatar/avatarfullfacetracking", full.map(Value::Bool)),
            ("/avatar/parameters/UserEyeTracking", Some(json!(false))),
            ("/avatar/parameters/UserFaceTracking", None),
            (CHANGED, Some(json!(change_to))),
        ];
        if full != Some(true) {
            replies.insert(3, ("/avatar/parameters", None));
        }
        let server = thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let deadline = Instant::now() + Duration::from_secs(3);
            for (path, data) in replies {
                let mut conn = loop {
                    assert!(Instant::now() < deadline, "Missing GET {path}");
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(1))
                        }
                        Err(e) => panic!("accept failed: {e}"),
                    }
                };
                // Winsock inherits the listener's nonblocking mode on accept.
                conn.set_nonblocking(false).unwrap();
                conn.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
                let mut lines = BufReader::new(&conn).lines();
                assert_eq!(
                    lines.next().unwrap().unwrap(),
                    format!("GET {path} HTTP/1.1")
                );
                for line in lines {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                if let Some(data) = data {
                    let node = if path == "/?HOST_INFO" {
                        data
                    } else {
                        json!({"FULL_PATH":path, "VALUE":[data]})
                    };
                    let body = node.to_string();
                    write!(
                        conn,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    )
                    .unwrap();
                } else {
                    conn.write_all(b"HTTP/1.1 404 Not Found\r\n\r\n").unwrap();
                }
            }
        });
        (port, server)
    }

    #[test]
    fn log_and_client_restart_avatar_change_and_legacy() -> io::Result<()> {
        let folder = std::env::temp_dir().join(format!("psvrp-oscquery-{}", std::process::id()));
        fs::create_dir(&folder)?;
        let log = folder.join("output_log_test.txt");
        let mut finder = Discovery {
            folder: Some(folder.clone()),
            ..Discovery::default()
        };
        const ANNOUNCEMENT: &str =
            "Debug - Advertising Service VRChat-Client-Mock of type OSCQuery on ";
        let (port, server) = serve(Some(true), "test-avatar");
        let mut file = File::create(&log)?;
        writeln!(file, "{}", ".".repeat(65505))?;
        write!(file, "{ANNOUNCEMENT}{port}")?;
        assert!(finder.poll().is_none()); // partial advertisement, even across buffers
        writeln!(
            file,
            "\r\nDebug - Advertising Service VRChat-Client-Mock of type OSC on 9000"
        )?;
        let avatar = finder.poll().unwrap();
        server.join().unwrap();
        assert_eq!(avatar.port, 23456);
        assert_eq!(avatar.id, "test-avatar");
        assert!(avatar.full);
        assert_eq!(avatar.eye_active, Some(false));
        assert_eq!(avatar.face_active, None);

        // Re-advertise on a different port. Avatar changed mid-query.
        let (port, server) = serve(Some(true), "other-avatar");
        writeln!(file, "{ANNOUNCEMENT}{port}")?;
        assert!(finder.poll().is_none());
        server.join().unwrap();
        drop(file);

        // Truncated log after a restart and an older client with no full flag.
        let (port, server) = serve(None, "test-avatar");
        fs::write(&log, format!("{ANNOUNCEMENT}{port}\n"))?;
        assert!(!finder.poll().unwrap().full);
        server.join().unwrap();
        fs::remove_file(log)?;
        assert!(finder.poll().is_none());
        fs::remove_dir(folder)
    }
}
