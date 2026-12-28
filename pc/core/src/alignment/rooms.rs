use super::transform::{Key, Rigid};
use ring::digest::{SHA256, digest};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
};

pub(super) fn hash(bytes: &[u8]) -> [u8; 32] {
    digest(&SHA256, bytes).as_ref().try_into().unwrap()
}

pub(super) const ID: Rigid = Rigid([1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.]);
pub(super) const BASE_POSITION: f64 = 0.03;
pub(super) const BASE_ANGLE: f64 = 2.0;

#[derive(Clone, Deserialize, Debug)]
pub(super) struct Station {
    pub serial: String,
    pub pose: Rigid,
}

type Bases = BTreeMap<String, Rigid>;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Space {
    pub universe: u64,
    pub origin: u64,
    frame: [u8; 32],
    driver: [u8; 32],
    // Both maps store L_from_base. Database coordinates are history for the
    // details pane. Only reported is evidence for matching and recovery.
    pub database: Bases,
    pub reported: Bases,
    // Only for the current station table. Never use variance to select an
    // anchor or serialize a diagnostic change into an existing calibration.
    #[serde(skip)]
    pub room_stations: BTreeMap<String, Option<f64>>,
    // The managed OpenHouse room is identified by driver + universe.
    // It has no SteamVR database and no database frame hash.
    #[serde(skip)]
    pub openhouse: bool,
}

pub(super) fn exceeded((d, r): (f64, f64)) -> bool {
    d > BASE_POSITION || r > BASE_ANGLE
}

fn moved(a: Rigid, b: Rigid) -> bool {
    exceeded(a.distance(b))
}

// Tilt is an axis-angle vector (pitch,0,roll). Method 0 levels Y while
// retaining projected forward. Method 1 takes the shortest rotation to Y.
fn level(pitch: f64, roll: f64, method: u64) -> Option<Rigid> {
    let angle = pitch.hypot(roll);
    if angle < 1e-12 {
        return Some(ID);
    }
    let s = (angle * 0.5).sin() / angle;
    let tilt = Rigid::pose([0., 0., 0., pitch * s, 0., roll * s, (angle * 0.5).cos()])?;
    if method == 1 {
        return Some(tilt.inverse());
    }
    if method != 0 {
        return None;
    }
    let [x, y, z] = [tilt.0[1], tilt.0[5], tilt.0[9]];
    let n = x.hypot(y);
    if n < 1e-9 {
        return None;
    }
    Some(Rigid([
        y / n,
        -x / n,
        0.,
        0.,
        x,
        y,
        z,
        0.,
        -x * z / n,
        -y * z / n,
        n,
        0.,
    ]))
}
pub(super) fn serial(id: u64) -> String {
    format!("LHB-{id:08X}")
}
pub(super) fn station_id(name: &str) -> String {
    let id = name.trim().to_ascii_uppercase();
    id.strip_prefix("LHB-")
        .and_then(|s| u32::from_str_radix(s, 16).ok())
        .map_or(id, |n| serial(n as u64))
}
fn database(config: &Path) -> io::Result<Value> {
    let bytes = fs::read(config.join(r"lighthouse\lighthousedb.json"))?;
    Ok(serde_json::from_slice(
        bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes),
    )?)
}

pub(super) fn identify(db: &Value, universe: u64, driver: [u8; 32]) -> Option<Space> {
    if universe <= 1 {
        return None;
    }
    let mut matches = db["known_universes"].as_array()?.iter().filter(|room| {
        let id = &room["id"];
        id.as_u64().or_else(|| id.as_str()?.parse().ok()) == Some(universe)
    });
    let room = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let tilt = &room["tilt"];
    let angles = (
        tilt["pitch"].as_f64()?,
        tilt["roll"].as_f64()?,
        room["tilt_to_pose_method"].as_u64().unwrap_or(0),
    );
    let leveling = level(angles.0, angles.1, angles.2)?;
    let mut raw = BTreeMap::new();
    let mut database = Bases::new();
    let mut origin = None;
    let mut room_stations = BTreeMap::new();
    for base in room["base_stations"].as_array()? {
        let target = &base["target_pose"];
        let id = base["base_serial_number"].as_u64().filter(|v| *v != 0)?;
        // Keep the saved scalar as-is. A Valve record does not specify its
        // units or how the pose uncertainty was reduced to one number.
        let variance = target["variance"]
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.);
        if target["target_serial_number"].as_u64().unwrap_or(0) != 0 {
            // Prefer a global record if present. A relative record still
            // has its own variance, but cannot supply a global position.
            room_stations.entry(serial(id)).or_insert(variance);
            continue;
        }
        room_stations.insert(serial(id), variance);
        let p: [f64; 7] = serde_json::from_value(target["pose"].clone()).ok()?;
        if raw.insert(id, p).is_some() {
            return None;
        }
        // SteamVR target_pose is base_from_global (xyzw, xyz).
        let base = Rigid::pose([p[4], p[5], p[6], p[0], p[1], p[2], p[3]])?;
        database.insert(serial(id), leveling.compose(base.inverse()));
        if p[4..] == [0.; 3]
            && target["variance"].as_f64().unwrap_or(0.) == 0.
            && origin.replace(id).is_some()
        {
            return None;
        }
    }
    if database.is_empty() {
        return None;
    }
    Some(Space {
        universe,
        origin: origin.unwrap_or(0),
        driver,
        frame: hash(&serde_json::to_vec(&(angles, raw)).ok()?),
        database,
        room_stations,
        openhouse: false,
        reported: Bases::new(),
    })
}

impl Space {
    pub fn same_driver(&self, other: &Self) -> bool {
        self.driver == other.driver
    }
    pub fn same_frame(&self, current: &Self) -> bool {
        // The legacy frame hash includes every database pose. Re-learning a
        // station in the same room must not change the basis of a calibration.
        self.universe == current.universe && self.origin == current.origin
    }
    pub fn level_reference(&self) -> Option<(String, Rigid)> {
        if !self.openhouse || self.universe <= 1 || self.origin == 0 {
            return None;
        }
        let id = serial(self.origin);
        let pose = *self.reported.get(&id)?;
        Some((id, pose))
    }
    pub fn from_driver(universe: u64, driver: [u8; 32], stations: &[Station]) -> io::Result<Self> {
        let mut reported = Bases::new();
        for station in stations {
            let id = station_id(&station.serial);
            if id.is_empty()
                || id == "PSVRP-LH-ORIGIN-1"
                || !station.pose.valid()
                || reported.insert(id, station.pose).is_some()
            {
                return Err(io::Error::other(
                    "驱动返回的基站序列号重复、为空或位姿无效，请检查定位驱动。",
                ));
            }
        }
        Ok(Self {
            universe,
            driver,
            origin: 0,
            frame: [0; 32],
            room_stations: BTreeMap::new(),
            database: Bases::new(),
            reported,
            openhouse: false,
        })
    }
    pub fn observe(
        config: &Path,
        universe: u64,
        driver: [u8; 32],
        stations: &[Station],
    ) -> io::Result<Self> {
        let space = Self::from_driver(universe, driver, stations)?;
        // SteamVR may be in the middle of a database write. An unavailable
        // map supplies no origin metadata, but never invalidates live samples.
        if universe > 1
            && let Ok(db) = database(config)
            && let Some(mut room) = identify(&db, universe, driver)
        {
            room.reported = space.reported;
            return Ok(room);
        }
        Ok(space)
    }
    pub fn count(&self) -> usize {
        self.database
            .keys()
            .chain(self.reported.keys())
            .collect::<BTreeSet<_>>()
            .len()
    }
    pub fn live_count(&self) -> usize {
        self.reported.len()
    }
    pub fn valid(&self) -> bool {
        self.universe != 1
            && (!self.database.is_empty()
                || (self.frame == [0; 32]
                    && (self.origin == 0 || (self.universe > 1 && self.origin <= u32::MAX as u64))))
            && self.count() <= 128
            && self.database.iter().chain(&self.reported).all(|(s, m)| {
                !s.is_empty()
                    && s.len() <= 127
                    && s.bytes().all(|b| b.is_ascii_graphic())
                    && m.valid()
            })
    }
    fn observations_retained(&self, current: &Self) -> bool {
        self.reported.iter().all(|(id, old)| {
            current
                .reported
                .get(id)
                .is_some_and(|now| !moved(*old, *now))
        })
    }
    // Short capture/apply transactions must finish with the same observations.
    pub fn still(&self, current: &Self) -> bool {
        self.same_frame(current)
            && self.same_driver(current)
            && self.live_count() == current.live_count()
            && self.observations_retained(current)
    }
    pub fn newly_resolved(&self, current: &Self) -> bool {
        (self.universe == 0 && current.universe > 1
            || self.same_frame(current) && self.live_count() < current.live_count())
            && self.same_driver(current)
            && self.observations_retained(current)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct LegacyProfile {
    pub key: Key,
    pub name: String,
    pub space: Space,
    pub anchor_from_lighthouse: Rigid,
}

// LOCAL anchors are created 45 cm along -Z from the head with identity
// rotation. This also gives older records a centre without a pose stream.
pub(super) const CREATION_CENTER: [f64; 3] = [0., 0., 0.45];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    pub key: Key,
    pub name: String,
    pub center_m: [f64; 3],
    // A_from_station, keyed by canonical station serial. No runtime origin,
    // room transform, database reference or per-device correction is saved.
    pub stations: BTreeMap<String, Rigid>,
}

impl Profile {
    pub fn capture(
        key: Key,
        name: String,
        center_m: [f64; 3],
        space: &Space,
        anchor_from_lighthouse: Rigid,
    ) -> Self {
        Self {
            key,
            name,
            center_m,
            stations: space
                .reported
                .iter()
                .map(|(serial, &base)| (serial.clone(), anchor_from_lighthouse.compose(base)))
                .collect(),
        }
    }
    pub fn valid(&self) -> bool {
        (1..=128).contains(&self.stations.len())
            && self
                .center_m
                .iter()
                .all(|v| v.is_finite() && v.abs() <= 1000.)
            && self.stations.iter().all(|(serial, pose)| {
                serial.len() == 12
                    && serial.starts_with("LHB-")
                    && serial != "LHB-00000000"
                    && serial[4..].bytes().all(|b| b.is_ascii_hexdigit())
                    && station_id(serial) == *serial
                    && pose.valid()
            })
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub(super) struct Details {
    revision: u32,
    format: Option<String>,
    pub target: String,
    pub anchor: String,
    universe: Option<String>,
    origin: Option<String>,
    pub anchor_from_lighthouse: Option<Rigid>,
    pub center_m: Option<[f64; 3]>,
    pub stations: Vec<StationDetail>,
    // Live diagnostics never enter a stored profile or the offline preview.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub station_check: Option<super::comparison::StationCheck>,
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub(super) struct StationDetail {
    serial: String,
    database: Option<Rigid>,
    pub reported: Option<Rigid>,
    pub anchor_from_station: Option<Rigid>,
}
impl Details {
    pub fn from_profile(p: &Profile, revision: u32) -> Self {
        let mut details = Self::new(p.key, None, revision, Some("calibration_v2"));
        details.center_m = Some(p.center_m);
        details.stations = p
            .stations
            .iter()
            .map(|(id, &pose)| StationDetail {
                serial: id.clone(),
                database: None,
                reported: None,
                anchor_from_station: Some(pose),
            })
            .collect();
        details
    }

    pub fn new(
        key: Key,
        profile: Option<&LegacyProfile>,
        revision: u32,
        format: Option<&'static str>,
    ) -> Self {
        let hex = format!("{:032x}", u128::from_be_bytes(key.anchor));
        let anchor = format!(
            "{}-{}-{}-{}-{}",
            &hex[..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..]
        );
        let space = profile.map(|p| &p.space);
        let mut stations = vec![];
        if let Some(s) = space {
            for id in s
                .database
                .keys()
                .chain(s.reported.keys())
                .collect::<BTreeSet<_>>()
            {
                stations.push(StationDetail {
                    serial: id.to_owned(),
                    database: s.database.get(id).copied(),
                    reported: s.reported.get(id).copied(),
                    anchor_from_station: None,
                });
            }
        }
        Self {
            target: key.target(),
            revision,
            format: format.map(str::to_owned),
            anchor,
            universe: space
                .filter(|s| s.universe > 1)
                .map(|s| s.universe.to_string()),
            origin: space.filter(|s| s.origin != 0).map(|s| serial(s.origin)),
            anchor_from_lighthouse: profile.map(|p| p.anchor_from_lighthouse),
            center_m: None,
            stations,
            station_check: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn fixture() -> Value {
        json!({"known_universes":[{"id":"55","tilt":{"pitch":0.1,"roll":0.0},"base_stations":[
            {"base_serial_number":3,"target_pose":{"variance":0.0,"pose":[0,0,0,1,0,0,0]}},
            {"base_serial_number":2,"target_pose":{"variance":0.1,"pose":[0,0,0,1,2,0,1]}}
        ]}]})
    }
    #[test]
    fn details_merge_both_sources_for_each_station_without_losing_poses() {
        let key = Key {
            headset: [1; 16],
            anchor: [2; 16],
        };
        let mut p = LegacyProfile {
            key,
            name: String::new(),
            space: identify(&fixture(), 55, [1; 32]).unwrap(),
            anchor_from_lighthouse: ID,
        };
        p.space.reported.insert(serial(2), ID);
        p.space.reported.insert(serial(4), ID);
        let details = Details::new(key, Some(&p), 1, Some("calibration_v1"));
        assert_eq!(details.universe.as_deref(), Some("55"));
        assert_eq!(details.origin, Some(serial(3)));
        assert_eq!(details.stations.len(), 3);
        let [both, db, live] = details.stations.as_slice() else {
            panic!()
        };
        assert_eq!(both.database, Some(p.space.database[&serial(2)]));
        assert_eq!(both.reported, Some(ID));
        assert!(db.database.is_some() && db.reported.is_none());
        assert!(live.database.is_none() && live.reported.is_some());
        assert_eq!(details.anchor_from_lighthouse, Some(ID));
        assert!(Details::new(key, None, 0, None).stations.is_empty());
    }
    #[test]
    fn guard_origin_map_and_backend() {
        let mut db = fixture();
        let check = |v: &Value| identify(v, 55, [1; 32]);
        let room = check(&db).unwrap();
        assert_eq!(room.origin, 3);
        assert!(identify(&db, 66, [1; 32]).is_none());
        assert_ne!(identify(&db, 55, [2; 32]).unwrap(), room);
        db["known_universes"][0]["base_stations"]
            .as_array_mut()
            .unwrap()
            .reverse();
        assert_eq!(check(&db).unwrap(), room);
        db["known_universes"][0]["base_stations"][1]["base_serial_number"] = json!(5);
        assert_ne!(check(&db).unwrap(), room);
        db["known_universes"][0]["base_stations"][1]["target_pose"]["pose"][5] = json!(1);
        assert_eq!(check(&db).unwrap().origin, 0);
    }
    #[test]
    fn level_and_inverse_are_applied_to_each_station() {
        let m = identify(&fixture(), 55, [1; 32]).unwrap();
        assert_eq!(m.count(), 2);
        let x = m.database["LHB-00000002"];
        assert!(x.valid());
        assert!((x.0[3] + 2.).abs() < 1e-8);
        assert!((x.0[7] + 0.1f64.sin()).abs() < 1e-8);
        assert!((x.0[11] + 0.1f64.cos()).abs() < 1e-8);
        assert!(level(0.24, -0.12, 1).unwrap().valid());
    }

    #[test]
    fn direct_station_records_roundtrip_with_a_rotated_anchor_and_no_database() {
        let mut space = identify(&fixture(), 55, [1; 32]).unwrap();
        let station = Rigid([0., 0., 1., 4., 0., 1., 0., 2., -1., 0., 0., 3.]);
        space.reported.insert(serial(2), station);
        let transform = level(0.24, -0.12, 1).unwrap();
        let key = Key {
            headset: [1; 16],
            anchor: [2; 16],
        };
        let p = Profile::capture(key, String::new(), [0.1, 0.2, 0.3], &space, transform);
        assert!(p.valid());
        assert_eq!(p.stations.len(), 1);
        assert_eq!(p.stations[&serial(2)], transform.compose(station));
        let details = Details::from_profile(&p, 2);
        assert_eq!(
            details.stations[0].anchor_from_station,
            Some(transform.compose(station))
        );
        assert!(details.anchor_from_lighthouse.is_none());
        assert_eq!(details.center_m, Some(p.center_m));
        let mut now = space.clone();
        now.database.get_mut(&serial(2)).unwrap().0[3] += 4.;
        assert!(space.still(&now));
        assert_eq!(
            p,
            Profile::capture(key, String::new(), p.center_m, &now, transform)
        );
        now.reported.clear();
        assert!(!Profile::capture(key, String::new(), p.center_m, &now, transform).valid());
    }

    #[test]
    fn station_checks_detect_rotations_in_either_order() {
        for (a, b) in [(2, 3), (3, 2)] {
            let mut old = identify(&fixture(), 55, [1; 32]).unwrap();
            let mut shifted = ID;
            shifted.0[7] = 2.;
            old.reported.insert(serial(a), ID);
            old.reported.insert(serial(b), shifted);
            let mut now = old.clone();
            now.reported.insert(serial(a), level(0.04, 0., 1).unwrap());
            let result = super::super::comparison::compare(&old.reported, &now, &[]);
            assert!(result.layout_warning.unwrap().contains("2.29°"));
            assert!(
                result
                    .check
                    .rows
                    .iter()
                    .all(|r| r.position_mm.unwrap() > 79.9 && r.exceeded)
            );
        }
    }
}
