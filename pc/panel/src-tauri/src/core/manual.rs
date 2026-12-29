use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    Start {
        serial: String,
        #[serde(default)]
        saved: bool,
    },
    Offset {
        id: u32,
        offset_mm: [f64; 3],
    },
    Center {
        id: u32,
    },
    Sample {
        id: u32,
    },
    Remove {
        id: u32,
        index: usize,
    },
    Apply {
        id: u32,
    },
    Adjust {
        id: u32,
    },
    Save {
        id: u32,
        target: Option<String>,
    },
    End {
        id: u32,
    },
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Target {
    serial: String,
    tracker: bool,
    role: String,
    valid: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Calibration {
    id: u32,
    serial: String,
    offset_mm: [f64; 3],
    ready: bool,
    fitted: bool,
    measuring: bool,
    external: bool,
    saved: bool,
    points: Vec<Point>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fit: Option<Fit>,
    message: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Point {
    source_m: [f64; 3],
    target_m: [f64; 3],
    #[serde(skip_serializing_if = "Option::is_none")]
    error_mm: Option<f64>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Fit {
    transform: [f64; 12],
    rms_mm: f64,
    max_mm: f64,
}
