//! Direct OSC for avatars exposing v2 expression parameters. Discover only
//! writable, known expression names. Menu switches and tracking toggles belong
//! to the avatar and are never part of the output.
use super::{osc, shapes};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io,
    net::{Ipv4Addr, UdpSocket},
    sync::Arc,
    time::{Duration, Instant},
};

const ROOT: &str = "/avatar/parameters";
const BUNDLE: &[u8; 16] = b"#bundle\0\0\0\0\0\0\0\0\x01";
const LIMIT: usize = 1400;

#[derive(Debug, PartialEq, Eq)]
enum Encoding {
    Float,
    Negative,
    Bit { bit: u32, scale: u32, signed: bool },
}

#[derive(Debug, PartialEq, Eq)]
struct Binding {
    channel: String,
    message: Vec<u8>,
    encoding: Encoding,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Bindings {
    entries: Vec<Binding>,
    pub gaze: bool,
    pub lids: bool,
}

impl Bindings {
    pub fn discover(root: &Value) -> Option<Arc<Self>> {
        let mut entries = Vec::new();
        visit(root, ROOT, 0, &mut entries);
        if entries.is_empty() {
            return None;
        }
        let has = |key: &str| entries.iter().any(|b| b.channel == key);
        Some(Arc::new(Self {
            gaze: has("EyeLeftX") || has("EyeRightX") || has("EyeY"),
            lids: has("EyeLidLeft") || has("EyeLidRight"),
            entries,
        }))
    }

    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.entries.len()
    }
}

// Resolve paths from the tree, not from arbitrary strings supplied by a leaf.
// Support namespaces such as /avatar/parameters/VRCFT/v2/ as well as /v2/.
fn visit(node: &Value, path: &str, depth: usize, entries: &mut Vec<Binding>) {
    if depth > 6 || path.len() > 192 || node["FULL_PATH"] != path {
        return;
    }
    let Some(children) = node["CONTENTS"].as_object() else {
        return;
    };
    if !path.ends_with("/v2") {
        for (name, child) in children {
            if child.get("CONTENTS").is_some()
                && !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            {
                visit(child, &format!("{path}/{name}"), depth + 1, entries);
            }
        }
        return;
    }
    let mut writable = BTreeMap::new();
    for (name, child) in children {
        if name.len() > 64
            || child["FULL_PATH"] != format!("{path}/{name}")
            || !matches!(child["ACCESS"].as_u64(), Some(2 | 3))
        {
            continue;
        }
        match child["TYPE"].as_str() {
            Some("T" | "F") => writable.insert(name.as_str(), true),
            Some("f") => writable.insert(name.as_str(), false),
            _ => continue,
        };
    }
    for (&name, &boolean) in &writable {
        let key = if boolean {
            name.strip_suffix('1').unwrap_or("")
        } else {
            name
        };
        if shapes::channel(key, &[0; 102]).is_none() {
            continue;
        }
        let add = |entries: &mut Vec<Binding>, suffix: &str, encoding| {
            entries.push(Binding {
                channel: key.to_owned(),
                message: osc::parameter(&format!("{path}/{key}{suffix}"), boolean),
                encoding,
            });
        };
        if !boolean {
            add(entries, "", Encoding::Float);
            continue;
        }
        let has = |suffix: &str| writable.get(format!("{key}{suffix}").as_str()) == Some(&true);
        let signed = has("Negative");
        if signed {
            add(entries, "Negative", Encoding::Negative);
        }
        let mut scale = 1;
        while scale < (1 << 24) && has(&scale.to_string()) {
            scale *= 2;
        }
        let mut bit = 1;
        while bit < scale {
            add(
                entries,
                &bit.to_string(),
                Encoding::Bit { bit, scale, signed },
            );
            bit *= 2;
        }
    }
}

impl Binding {
    fn value(&self, blob: &[u8; 102]) -> u32 {
        let v = shapes::channel(&self.channel, blob)
            .unwrap_or(0.)
            .clamp(-1., 1.);
        match self.encoding {
            Encoding::Float => v.to_bits(),
            Encoding::Negative => u32::from(v < 0.),
            Encoding::Bit { bit, scale, signed } => {
                let magnitude = if signed { v.abs() } else { v.max(0.) };
                u32::from(magnitude > 0.99999 || (magnitude * scale as f32) as u32 & bit != 0)
            }
        }
    }
}

// Send changes at the tracking cadence and refresh every second in case a
// packet was lost. Keep OSC messages whole when splitting immediate bundles.
#[derive(Default)]
pub(super) struct Updates {
    refresh: Option<Instant>,
    previous: Vec<u32>,
    packet: Vec<u8>,
}

impl Updates {
    pub fn send(
        &mut self,
        socket: &UdpSocket,
        port: u16,
        bindings: &Bindings,
        blob: &[u8; 102],
    ) -> io::Result<()> {
        let now = Instant::now();
        let force =
            self.previous.len() != bindings.entries.len() || self.refresh.is_none_or(|t| now >= t);
        self.previous.resize(bindings.entries.len(), 0);
        self.packet.clear();
        self.packet.extend_from_slice(BUNDLE);
        let flush = |packet: &mut Vec<u8>| -> io::Result<()> {
            if packet.len() > BUNDLE.len() {
                socket.send_to(packet, (Ipv4Addr::LOCALHOST, port))?;
                packet.truncate(BUNDLE.len());
            }
            Ok(())
        };
        for (last, entry) in self.previous.iter_mut().zip(&bindings.entries) {
            let value = entry.value(blob);
            if !force && *last == value {
                continue;
            }
            *last = value;
            let float = entry.encoding == Encoding::Float;
            let len = entry.message.len() + if float { 4 } else { 0 };
            if self.packet.len() + 4 + len > LIMIT {
                flush(&mut self.packet)?;
            }
            self.packet.extend_from_slice(&(len as u32).to_be_bytes());
            self.packet.extend_from_slice(&entry.message);
            if float {
                self.packet.extend_from_slice(&value.to_be_bytes());
            } else if value != 0 {
                let tag = self.packet.len() - 3;
                self.packet[tag] = b'T';
            }
        }
        flush(&mut self.packet)?;
        if force {
            self.refresh = Some(now + Duration::from_secs(1));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
