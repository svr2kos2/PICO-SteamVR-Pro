//! Compare the relative layout of saved anchor-space stations and live
//! driver poses. Station names from the room map are display-only.
use super::{Rigid, Space, rooms, stations::DisplayStation};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(super) struct StationCheck {
    pub summary: String,
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(super) struct Row {
    pub serial: String,
    pub note: String,
    pub position_mm: Option<f64>,
    pub angle_deg: Option<f64>,
    pub exceeded: bool,
}

pub(super) struct Resolution {
    pub check: StationCheck,
    // A change in relative geometry is a diagnostic. Never revoke a
    // usable transform just because another base moved or was re-learned.
    pub layout_warning: Option<String>,
}

#[derive(Clone, Copy)]
struct Common<'a> {
    id: &'a str,
    saved: Rigid,
    now: Rigid,
}

impl Common<'_> {
    // Express each end in the other's local axes. A rigid change of world
    // frame cancels out. The translation residual can differ by direction
    // when orientation changes, so check both without favouring a serial.
    fn difference(self, other: Self) -> (f64, f64) {
        let before = self.saved.inverse().compose(other.saved);
        let after = self.now.inverse().compose(other.now);
        let (forward, angle) = before.distance(after);
        let (reverse, _) = before.inverse().distance(after.inverse());
        (forward.max(reverse), angle)
    }
}

#[derive(Default)]
struct Worst<'a> {
    position: Option<(&'a str, f64)>,
    rotation: Option<(&'a str, f64)>,
}

impl<'a> Worst<'a> {
    fn include(&mut self, peer: &'a str, (m, deg): (f64, f64)) {
        if self.position.is_none_or(|(_, value)| m > value) {
            self.position = Some((peer, m));
        }
        if self.rotation.is_none_or(|(_, value)| deg > value) {
            self.rotation = Some((peer, deg));
        }
    }
}

fn missing_note(
    saved: &BTreeMap<String, Rigid>,
    current: &Space,
    id: &str,
    station: Option<&DisplayStation>,
) -> String {
    let mut note = String::new();
    if !saved.contains_key(id) {
        note.push_str("锚点未记录这台基站。");
    }
    if !current.reported.contains_key(id) {
        note.push_str(match station.and_then(|s| s.connected) {
            Some(true) => "当前已连接，驱动尚未提供有效位姿。",
            Some(false) => "当前未连接。",
            None if current.universe <= 1 => "尚未识别当前房间。",
            None if !current.room_stations.contains_key(id) && station.is_none() => {
                "当前房间没有这台基站的驱动记录。"
            }
            None => "当前未收到有效驱动位姿。",
        });
    }
    note
}

fn deviation_warning(a: &str, b: &str, (m, deg): (f64, f64)) -> String {
    let mm = m * 1000.;
    let position_limit = rooms::BASE_POSITION * 1000.;
    let angle_limit = rooms::BASE_ANGLE;
    let over = match (m > rooms::BASE_POSITION, deg > angle_limit) {
        (true, true) => format!("位置和朝向均超限（{position_limit} mm / {angle_limit}°）"),
        (true, false) => format!("位置偏差超过 {position_limit} mm"),
        _ => format!("朝向偏差超过 {angle_limit}°"),
    };
    format!("{a} 与 {b} 的相对位姿偏差为 {mm:.1} mm / {deg:.2}°，{over}。请核对基站和校准。")
}

pub(super) fn compare(
    saved: &BTreeMap<String, Rigid>,
    current: &Space,
    stations: &[DisplayStation],
) -> Resolution {
    let common: Vec<_> = saved
        .iter()
        .filter_map(|(id, &saved)| {
            Some(Common {
                id,
                saved,
                now: *current.reported.get(id)?,
            })
        })
        .collect();
    let mut worst = BTreeMap::<&str, Worst>::new();
    let mut layout_warning = None;
    let mut max_m = 0f64;
    let mut max_deg = 0f64;
    let mut max_severity = 1.0;
    for (i, &a) in common.iter().enumerate() {
        for &b in &common[i + 1..] {
            let (m, deg) = a.difference(b);
            worst.entry(a.id).or_default().include(b.id, (m, deg));
            worst.entry(b.id).or_default().include(a.id, (m, deg));
            max_m = max_m.max(m);
            max_deg = max_deg.max(deg);
            let severity = (m / rooms::BASE_POSITION).max(deg / rooms::BASE_ANGLE);
            if severity > max_severity {
                max_severity = severity;
                layout_warning = Some(deviation_warning(a.id, b.id, (m, deg)));
            }
        }
    }
    let summary = match common.len() {
        0 if current.universe <= 1 && current.reported.is_empty() => {
            "尚未识别 Lighthouse 房间，无法确认对齐精度。请打开手柄或 Tracker，放到能接收到基站信号的位置。"
                .into()
        }
        0 if current.reported.is_empty() => {
            "当前没有有效的基站位姿，无法确认对齐精度。请检查基站连接和定位状态。".into()
        }
        0 if saved.is_empty() => {
            "保存时没有有效的基站位姿，无法确认对齐精度。请在基站定位后更新锚点。".into()
        }
        0 => "当前有效基站与锚点中的有效基站没有相同序列号，无法确认对齐精度。".into(),
        1 => "仅 1 台共同基站有有效位姿，暂不检查相对布局。".into(),
        n => format!(
            "{n} 台共同基站，最大相对偏差 {:.1} mm / {max_deg:.2}°。",
            max_m * 1000.
        ),
    };

    // Preserve unmatched serials in the explanation. Missing measurements
    // are null, including the case of just one common station.
    let ids: BTreeSet<_> = saved
        .keys()
        .chain(current.reported.keys())
        .chain(current.room_stations.keys())
        .chain(stations.iter().map(|s| &s.serial))
        .collect();
    let rows = ids
        .into_iter()
        .map(|id| {
            let mut row = Row {
                serial: id.clone(),
                note: String::new(),
                position_mm: None,
                angle_deg: None,
                exceeded: false,
            };
            if let Some(Worst {
                position: Some((p, m)),
                rotation: Some((r, deg)),
            }) = worst.get(id.as_str())
            {
                row.position_mm = Some(m * 1000.);
                row.angle_deg = Some(*deg);
                row.exceeded = rooms::exceeded((*m, *deg));
                if p == r {
                    row.note.push_str(&format!("与 {p} 的相对位姿偏差。"));
                } else {
                    row.note
                        .push_str(&format!("与 {p} 的位置偏差最大，与 {r} 的角度偏差最大。"));
                }
            } else if saved.contains_key(id) && current.reported.contains_key(id) {
                row.note
                    .push_str("两次均有驱动位姿，还需另一台共同基站才能比对布局。");
            } else {
                row.note.push_str(&missing_note(
                    saved,
                    current,
                    id,
                    stations.iter().find(|s| s.serial == *id),
                ));
            }
            row
        })
        .collect();
    Resolution {
        check: StationCheck { summary, rows },
        layout_warning,
    }
}
