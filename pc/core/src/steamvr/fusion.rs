//! Decide which identities can be reserved before SteamVR enumerates
//! devices. Never guess a side from directory order or from controller roles alone.
use super::{
    controllers::{Profile, SUPPORTED},
    read_json,
};
use serde::Serialize;
use serde_json::Value;
use std::{collections::BTreeMap, fs, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FusionState {
    Off,
    Private,
    NoHands,
    Missing,
    Ambiguous,
    ProxyUnavailable,
    StockProfile,
    Matched,
    Preset,
    Unavailable,
    Learning,
    Learned,
    Incompatible,
}

pub(super) struct Selection<'a> {
    pub states: [FusionState; 2],
    pub profile: Option<&'a Profile<'a>>,
    serials: [Option<String>; 2],
}

impl<'a> Selection<'a> {
    pub fn covered_by(&self, plan: &super::learning::Plan) -> bool {
        self.serials.iter().enumerate().all(|(side, serial)| {
            serial
                .as_deref()
                .is_none_or(|id| plan.preset_serial(side) == Some(id))
        })
    }
    pub fn apply_layout(
        &mut self,
        profile: &'a Profile<'a>,
        serials: [Option<String>; 2],
        presets: [bool; 2],
    ) {
        if self.profile.is_some() || self.states.contains(&FusionState::Ambiguous) {
            return;
        }
        self.profile = Some(profile);
        self.serials = serials;
        for ((state, serial), preset) in self.states.iter_mut().zip(&self.serials).zip(presets) {
            if serial.is_some() {
                *state = if preset {
                    FusionState::Preset
                } else {
                    FusionState::Learned
                }
            }
        }
    }
    pub fn skip(reason: FusionState) -> Self {
        Self {
            states: [reason; 2],
            profile: None,
            serials: [None, None],
        }
    }

    pub fn detect(enabled: bool, personal: bool, hands: bool, config: &Path) -> Self {
        if !enabled {
            return Self::skip(FusionState::Off);
        }
        if !personal {
            return Self::skip(FusionState::Private);
        }
        if !hands {
            return Self::skip(FusionState::NoHands);
        }
        let Ok(entries) = fs::read_dir(config.join("lighthouse")) else {
            return Self::skip(FusionState::Missing);
        };
        let devices = entries
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|entry| read_json(&entry.path().join("config.json")).ok());
        Self::select(devices, SUPPORTED)
    }

    fn select(devices: impl IntoIterator<Item = Value>, profiles: &'a [Profile<'a>]) -> Self {
        let mut known = [BTreeMap::new(), BTreeMap::new()];
        for device in devices {
            for profile in profiles {
                if let Some((side, serial)) = profile.identify(&device) {
                    known[side].insert((profile.id, serial), profile);
                }
            }
        }
        let mut selection = Self::skip(FusionState::Missing);
        for (side, devices) in known.iter().enumerate() {
            let Some(((_, serial), &profile)) = devices.first_key_value() else {
                continue;
            };
            if devices.len() != 1 || known[1 - side].keys().any(|(_, other)| other == serial) {
                selection.states[side] = FusionState::Ambiguous;
                continue;
            }
            // One staged input profile and one compositor binding cover both
            // hands. Never pick a family by enumeration order.
            if let Some(first) = selection.profile
                && first.id != profile.id
            {
                eprintln!(
                    "Skipping fusion: incompatible controller profiles {} and {}",
                    first.id, profile.id
                );
                return Self::skip(FusionState::Ambiguous);
            }
            selection.profile = Some(profile);
            selection.states[side] = FusionState::Matched;
            selection.serials[side] = Some(serial.clone());
        }
        selection
    }

    pub fn require_proxy(&mut self, available: bool) {
        if !available {
            self.profile = None;
            for (state, serial) in self.states.iter_mut().zip(&mut self.serials) {
                if serial.take().is_some() || *state == FusionState::Learning {
                    *state = FusionState::ProxyUnavailable;
                }
            }
        }
    }

    pub fn reject_learned(&mut self) {
        self.profile = None;
        self.serials = [None, None];
        for state in &mut self.states {
            if matches!(*state, FusionState::Learned | FusionState::Preset) {
                *state = FusionState::Incompatible;
            }
        }
    }

    pub fn environment(&self) -> impl Iterator<Item = (&'static str, &Path)> {
        [
            ("PSVRP_FUSION_LEFT", "PSVRP_FUSION_LEFT_PROFILE"),
            ("PSVRP_FUSION_RIGHT", "PSVRP_FUSION_RIGHT_PROFILE"),
        ]
        .into_iter()
        .zip(&self.serials)
        .filter_map(|((key, profile), serial)| {
            Some([
                (key, Path::new(serial.as_deref()?)),
                (profile, Path::new(self.profile?.id)),
            ])
        })
        .flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::super::controllers::INDEX;
    use super::*;
    use serde_json::json;

    #[test]
    fn unknown_models_are_ignored_and_two_supported_families_cannot_share_a_session() {
        let left = json!({
            "device_class":"controller", "manufacturer":"Valve",
            "model_number":"Knuckles Left", "tracked_controller_role":"left_hand",
            "render_model":"{knuckles}valve_controller_knu_1_0_left",
            "device_serial_number":"LHR-00abcdef"
        });
        let other = json!({
            "device_class":"controller", "manufacturer":"Fixture",
            "model_number":"Knuckles Right", "tracked_controller_role":"right_hand",
            "render_model":"{knuckles}valve_controller_knu_1_0_right",
            "device_serial_number":"LHR-456789ab"
        });
        let single = Selection::select([other.clone(), left.clone()], SUPPORTED);
        assert_eq!(single.states, [FusionState::Matched, FusionState::Missing]);
        assert_eq!(
            single.environment().collect::<Vec<_>>(),
            [
                ("PSVRP_FUSION_LEFT", Path::new("LHR-00ABCDEF")),
                ("PSVRP_FUSION_LEFT_PROFILE", Path::new("index")),
            ]
        );
        const MIXED: &[Profile] = &[
            INDEX,
            Profile {
                id: "fixture",
                manufacturer: "Fixture",
                ..INDEX
            },
        ];
        let conflict = Selection::select([left, other], MIXED);
        assert_eq!(conflict.states, [FusionState::Ambiguous; 2]);
        assert!(conflict.profile.is_none());
        assert!(conflict.environment().next().is_none());
    }
}
