//! Static Lighthouse adapters. Register only profiles also implemented by the
//! native proxy, using the same id, serial format and hidden model names.
mod index;

use serde_json::Value;

pub(super) const SUPPORTED: &[Profile<'static>] = &[index::PROFILE];

pub(super) use index::PROFILE as INDEX;

#[derive(Clone, Copy)]
pub(super) struct Hand<'a> {
    pub model_number: &'a str,
    pub role: &'a str,
    pub render_model: &'a str,
    pub shared_model: bool,
    pub hidden_model: &'a str,
}

#[derive(Clone, Copy)]
pub(super) struct Dashboard<'a> {
    pub bindings: &'a str,
    pub current_binding: &'a str,
    pub primary_input: &'a str,
    pub pointer_pose: &'a str,
}

#[derive(Clone, Copy)]
pub(super) struct Profile<'a> {
    pub id: &'a str,
    pub manufacturer: &'a str,
    pub canonical_serial: fn(&str) -> Option<String>,
    pub render_prefix: &'a str,
    pub hands: [Hand<'a>; 2], // left, right
    pub controller_type: &'a str,
    pub resources: &'a str,
    pub input_profile: &'a str,
    pub dashboard: Dashboard<'a>,
    pub model_anchors: &'a [&'a str],
    pub model_body: &'a str,
}

impl Profile<'_> {
    pub fn identify(&self, device: &Value) -> Option<(usize, String)> {
        if device["device_class"] != "controller" || device["manufacturer"] != self.manufacturer {
            return None;
        }
        let model = device["render_model"]
            .as_str()?
            .strip_prefix(self.render_prefix)?;
        let side = self.hands.iter().position(|hand| {
            hand.render_model == model
                && device["model_number"] == hand.model_number
                && device["tracked_controller_role"] == hand.role
        })?;
        let serial = (self.canonical_serial)(device["device_serial_number"].as_str()?)?;
        Some((side, serial))
    }
}

#[test]
fn controller_ids_are_unique_lowercase_environment_values() {
    let mut seen = std::collections::BTreeSet::new();
    for profile in SUPPORTED {
        assert!((1..=31).contains(&profile.id.len()) && seen.insert(profile.id));
        assert!(
            profile
                .id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
        );
    }
}
