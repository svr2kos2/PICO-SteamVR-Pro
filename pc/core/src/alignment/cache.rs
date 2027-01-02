//! Read-only projection of the last confirmed headset catalog. This file
//! deliberately has no Key, room fingerprint or Profile to apply or upload.
use super::*;
use crate::settings;

#[derive(Serialize, Deserialize, PartialEq)]
pub(super) struct Preview {
    name: String,
    details: rooms::Details,
}

pub(super) fn summarize(entries: &[catalog::Entry]) -> Vec<Preview> {
    entries
        .iter()
        .map(|e| Preview {
            name: e.name().to_owned(),
            details: e.details(),
        })
        .collect()
}

#[derive(Default)]
pub(super) struct Cache {
    path: Option<PathBuf>,
    rows: Mutex<Vec<Preview>>,
}
impl Cache {
    pub fn open(path: PathBuf) -> Self {
        let rows = fs::metadata(&path)
            .ok()
            .filter(|m| m.len() <= 32 * 1024 * 1024)
            .and_then(|_| fs::read(&path).ok())
            .and_then(|b| serde_json::from_slice::<Vec<Preview>>(&b).ok())
            .filter(|rows| {
                rows.len() <= 128
                    && rows.iter().all(|r| {
                        let d = &r.details;
                        r.name.chars().count() <= 64
                            && d.target.len() == 32
                            && d.target.bytes().all(|c| c.is_ascii_hexdigit())
                            && d.anchor.len() == 36
                            && d.anchor.is_ascii()
                            && matches!(
                                d.format.as_deref(),
                                None | Some("note_v1" | "calibration_v2")
                            )
                            && d.stations.len() <= 128
                    })
            })
            .unwrap_or_default();
        Self {
            path: Some(path),
            rows: Mutex::new(rows),
        }
    }

    pub fn replace(&self, next: Vec<Preview>) {
        if *self.rows.lock().unwrap() == next {
            return;
        }
        if let Some(path) = &self.path
            && let Err(err) = settings::persist(&next, path)
        {
            eprintln!("Could not save read-only anchor preview: {err}");
        }
        *self.rows.lock().unwrap() = next;
    }

    pub fn show(&self, s: &mut Status, target: Option<&str>) {
        let rows = self.rows.lock().unwrap();
        s.cached = !rows.is_empty();
        for row in rows.iter() {
            let d = &row.details;
            let saved = d.center_m.is_some();
            s.saved += usize::from(saved);
            s.anchors.push(Anchor {
                target: d.target.clone(),
                anchor: format!("{}…{}", &d.anchor[..8], &d.anchor[32..]),
                name: row.name.clone(),
                saved,
                stations: d.stations.len(),
                live_stations: d
                    .stations
                    .iter()
                    .filter(|b| b.anchor_from_station.is_some())
                    .count(),
                ..Default::default()
            });
            if target == Some(&d.target) {
                s.details = Some(d.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{entry, file, snapshot};
    use super::*;

    #[test]
    fn while_waiting_for_reconnect_only_station_status_remains_live() {
        let c = Arc::new(Control::default());
        let session = c.start(None, Policy::Live(true), false, true);
        let r = snapshot(1);
        let key = r.visible[0].0;
        catalog::install_for_test(&c, &r, entry(key));
        c.report(r);
        let mut state = c.state.lock().unwrap();
        state.status.station_status_known = true;
        state.status.online_stations = 1;
        state.status.can_add = true;
        state.status.applied = true;
        drop(state);
        session.disconnect();
        let status = c.snapshot(true, Some(&key.target())).unwrap();
        assert!(status.cached && !status.catalog_ready && !status.applied && !status.can_add);
        assert!(status.station_status_known && status.online_stations == 1);
        assert!(!status.anchors[0].visible && !status.anchors[0].can_delete);
        assert!(
            c.action(Action::Rename, Some(&key.target()), Some("reject"))
                .is_err()
        );
        drop(session);
        let status = c.status(true);
        assert!(status.cached && !status.station_status_known);
    }

    #[test]
    fn restart_restores_details_without_permitting_actions_or_alignment() {
        let path = file("preview");
        let r = snapshot(2);
        let key = r.visible[0].0;
        let mut p = entry(key);
        p.name = "书房".into();
        {
            let c = Arc::new(Control::new(path.clone()));
            let _session = c.start(None, Policy::Live(true), false, true);
            catalog::install_for_test(&c, &r, p);
            c.report(r.clone());
            assert!(!c.status(true).cached);
            c.action(Action::Rename, Some(&key.target()), Some("未确认"))
                .unwrap();
        }
        let c = Arc::new(Control::new(path.clone()));
        let s = c.snapshot(true, Some(&key.target())).unwrap();
        assert!(s.cached && !s.catalog_ready && !s.applied && !s.can_add);
        assert_eq!(s.anchors.len(), 2);
        assert_eq!(s.anchors[0].name, "书房");
        assert!(
            s.anchors
                .iter()
                .all(|a| !a.visible && !a.selected && !a.can_update && !a.can_delete)
        );
        assert_eq!(s.details.unwrap().stations.len(), 1);
        assert!(
            c.action(Action::Rename, Some(&key.target()), Some("拒绝"))
                .is_err()
        );
        let session = c.start(None, Policy::Live(true), false, true);
        assert!(c.status(true).cached);
        assert!(c.state.lock().unwrap().catalog.find(key).is_none());
        assert!(c.take_request().is_none());
        let mut empty = r.headset.to_vec();
        empty.extend(0u32.to_be_bytes());
        c.inventory(Inventory::read(&mut &empty[..]).unwrap());
        assert!(!c.status(true).cached && c.status(true).anchors.is_empty());
        drop(session);
        assert!(Control::new(path.clone()).status(true).anchors.is_empty());
        fs::remove_file(path).unwrap();
    }
}
