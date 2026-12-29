//! Session-local view of the headset's catalog. Only an acknowledged
//! revision can enter selection.
use super::*;
use std::io::Read;

const MAX_RECORDS: usize = 128;
const MAX_PAYLOAD: usize = 32768;

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Metadata {
    CalibrationV1 {
        profile: Box<rooms::LegacyProfile>,
        // Derive station poses once on the PC, without rewriting the headset
        // payload or changing its revision on read or rename.
        #[serde(skip)]
        derived: std::sync::OnceLock<Profile>,
    },
    CalibrationV2 {
        profile: Box<Profile>,
    },
    NoteV1 {
        name: String,
    },
}
impl Metadata {
    pub fn calibration(profile: Profile) -> Self {
        Self::CalibrationV2 {
            profile: Box::new(profile),
        }
    }
    pub fn blank() -> Self {
        Self::NoteV1 {
            name: String::new(),
        }
    }
    fn profile(&self) -> Option<&Profile> {
        match self {
            Self::CalibrationV1 {
                profile: p,
                derived,
            } => Some(derived.get_or_init(|| {
                Profile::capture(
                    p.key,
                    p.name.clone(),
                    rooms::CREATION_CENTER,
                    &p.space,
                    p.anchor_from_lighthouse,
                )
            })),
            Self::CalibrationV2 { profile } => Some(profile),
            Self::NoteV1 { .. } => None,
        }
    }
    fn valid(&self, key: Key) -> bool {
        let name = match self {
            Self::CalibrationV2 { profile: p } => {
                if p.key != key || !p.valid() {
                    return false;
                }
                &p.name
            }
            Self::CalibrationV1 { profile: p, .. } => {
                if p.key != key || !p.space.valid() || !p.anchor_from_lighthouse.valid() {
                    return false;
                }
                &p.name
            }
            Self::NoteV1 { name } => name,
        };
        name.chars().count() <= 64 && !name.chars().any(char::is_control)
    }
    pub fn renamed(&self, value: &str) -> Result<Self, String> {
        let clean = value.trim();
        if clean.is_empty() || clean.chars().count() > 64 || value.chars().any(char::is_control) {
            return Err("请输入 1 至 64 个字符的备注。".into());
        }
        let mut next = self.clone();
        match &mut next {
            Self::CalibrationV1 { profile, derived } => {
                profile.name = clean.into();
                derived.take();
            }
            Self::CalibrationV2 { profile } => profile.name = clean.into(),
            Self::NoteV1 { name } => *name = clean.into(),
        }
        Ok(next)
    }
    fn encode(&self) -> io::Result<Vec<u8>> {
        if matches!(self,Self::NoteV1{name} if name.is_empty()) {
            Ok(vec![])
        } else {
            Ok(serde_json::to_vec(self)?)
        }
    }
}

pub(super) struct Entry {
    pub key: Key,
    revision: u32,
    pub data: Metadata,
}
impl Entry {
    pub fn details(&self) -> rooms::Details {
        match &self.data {
            Metadata::CalibrationV1 { profile, .. } => rooms::Details::new(
                self.key,
                Some(profile),
                self.revision,
                Some("calibration_v1"),
            ),
            Metadata::CalibrationV2 { profile } => {
                rooms::Details::from_profile(profile, self.revision)
            }
            Metadata::NoteV1 { name } => rooms::Details::new(
                self.key,
                None,
                self.revision,
                (!name.is_empty()).then_some("note_v1"),
            ),
        }
    }
    pub fn station_count(&self) -> usize {
        match &self.data {
            Metadata::CalibrationV1 { profile, .. } => profile.space.count(),
            Metadata::CalibrationV2 { profile } => profile.stations.len(),
            Metadata::NoteV1 { .. } => 0,
        }
    }
    pub fn name(&self) -> &str {
        match &self.data {
            Metadata::CalibrationV1 { profile, .. } => &profile.name,
            Metadata::CalibrationV2 { profile } => &profile.name,
            Metadata::NoteV1 { name } => name,
        }
    }
    pub fn profile(&self) -> Option<&Profile> {
        self.data.profile()
    }
}

fn word(r: &mut impl Read) -> io::Result<u32> {
    let mut b = [0; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_be_bytes(b))
}
pub(crate) struct Inventory {
    headset: [u8; 16],
    entries: Vec<Entry>,
    valid: bool,
}
impl Inventory {
    pub fn read(r: &mut impl Read) -> io::Result<Self> {
        let mut headset = [0; 16];
        r.read_exact(&mut headset)?;
        let n = word(r)? as usize;
        if n > MAX_RECORDS {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut entries: Vec<Entry> = Vec::with_capacity(n);
        let mut valid = headset != [0; 16];
        for _ in 0..n {
            let mut anchor = [0; 16];
            r.read_exact(&mut anchor)?;
            let key = Key { headset, anchor };
            let revision = word(r)?;
            let len = word(r)? as usize;
            if len > MAX_PAYLOAD {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let mut bytes = vec![0; len];
            r.read_exact(&mut bytes)?;
            let data = if bytes.is_empty() {
                Metadata::blank()
            } else if let Ok(data) = serde_json::from_slice::<Metadata>(&bytes) {
                valid &= revision > 0 && data.valid(key);
                data
            } else {
                valid = false;
                Metadata::blank()
            };
            valid &= anchor != [0; 16] && !entries.iter().any(|e| e.key == key);
            entries.push(Entry {
                key,
                revision,
                data,
            });
        }
        Ok(Self {
            headset,
            entries,
            valid,
        })
    }
}

pub(crate) struct Ack {
    id: u32,
    status: u32,
    revision: u32,
}
impl Ack {
    pub fn read(r: &mut impl Read) -> io::Result<Self> {
        Ok(Self {
            id: word(r)?,
            status: word(r)?,
            revision: word(r)?,
        })
    }
}
struct Write {
    id: u32,
    key: Key,
    data: Metadata,
    packet: Option<Vec<u8>>,
    deadline: Instant,
}
#[derive(Default)]
pub(super) struct Catalog {
    pub entries: Vec<Entry>,
    headset: Option<[u8; 16]>,
    started: Option<Instant>,
    pending: Option<Write>,
    changed: bool,
    error: Option<&'static str>,
}
impl Catalog {
    pub fn start(&mut self) {
        self.started = Some(Instant::now());
    }
    pub fn find(&self, key: Key) -> Option<&Profile> {
        self.entry(key)?.profile()
    }
    pub fn entry(&self, key: Key) -> Option<&Entry> {
        self.entries.iter().find(|e| e.key == key)
    }
    pub fn ready(&self) -> bool {
        self.headset.is_some() && self.error.is_none() && self.pending.is_none()
    }
    pub fn downloaded(&self) -> bool {
        self.headset.is_some()
    }
    pub fn writing(&self) -> bool {
        self.pending.is_some()
    }
    pub fn accepts(&self) -> bool {
        self.started.is_none()
            || self.headset.is_some()
                && self.error.is_none()
                && self
                    .pending
                    .as_ref()
                    .is_none_or(|w| !matches!(&w.data,Metadata::NoteV1{name} if name.is_empty()))
    }
    pub fn remove(&mut self, key: Key) {
        self.entries.retain(|e| e.key != key);
        self.changed = true;
    }
    pub fn observe(&mut self, r: &Report) -> bool {
        if self.started.is_none() {
            return true;
        }
        if self.headset != Some(r.headset) {
            return false;
        }
        if r.result == 2 {
            let key = Key {
                headset: r.headset,
                anchor: r.created,
            };
            if self.entry(key).is_none() && self.entries.len() < MAX_RECORDS {
                self.changed = true;
                self.entries.push(Entry {
                    key,
                    revision: 0,
                    data: Metadata::blank(),
                });
            }
        }
        r.visible.iter().all(|(key, _)| self.entry(*key).is_some())
    }
    pub fn annotate(&self, s: &mut Status) {
        let Some(start) = self.started else {
            return;
        };
        s.catalog_ready = self.ready();
        if let Some(e) = self.error {
            s.set("error", e);
        } else if self.headset.is_none() && !s.applied && s.phase != "manual" {
            if start.elapsed() < Duration::from_secs(6) {
                s.set("syncing", "正在从头显读取空间锚点。");
            } else {
                s.set("waiting", "尚未收到锚点列表，请检查头显空间数据权限。");
            }
        } else if self.pending.is_some() {
            s.set("syncing", "正在将变更保存到头显。");
        }
        if !s.catalog_ready {
            s.can_add = false;
            s.can_pause = false;
            s.can_resume = false;
            s.can_cancel = false;
        }
    }
    fn install(&mut self, inventory: Inventory) {
        if !inventory.valid || self.headset.is_some() || self.started.is_none() {
            self.error = Some("头显锚点档案无效或重复，未应用校准。请检查两端版本后重新连接。");
            return;
        }
        self.headset = Some(inventory.headset);
        self.entries = inventory.entries;
        self.changed = true;
    }
    pub fn queue(&mut self, key: Key, data: Metadata) -> Result<(), String> {
        let Some(e) = self.entry(key).filter(|_| self.ready()) else {
            return Err("锚点已变化，请等待头显同步。".into());
        };
        let payload = data.encode().map_err(|_| "锚点无法编码。")?;
        if payload.len() > MAX_PAYLOAD || !data.valid(key) || e.revision == u32::MAX {
            return Err("锚点档案无效或超过容量。".into());
        }
        let id = request_id();
        let mut packet = Vec::with_capacity(32 + payload.len());
        packet.extend(b"XAW1");
        packet.extend(id.to_be_bytes());
        packet.extend(key.anchor);
        packet.extend(e.revision.to_be_bytes());
        packet.extend((payload.len() as u32).to_be_bytes());
        packet.extend(payload);
        self.pending = Some(Write {
            id,
            key,
            data,
            packet: Some(packet),
            deadline: Instant::now() + Duration::from_secs(12),
        });
        Ok(())
    }
    pub fn take_packet(&mut self) -> Option<Vec<u8>> {
        self.pending.as_mut()?.packet.take()
    }
    fn ack(&mut self, ack: Ack) {
        let Some(w) = self.pending.as_ref() else {
            return;
        };
        if ack.id != w.id || w.packet.is_some() {
            return;
        }
        let w = self.pending.take().unwrap();
        let slot = self.entries.iter_mut().find(|e| e.key == w.key);
        if ack.status == 1
            && let Some(e) = slot
            && e.revision.checked_add(1) == Some(ack.revision)
        {
            e.revision = ack.revision;
            e.data = w.data;
            self.changed = true;
        } else {
            self.error = Some(if ack.status == 2 {
                "头显中的锚点已更新，请重新连接下载最新档案。"
            } else {
                "头显未确认保存，请检查空间权限和存储后重连。"
            });
        }
    }
}

impl Control {
    pub fn inventory(&self, inventory: Inventory) {
        let mut s = self.state.lock().unwrap();
        if s.disconnected || !s.sync.expects_catalog() {
            return;
        }
        s.catalog.install(inventory);
        if s.catalog.error.is_some() {
            s.invalidate_anchors();
        }
    }
    pub fn ack(&self, ack: Ack) {
        let mut s = self.state.lock().unwrap();
        s.catalog.ack(ack);
        if s.catalog.error.is_some() {
            s.invalidate_anchors();
        }
    }
    pub(super) fn poll_catalog(&self) {
        let mut s = self.state.lock().unwrap();
        if s.catalog
            .pending
            .as_ref()
            .is_some_and(|w| Instant::now() >= w.deadline)
        {
            s.catalog.pending = None;
            s.catalog.error = Some("等待头显保存超时，请重新连接核对档案。");
            s.invalidate_anchors();
        }
        // Called by the recovery worker or after it has been joined. No disk
        // IO on the transport thread, and pending edits never enter the cache.
        if std::mem::take(&mut s.catalog.changed) {
            let records = cache::summarize(&s.catalog.entries);
            drop(s);
            self.cache.replace(records);
        }
    }
}
#[cfg(test)]
pub(super) fn install_for_test(c: &Control, r: &Report, p: Profile) {
    c.state.lock().unwrap().catalog.start();
    let entries = r
        .visible
        .iter()
        .map(|&(key, _)| Entry {
            key,
            revision: u32::from(key == p.key),
            data: if key == p.key {
                Metadata::calibration(p.clone())
            } else {
                Metadata::blank()
            },
        })
        .collect();
    c.inventory(Inventory {
        headset: r.headset,
        entries,
        valid: true,
    });
}
#[cfg(test)]
mod tests {
    use super::super::tests::{entry, snapshot};
    use super::*;
    fn inventory(key: Key, revision: u32, bytes: &[u8]) -> Inventory {
        let mut b = key.headset.to_vec();
        b.extend(1u32.to_be_bytes());
        b.extend(key.anchor);
        b.extend(revision.to_be_bytes());
        b.extend((bytes.len() as u32).to_be_bytes());
        b.extend(bytes);
        Inventory::read(&mut &b[..]).unwrap()
    }
    fn request(c: &Control, key: Key, expected: u32) -> (u32, Vec<u8>) {
        let packet = c.take_request().unwrap();
        assert!(c.take_request().is_none());
        assert_eq!(&packet[..4], b"XAW1");
        let id = word(&mut &packet[4..]).unwrap();
        assert_ne!(id, 0);
        assert_eq!(packet[8..24], key.anchor);
        assert_eq!(word(&mut &packet[24..]).unwrap(), expected);
        assert_eq!(
            word(&mut &packet[28..]).unwrap() as usize,
            packet.len() - 32
        );
        (id, packet[32..].to_vec())
    }
    fn success(id: u32, revision: u32) -> Ack {
        let b = [id, 1, revision].map(u32::to_be_bytes).concat();
        Ack::read(&mut &b[..]).unwrap()
    }
    #[test]
    fn save_after_ack_then_reconnect_on_fresh_pc_without_pose() {
        let key = snapshot(1).visible[0].0;
        let mut p = entry(key);
        p.name = "客厅".into();
        p.stations.values_mut().next().unwrap().0[3] = -1.9036402645913624;
        let c = Arc::new(Control::default());
        let session = c.start(None, Policy::Fixed, false, true);
        assert!(c.status(true).anchors.is_empty());
        c.inventory(inventory(key, 0, &[]));
        assert!(c.status(true).catalog_ready && c.take_request().is_none());
        c.state
            .lock()
            .unwrap()
            .catalog
            .queue(key, Metadata::calibration(p.clone()))
            .unwrap();
        let (id, bytes) = request(&c, key, 0);
        c.ack(success(id + 1, 1));
        assert_eq!(c.status(true).saved, 0);
        c.ack(success(id, 1));
        assert_eq!(c.status(true).saved, 1);
        drop(session);
        assert!(c.status(true).cached);
        assert_eq!(c.status(true).saved, 1);
        let pc = Control::default();
        pc.state.lock().unwrap().catalog.start();
        pc.inventory(inventory(key, 1, &bytes));
        let status = pc.status(true);
        assert!(status.catalog_ready && !status.anchors[0].visible);
        assert_eq!(status.anchors[0].name, "客厅");
        assert!(status.details.is_none());
        assert_eq!(pc.state.lock().unwrap().catalog.find(key), Some(&p));
        let v = serde_json::to_value(pc.snapshot(true, Some(&key.target())).unwrap()).unwrap();
        assert_eq!(v["details"]["format"], "calibration_v2");
        assert!(v["details"]["anchor_from_lighthouse"].is_null());
        let data: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let profile = data["profile"].as_object().unwrap();
        assert_eq!(profile.len(), 4);
        assert!(profile.contains_key("center_m") && profile.contains_key("stations"));
        assert!(!profile.contains_key("space") && !profile.contains_key("anchor_from_lighthouse"));
        assert_eq!(v["details"]["revision"], 1);
        assert_eq!(v["details"]["stations"][0]["serial"], "LHB-00000ABC");
        assert_eq!(
            v["details"]["stations"][0]["anchor_from_station"][3],
            p.stations.values().next().unwrap().0[3]
        );
        assert!(pc.snapshot(false, Some(&key.target())).is_err());
    }
    #[test]
    fn old_payload_derives_only_reported_stations_without_automatic_writeback() {
        let key = snapshot(1).visible[0].0;
        let mut space = Space::from_driver(37, [4; 32], &[]).unwrap();
        let transform = Rigid::pose([1.8, 0.1, 0., 0.2, -0.4, 0.8, 0.4]).unwrap();
        space.reported.insert(rooms::serial(1), rooms::ID);
        space.database.insert(rooms::serial(2), rooms::ID);
        let payload = serde_json::to_vec(&serde_json::json!({"kind":"calibration_v1","profile": {
            "key":key,"name":"旧房间","space":space,"anchor_from_lighthouse":transform
        }}))
        .unwrap();
        let mut catalog = Catalog::default();
        catalog.start();
        catalog.install(inventory(key, 1, &payload));
        assert!(catalog.ready() && catalog.take_packet().is_none());
        let p = catalog.find(key).unwrap();
        assert_eq!(p.stations.len(), 1);
        assert_eq!(p.stations[&rooms::serial(1)], transform);
        assert_eq!(p.center_m, rooms::CREATION_CENTER);
        let restored = fit::solve(rooms::ID, p.center_m, &p.stations, &space.reported).unwrap();
        assert!(restored.delta.close(transform));
        assert!(restored.warning.is_some());
        let raw = &catalog.entry(key).unwrap().data;
        let renamed = raw.renamed("新备注").unwrap();
        assert_eq!(renamed.profile().unwrap().name, "新备注");
        let rewritten: serde_json::Value =
            serde_json::from_slice(&renamed.encode().unwrap()).unwrap();
        assert_eq!(rewritten["kind"], "calibration_v1");
        assert_eq!(
            rewritten["profile"]["space"],
            serde_json::to_value(&space).unwrap()
        );
    }

    #[test]
    fn unbinding_preserves_revision_and_supports_notes() {
        let key = snapshot(1).visible[0].0;
        let c = Control::default();
        c.state.lock().unwrap().catalog.start();
        c.inventory(inventory(
            key,
            1,
            &Metadata::calibration(entry(key)).encode().unwrap(),
        ));
        let rename = || c.action(Action::Rename, Some(&key.target()), Some("  客厅 "));
        rename().unwrap();
        let (id, bytes) = request(&c, key, 1);
        assert!(
            serde_json::from_slice::<Metadata>(&bytes)
                .unwrap()
                .profile()
                .is_some()
        );
        assert_eq!(c.status(true).anchors[0].name, "");
        c.ack(success(id, 2));
        assert_eq!(c.status(true).anchors[0].name, "客厅");
        c.action(Action::Forget, Some(&key.target()), None).unwrap();
        let (id, bytes) = request(&c, key, 2);
        assert!(bytes.is_empty());
        assert_eq!(c.status(true).saved, 1);
        c.ack(success(id, 3));
        assert_eq!(c.status(true).saved, 0);
        let mut next = Catalog::default();
        next.start();
        next.install(inventory(key, 3, &bytes));
        assert!(next.ready() && next.find(key).is_none() && next.take_packet().is_none());
        rename().unwrap();
        let (id, _) = request(&c, key, 3);
        c.ack(success(id, 4));
        let row = &c.status(true).anchors[0];
        assert_eq!(row.name, "客厅");
        assert!(!row.saved);
        let v = serde_json::to_value(c.snapshot(true, Some(&key.target())).unwrap()).unwrap();
        assert_eq!(v["details"]["format"], "note_v1");
        assert_eq!(v["details"]["revision"], 4);
    }
    #[test]
    fn conflict_wrong_revision_or_timeout_does_not_commit() {
        let r = snapshot(1);
        let key = r.visible[0].0;
        for outcome in 0..3 {
            let c = Control::default();
            install_for_test(&c, &r, entry(key));
            c.report(r.clone());
            c.action(Action::Rename, Some(&key.target()), Some("实验"))
                .unwrap();
            let (id, _) = request(&c, key, 1);
            match outcome {
                0 => c.ack(Ack {
                    id,
                    status: 2,
                    revision: 2,
                }),
                1 => c.ack(success(id, 3)),
                _ => {
                    c.state
                        .lock()
                        .unwrap()
                        .catalog
                        .pending
                        .as_mut()
                        .unwrap()
                        .deadline = Instant::now();
                    c.poll_catalog();
                }
            }
            c.ack(success(id, 2));
            let status = c.status(true);
            assert!(!status.catalog_ready);
            assert_eq!(status.phase, "error");
            assert_eq!(status.anchors[0].name, "");
        }
    }
    #[test]
    fn reject_wrong_identity_unknown_payload_bad_matrix_and_large_catalog() {
        let r = snapshot(2);
        let key = r.visible[0].0;
        let mut p = entry(key);
        let bytes = Metadata::calibration(p.clone()).encode().unwrap();
        assert!(!inventory(r.visible[1].0, 1, &bytes).valid);
        assert!(!inventory(key, 0, &bytes).valid);
        assert!(!inventory(key, 1, br#"{"kind":"unknown"}"#).valid);
        p.stations.values_mut().next().unwrap().0[0] = 2.0;
        assert!(!inventory(key, 1, &Metadata::calibration(p).encode().unwrap()).valid);
        let mut buf = key.headset.to_vec();
        buf.extend((MAX_RECORDS as u32 + 1).to_be_bytes());
        assert!(Inventory::read(&mut &buf[..]).is_err());
    }
}
