//! A database row or OpenHouse map entry is never a live SteamVR connection,
//! and cannot make a pose valid for recovery.
use super::*;
use std::collections::BTreeSet;

#[derive(Debug, Deserialize)]
pub(super) struct Device {
    serial: String,
    connected: bool,
    valid: bool,
    standing: Option<Rigid>,
}
#[derive(Debug, Deserialize)]
pub(super) struct Base {
    serial: String,
    origin: bool,
    uncertainty_mm: Option<f64>,
}

#[derive(Clone, Serialize)]
pub(super) struct DisplayStation {
    pub serial: String,
    pub connected: Option<bool>,
    valid: Option<bool>,
    database_variance: Option<f64>,
    openhouse_uncertainty_mm: Option<f64>,
    origin: bool,
    database: Option<Rigid>,
    reported: Option<Rigid>,
    standing: Option<Rigid>,
}

// OpenHouse uses the same file name as Valve. Check the markers used by its
// installer once per server session, even if the room publisher is not up yet.
pub(crate) fn is_openhouse(dll: &[u8]) -> bool {
    [b"openhouse-version:".as_slice(), b"liblh session started"]
        .iter()
        .any(|marker| dll.windows(marker.len()).any(|w| w == *marker))
}

impl Reply {
    // Only names and the origin flag come from OpenHouse's room publisher.
    // In particular, "placed" bases in the room map may be powered off.
    pub(super) fn private_room(&self, driver: [u8; 32]) -> io::Result<Space> {
        let mut space = Space::from_driver(self.universe, driver, &self.live_stations())?;
        space.openhouse = true;
        for b in &self.openhouse_bases {
            let id = rooms::station_id(&b.serial);
            let Some(serial) = id
                .strip_prefix("LHB-")
                .and_then(|s| u32::from_str_radix(s, 16).ok())
            else {
                continue;
            };
            if b.origin {
                if space.origin != 0 {
                    return Err(io::Error::other("OpenHouse 房间有多个原点"));
                }
                space.origin = u64::from(serial);
            }
            space.room_stations.insert(id, None);
        }
        Ok(space)
    }

    // Only accept upstream poses confirmed by this same enumeration. In
    // particular, never carry a last valid matrix over a disconnect.
    pub(super) fn live_stations(&self) -> Vec<rooms::Station> {
        if !self.ok || self.online_stations.unwrap_or_default() == 0 {
            return vec![];
        }
        let valid: BTreeSet<_> = self
            .station_states
            .iter()
            .filter(|s| s.connected && s.valid)
            .map(|s| rooms::station_id(&s.serial))
            .collect();
        self.stations
            .iter()
            .filter(|s| valid.contains(&rooms::station_id(&s.serial)) && s.pose.valid())
            .cloned()
            .collect()
    }
}

pub(super) fn describe(status: &mut Status, reply: &Reply, observed: Option<&Space>) {
    let Some(space) =
        observed.filter(|s| reply.ok && s.universe > 1 && s.universe == reply.universe)
    else {
        return;
    };
    status.station_universe = Some(space.universe.to_string());
    let enumerated = reply.online_stations.is_some();
    status.station_status_known = enumerated;
    // Use only the selected universe. Never accumulate previously seen
    // references or add stations from another OpenHouse map.
    let mut ids: BTreeSet<String> = space.room_stations.keys().cloned().collect();
    if ids.is_empty() || space.openhouse {
        // An unmapped universe still has devices explicitly reporting in it.
        ids.extend(space.reported.keys().cloned());
        ids.extend(
            reply
                .station_states
                .iter()
                .filter(|s| s.connected)
                .map(|s| rooms::station_id(&s.serial)),
        );
    }
    let rows = &mut status.stations;
    for id in &ids {
        if id.is_empty() || id == "PSVRP-LH-ORIGIN-1" {
            continue;
        }
        let state = reply
            .station_states
            .iter()
            .find(|s| rooms::station_id(&s.serial) == *id);
        let base = reply
            .openhouse_bases
            .iter()
            .find(|s| rooms::station_id(&s.serial) == *id);
        let reported = space.reported.get(id).copied();
        let connected = enumerated.then(|| state.is_some_and(|s| s.connected));
        let valid =
            connected.map(|online| online && reported.is_some() && state.is_some_and(|s| s.valid));
        status.online_stations += usize::from(connected == Some(true));
        status.valid_stations += usize::from(valid == Some(true));
        rows.push(DisplayStation {
            serial: id.clone(),
            connected,
            valid,
            origin: base.map_or_else(
                || space.origin != 0 && rooms::serial(space.origin) == *id,
                |b| b.origin,
            ),
            database: space.database.get(id).copied(),
            reported: reported.filter(|_| valid == Some(true)),
            standing: state
                .and_then(|s| s.standing)
                .filter(|m| valid == Some(true) && m.valid()),
            database_variance: space
                .room_stations
                .get(id)
                .copied()
                .flatten()
                .filter(|_| valid == Some(true)),
            openhouse_uncertainty_mm: base
                .and_then(|b| b.uncertainty_mm)
                .filter(|v| valid == Some(true) && v.is_finite() && *v >= 0.0),
        });
    }
    rows.sort_by_key(|s| (s.connected != Some(true), s.database.is_none(), !s.origin));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn identify_openhouse_without_needing_a_visible_base() {
        assert!(is_openhouse(b"\0openhouse-version:1.0.5;\0"));
        assert!(is_openhouse(b"liblh session started"));
        assert!(!is_openhouse(b"driver_lighthouse.dll"));
    }

    fn fixture() -> (Reply, Space) {
        let db = json!({"known_universes":[
            {"id":42,"tilt":{"pitch":0.0,"roll":0.0},"base_stations":[
                {"base_serial_number":1,"target_pose":{"variance":0.0,"pose":[0,0,0,1,0,0,0]}},
                {"base_serial_number":2,"target_pose":{"variance":0.0000240486934,"pose":[0,0,0,1,2,0,1]}},
                {"base_serial_number":3,"target_pose":{"variance":-1.0,"pose":[0,0,0,1,0,0,2]}}
            ]},
            {"id":43,"tilt":{"pitch":0.0,"roll":0.0},"base_stations":[
                {"base_serial_number":4,"target_pose":{"variance":0.0,"pose":[0,0,0,1,0,0,0]}}
            ]}
        ]});
        let space = rooms::identify(&db, 42, [2; 32]).unwrap();
        let reply: Reply = serde_json::from_value(json!({
          "universe":42,"ok":true,"online_stations":2,
          "station_states":[{"serial":"lhb-1","connected":true,"valid":true},
                            {"serial":"lhb-4","connected":true,"valid":true}],
          "stations":[{"serial":"LHB-1","pose":rooms::ID},{"serial":"LHB-4","pose":rooms::ID}],
          "openhouse_bases":[{"serial":"LHB-1","origin":true,"uncertainty_mm":0.0},
            {"serial":"LHB-2","origin":false,"uncertainty_mm":51.96},
            {"serial":"LHB-4","origin":false,"uncertainty_mm":1.2}]
        }))
        .unwrap();
        (reply, space)
    }
    #[test]
    fn independent_room_uses_only_matching_live_poses_and_origin_metadata() {
        let (mut reply, _) = fixture();
        let native = reply.private_room([2; 32]).unwrap();
        assert!(native.valid() && native.openhouse && native.database.is_empty());
        assert_eq!(native.origin, 1);
        assert_eq!(
            native.level_reference(),
            Some((rooms::serial(1), rooms::ID))
        );
        assert!(native.room_stations.contains_key(&rooms::serial(2)));
        assert!(!native.reported.contains_key(&rooms::serial(2)));
        // No database is necessary for a persistent origin. Telemetry and
        // live mode, however, are not a part of the saved calibration.
        let saved: Space = serde_json::from_value(serde_json::to_value(&native).unwrap()).unwrap();
        assert!(saved.valid() && !saved.openhouse && saved.room_stations.is_empty());
        assert_eq!(saved.origin, 1);
        reply.station_states[0].valid = false;
        let partial = reply.private_room([2; 32]).unwrap();
        assert_eq!(partial.level_reference(), None);
        assert_eq!(partial.origin, 1);
        assert_eq!(partial.reported.len(), 1);
        reply.openhouse_bases[1].origin = true;
        assert!(reply.private_room([2; 32]).is_err());
    }

    #[test]
    fn only_current_room_uses_independent_sources_and_filtered_counts() {
        let (mut reply, mut space) = fixture();
        space.reported.insert(rooms::serial(1), rooms::ID);
        let mut status = Status::default();
        describe(&mut status, &reply, Some(&space));
        assert_eq!(status.station_universe.as_deref(), Some("42"));
        assert_eq!((status.online_stations, status.valid_stations), (1, 1));
        let rows = status.stations;
        assert_eq!(rows.len(), 3);
        assert!(rows[0].origin && rows[0].valid == Some(true));
        assert_eq!(rows[0].database_variance, Some(0.));
        assert_eq!(rows[0].openhouse_uncertainty_mm, Some(0.));
        assert_eq!(rows[1].connected, Some(false));
        assert_eq!(rows[1].valid, Some(false));
        assert_eq!(rows[1].database_variance, None);
        assert_eq!(rows[1].openhouse_uncertainty_mm, None);
        assert_eq!(rows[2].database_variance, None);
        assert_eq!(rows[2].openhouse_uncertainty_mm, None);
        reply.openhouse_bases.clear();
        let mut status = Status::default();
        describe(&mut status, &reply, Some(&space));
        assert!(
            status
                .stations
                .iter()
                .all(|s| s.openhouse_uncertainty_mm.is_none())
        );
        assert_eq!(status.stations[1].database_variance, None);
        assert!(
            serde_json::to_value(&space)
                .unwrap()
                .get("room_stations")
                .is_none()
        );
    }
    #[test]
    fn standing_readback_is_display_only() {
        let (mut reply, mut space) = fixture();
        let mut pose = rooms::ID;
        pose.0[3] = 2.5;
        reply.station_states[0].standing = Some(pose);
        space.reported.insert(rooms::serial(1), rooms::ID);
        let mut status = Status::default();
        describe(&mut status, &reply, Some(&space));
        assert_eq!(status.stations[0].standing, Some(pose));
        assert_eq!(status.stations[0].reported, Some(rooms::ID));
        assert_eq!(reply.live_stations()[0].pose, rooms::ID);
        for (connected, valid, scale) in [(false, true, 1.), (true, false, 1.), (true, true, 2.)] {
            let state = &mut reply.station_states[0];
            state.connected = connected;
            state.valid = valid;
            pose.0[0] = scale;
            state.standing = Some(pose);
            let mut status = Status::default();
            describe(&mut status, &reply, Some(&space));
            assert!(status.stations.iter().all(|s| s.standing.is_none()));
        }
    }
    #[test]
    fn offline_and_unlocated_stations_never_supply_a_pose_or_uncertainty() {
        let (mut reply, space) = fixture();
        reply.station_states = serde_json::from_value(json!([
            {"serial":"LHB-1","connected":false,"valid":false},
            {"serial":"LHB-2","connected":true,"valid":false}
        ]))
        .unwrap();
        // Even if a stale matrix made it into this message, the driver
        // marks the first station offline and the second invalid.
        reply.stations[1].serial = "LHB-2".into();
        reply.online_stations = Some(1);
        assert!(reply.live_stations().is_empty());
        let mut status = Status::default();
        describe(&mut status, &reply, Some(&space));
        assert!(status.stations.iter().all(|s| s.database_variance.is_none()
            && s.openhouse_uncertainty_mm.is_none()
            && s.reported.is_none()));
        let saved = [1, 2, 5].map(|id| (rooms::serial(id), rooms::ID)).into();
        let result = comparison::compare(&saved, &space, &status.stations);
        assert!(result.layout_warning.is_none());
        let check = result.check;
        assert!(check.summary.contains("无法确认对齐精度"));
        let [offline, waiting, added, missing] = check.rows.as_slice() else {
            panic!()
        };
        assert!(offline.note.contains("当前未连接"));
        assert!(waiting.note.contains("当前已连接") && waiting.note.contains("驱动尚未提供"));
        assert_eq!(offline.position_mm, None);
        assert_eq!(waiting.position_mm, None);
        assert!(added.note.contains("锚点未记录") && added.position_mm.is_none());
        assert!(missing.note.contains("当前房间没有") && missing.angle_deg.is_none());
    }

    #[test]
    fn valid_matrix_requires_confirmation_from_this_driver_snapshot() {
        let (mut reply, _) = fixture();
        assert_eq!(reply.live_stations().len(), 2);
        reply.stations[0].pose.0[0] = f64::NAN;
        assert_eq!(reply.live_stations().len(), 1);
        reply.online_stations = None;
        assert!(reply.live_stations().is_empty());
        reply.online_stations = Some(2);
        reply.station_states.clear();
        assert!(reply.live_stations().is_empty());
    }

    #[test]
    fn only_the_live_relative_layout_matters_including_pairs_without_the_origin() {
        let (_, mut now) = fixture();
        let anchor_from_live = Rigid([0., 0., 1., 4., 0., 1., 0., 2., -1., 0., 0., 3.]);
        for id in 1..=3 {
            let mut pose = rooms::ID;
            pose.0[11] = id as f64;
            now.reported.insert(rooms::serial(id), pose);
        }
        let saved = now
            .reported
            .iter()
            .map(|(id, &pose)| (id.clone(), anchor_from_live.compose(pose)))
            .collect();
        now.database.get_mut(&rooms::serial(2)).unwrap().0[3] += 0.50;
        now.reported.get_mut(&rooms::serial(2)).unwrap().0[3] += 0.004;
        let ok = comparison::compare(&saved, &now, &[]);
        assert!(ok.layout_warning.is_none());
        assert!((ok.check.rows[1].position_mm.unwrap() - 4.).abs() < 1e-6);
        // Each secondary remains within 30 mm of the origin's expected
        // offset. The 50 mm discrepancy between the two must still be found.
        now.reported.get_mut(&rooms::serial(2)).unwrap().0[3] -= 0.029;
        now.reported.get_mut(&rooms::serial(3)).unwrap().0[3] += 0.025;
        let bad = comparison::compare(&saved, &now, &[]);
        let reason = bad.layout_warning.unwrap();
        assert!(reason.contains("LHB-00000002") && reason.contains("LHB-00000003"));
        assert!(bad.check.rows[1].exceeded && bad.check.rows[2].exceeded);
        assert!(!bad.check.rows[0].exceeded);
        assert!(bad.check.summary.contains("50.0 mm"));
    }

    #[test]
    fn rotation_warnings_need_two_live_stations_even_with_a_full_room_map() {
        let (_, mut now) = fixture();
        let saved = [1, 2].map(|id| (rooms::serial(id), rooms::ID)).into();
        let t = 1.5_f64.to_radians();
        let rotated = Rigid::pose([0., 0., 0., 0., t.sin(), 0., t.cos()]).unwrap();
        now.reported.insert(rooms::serial(2), rotated);
        let single = comparison::compare(&saved, &now, &[]);
        assert!(single.layout_warning.is_none());
        assert!(single.check.summary.contains("仅 1 台共同基站"));
        assert!(
            single
                .check
                .rows
                .iter()
                .all(|r| r.position_mm.is_none() && r.angle_deg.is_none() && !r.exceeded)
        );
        now.reported.insert(rooms::serial(1), rooms::ID);
        let pair = comparison::compare(&saved, &now, &[]);
        assert!(pair.layout_warning.unwrap().contains("朝向偏差超过 2°"));
        assert!(
            pair.check.rows[..2]
                .iter()
                .all(|r| r.exceeded && r.position_mm == Some(0.))
        );
    }

    #[test]
    fn shows_raw_database_variance_only_as_history_for_valid_stations() {
        let (mut reply, _) = fixture();
        reply.online_stations = Some(3);
        reply.station_states = (1..=3)
            .map(|id| Device {
                serial: rooms::serial(id),
                connected: true,
                valid: true,
                standing: None,
            })
            .collect();
        for openhouse in [false, true] {
            let db = json!({"known_universes":[{
                "id":42,"openhouse":openhouse,"tilt":{"pitch":0.0,"roll":0.0},"base_stations":[
                    {"base_serial_number":1,"target_pose":{"pose":[0,0,0,1,0,0,0]}},
                    {"base_serial_number":2,"target_pose":{"variance":1.23456789e-22,"pose":[0,0,0,1,2,0,1]}},
                    {"base_serial_number":3,"target_pose":{"target_serial_number":2,"variance":0.000015}}
                ]
            }]});
            let mut space = rooms::identify(&db, 42, [2; 32]).unwrap();
            for id in 1..=3 {
                space.reported.insert(rooms::serial(id), rooms::ID);
            }
            let mut status = Status::default();
            describe(&mut status, &reply, Some(&space));
            assert_eq!(status.stations[0].database_variance, None);
            let row = serde_json::to_value(&status.stations[1]).unwrap();
            assert_eq!(row["database_variance"], 1.23456789e-22);
            assert_eq!(row["openhouse_uncertainty_mm"], 51.96);
            assert_eq!(status.stations[2].database_variance, Some(0.000015));
            assert!(status.stations[2].database.is_none());
        }
    }
    #[test]
    fn no_stale_stations_for_unidentified_or_changed_room() {
        let (mut reply, space) = fixture();
        for universe in [0, 1, 43] {
            reply.universe = universe;
            let mut s = Status::default();
            describe(&mut s, &reply, Some(&space));
            assert!(s.station_universe.is_none() && s.stations.is_empty());
        }
    }
}
