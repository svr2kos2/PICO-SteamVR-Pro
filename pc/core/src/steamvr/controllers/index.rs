//! Valve Index 1.0 only. Match the exact model, render asset and role together.
use super::{Dashboard, Hand, Profile};

pub const PROFILE: Profile<'static> = Profile {
    id: "index",
    manufacturer: "Valve",
    canonical_serial: serial,
    render_prefix: "{knuckles}",
    hands: [
        Hand {
            model_number: "Knuckles Left",
            role: "left_hand",
            render_model: "valve_controller_knu_1_0_left",
            shared_model: false,
            hidden_model: "psvrp_index_left",
        },
        Hand {
            model_number: "Knuckles Right",
            role: "right_hand",
            render_model: "valve_controller_knu_1_0_right",
            shared_model: false,
            hidden_model: "psvrp_index_right",
        },
    ],
    controller_type: "knuckles",
    resources: "drivers/indexcontroller/resources",
    input_profile: "input/index_controller_profile.json",
    dashboard: Dashboard {
        bindings: "resources/config/vrcompositor_bindings_knuckles.json",
        current_binding: "knuckles_250820_CurrentURL_steamvrinput",
        primary_input: "/input/trigger",
        pointer_pose: "/pose/tip",
    },
    model_anchors: &["tip", "handgrip"],
    model_body: "body",
};

fn serial(value: &str) -> Option<String> {
    let suffix = value.strip_prefix("LHR-")?;
    (suffix.len() == 8 && suffix.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| value.to_ascii_uppercase())
}
