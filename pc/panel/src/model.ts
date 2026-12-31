import { msg, locale } from "./i18n.ts";
export const micSources = {
  UNPROCESSED: msg("raw"),
  VOICE_COMMUNICATION: msg("voice_call"),
  VOICE_RECOGNITION: msg("speech_recognition"),
  MIC: msg("standard_mic"),
} as const;

export type Audio = {
  downlink: boolean;
  uplink: boolean;
  device_id: string | null;
  output_id: string | null;
  mic_source: keyof typeof micSources;
};

type Device = { id: string; name: string };

export const gestureKinds = {
  button: msg("button"),
  trigger: msg("trigger"),
  joystick: msg("stick"),
  trackpad: msg("touchpad"),
  pose: msg("pose"),
} as const;
export type GesturePort = {
  id: string;
  name: string;
  kind: keyof typeof gestureKinds;
};
export type GestureOutput = GesturePort & {
  targets: string[];
  active: boolean;
  value: number;
};
export type Destination = {
  id: string;
  name: string;
  kinds: GesturePort["kind"][];
};
export type GestureModule = {
  id: string;
  name: string;
  builtin: boolean;
  enabled: boolean;
  error: string | null;
  inputs: GesturePort[];
  outputs: GestureOutput[];
};
export type Gestures = {
  modules: GestureModule[];
  destinations: Destination[];
  restart_required: boolean;
  error: string | null;
};
export type GestureChange =
  | { command: "import_gesture" | "reset_gestures"; args?: never }
  | { command: "enable_gesture"; args: { id: string; enabled: boolean } }
  | { command: "remove_gesture"; args: { id: string } }
  | { command: "bind_gesture"; args: { id: string; output: string; targets: string[] } };

export type Dial = {
  enabled: true;
  rotation: "passthrough" | "volume" | "brightness";
  press: "off" | "passthrough_toggle";
};
export type DialChange =
  | { command: "set_dial"; args: { settings: Dial } }
  | { command: "headset_control"; args: { action: number } }
  | { command: "set_home_capture"; args: { enabled: boolean } }
  | { command: "configure_headset" | "rebind_headset"; args?: never };

export type FaceSettings = {
  enabled: boolean;
  output: "vrchat" | "paused" | "external";
  direct_gaze: boolean;
  // Gains use integer percentages. Offsets are tenths of a degree, down/right positive.
  gain_x: number;
  gain_up: number;
  gain_down: number;
  pitch_offset: number;
  yaw_offset: number;
  jaw_gain: number;
  smile_gain: number;
  wink_latch: boolean;
  smoothing_ms: number;
};

export type FaceChange = { command: "set_face"; args: { settings: FaceSettings } };
export type FaceReport = {
  settings: FaceSettings;
  state: "off" | "disconnected" | "not_negotiated" | "waiting" |
    "permission" | "unsupported" | "unfocused" | "lost" | "tracking";
  upper: boolean;
  lower: boolean;
  gaze: boolean;
  route: "none" | "waiting" | "native" | "parameters" | "eyes" | "external" | "error";
  eye_active: boolean | null;
  face_active: boolean | null;
};

export type FaceSample = { blob: number[]; pitch: number; yaw: number };

export function faceStatus(face: FaceReport) {
  switch (face.state) {
    case "off": return msg("face_capture_and_output_off");
    case "disconnected": return msg("connect_the_headset_and_grant_access_when");
    case "not_negotiated": return msg("update_both_apps_and_reconnect_from_the");
    case "waiting": return msg("waiting_for_headset_confirmation");
    case "permission": return msg("allow_face_tracking_and_recording_then_reconnect");
    case "unsupported": return msg("face_tracking_unsupported_or_failed_to_start");
    case "unfocused": return msg("return_to_the_stream_to_restore_focus");
    case "lost": return msg("tracking_interrupted_waiting_for_headset");
    case "tracking": break;
  }
  if (face.settings.output === "paused") return msg("output_paused_capture_and_preview_continue");
  switch (face.route) {
    case "none": return msg("capturing_without_output");
    case "waiting": return msg("enable_osc_in_vrchat_and_load_an");
    case "native": return msg("sending_native_face_data_to_vrchat");
    case "parameters": return msg("sending_v2_avatar_parameters_to_vrchat");
    case "eyes": return msg("no_full_face_tracking_or_compatible_v2");
    case "external": return msg("forwarding_to_local_vrcft_port");
    case "error": return msg("send_failed_check_the_local_receiver");
  }
}

export type Capture = { settings: number; home: boolean };
export type Passthrough = {
  enabled: boolean;
  arms: boolean;
  protect_overlay: boolean;
  projection_correction: boolean;
};

export type HeadsetSetup = {
  can_configure: boolean;
  busy: boolean;
  rebind?: boolean;
  arm_sync_busy?: boolean;
  arm_sync_pending?: boolean;
  arm_sync_needs_adb?: boolean;
  message: string | null;
  error: string | null;
  arm_sync_error?: string | null;
};

export type HeadsetChange = { command: "set_passthrough"; args: Passthrough };

export type HeadsetInput = {
  live: boolean;
  settings: number;
  paused: boolean;
  pending: boolean;
  failed: boolean;
  focused: boolean;
  authorized: boolean;
  bound: boolean;
  navigation: boolean;
  rotating: boolean;
  intercept: number;
  held: number;
  events: number;
  presses: number;
  extended: boolean;
  allow_input: boolean;
  accessibility: boolean | null;
  service_bound: boolean | null;
  power_allowlisted?: boolean | null;
  can_open_by_app: boolean | null;
  mask_enabled: boolean | null;
  home: boolean;
  passthrough: boolean | null;
  arm_supported: boolean;
  arm_active: boolean;
  arm_unavailable: boolean;
};

// Disabling segmentation only requires enable=0.
export function armFlagRequirements(arms: boolean) {
  const mask = { key: "debug.pxr.seg.mask.enable", field: "mask_enabled", expected: arms } as const;
  return arms ? [
    { key: "debug.pxr.seg.mask.canopenbyapp", field: "can_open_by_app", expected: false },
    mask,
  ] as const : [mask] as const;
}

export const armFlags = armFlagRequirements(true);

export function missingSession(setup?: HeadsetSetup) {
  return setup?.can_configure === false && !setup.busy;
}

const armHints = {
  adb: msg("connect_adb_to_sync_arm_passthrough"),
  unmatched: msg("headset_mismatch_arms_not_synced"),
  runtime: msg("arm_passthrough_unavailable"),
  unsupported: msg("headset_app_lacks_arm_passthrough"),
  error: msg("arm_passthrough_sync_failed"),
};

const armWarnings = {
  adb: msg("settings_differ_connect_this_headset_via_adb"),
  unmatched: msg("headset_mismatch_reconnect_the_stream_to_sync"),
  runtime: msg("only_full_passthrough_is_available"),
  unsupported: msg("update_the_headset_app_and_reconnect_for"),
} as const;

export function headsetReport(snapshot: Snapshot) {
  const online = snapshot.phase === "streaming";
  const stream = online ? snapshot.stream : null;
  const input = stream?.headset_input;
  const report = input?.live && input.extended ? input : null;
  const setup = snapshot.headset_setup;
  const supported = stream?.passthrough_supported;
  // Older peers may receive CTL1 without reporting picture state or
  // supporting segmented passthrough and overlay protection.
  const legacy = input ? input.live && !input.extended : supported != null;
  const extensionUnsupported = legacy || (!!report && !report.arm_supported);
  const wantArms = !!snapshot.passthrough?.arms;
  const flags = armFlagRequirements(wantArms);
  const flagsReady = !!report && flags.every(f => report[f.field] === f.expected);
  let armIssue: keyof typeof armWarnings | "error" | null = null;
  let armStatus = "";
  if (online && snapshot.passthrough?.enabled) {
    if (setup?.arm_sync_error) armIssue = "error";
    else if (extensionUnsupported) armIssue = wantArms ? "unsupported" : null;
    else if (setup?.arm_sync_busy) armStatus = msg("syncing_via_adb");
    else if (setup?.arm_sync_pending) armStatus = msg("awaiting_confirmation");
    else if (!report) armStatus = wantArms ? msg("awaiting_report") : "";
    else if (!flagsReady) {
      // Only the core knows whether the matching ADB transport was absent.
      // A null field alone cannot distinguish an unreadable key from an empty value.
      if (setup?.arm_sync_needs_adb) armIssue = "adb";
      else if (flags.some(f => report[f.field] != null && report[f.field] !== f.expected)) {
        if (missingSession(setup)) armIssue = "unmatched";
        else armStatus = msg("syncing");
      } else armStatus = msg("unconfirmed_by_headset");
    } else if (wantArms && report.arm_unavailable) armIssue = "runtime";
  }
  // A failed restore can still be relevant after the master switch is off.
  const armError = setup?.arm_sync_error ?? null;
  const armAlert = armIssue === "error" ? armError : armIssue && armWarnings[armIssue];
  const armHint = armIssue && armHints[armIssue];
  return { report, flags, flagsReady, armIssue, armError, armAlert, armHint, armStatus, active: report?.passthrough ?? null,
    legacy, supported, extensionUnsupported };
}

// Projection is selected on the PC and reported by the driver, even without headset input.
export function projectionStatus(snapshot: Snapshot) {
  const mode = snapshot.stream?.projection_mode;
  const selected = snapshot.passthrough?.projection_correction ? msg("calibrated_projection") : msg("native_projection");
  if (mode === "unavailable") return { warning: true, text: msg("calibration_unavailable_driver_uses_native_projection") };
  if (mode !== "native" && mode !== "calibrated") return { warning: false, text: msg("selected_0_waiting_for_driver", selected) };
  const active = mode === "calibrated" ? msg("calibrated_projection") : msg("native_projection");
  const prefix = active === selected ? "" : msg("selected_0", selected);
  return { warning: false, text: msg("0_driver_uses_1", prefix, active) };
}

// The PC owns saved preferences. Live subscriptions may lag after a reconnect or while paused.
export const captureOptions = [
  { bit: 16, name: msg("dial_rotation") }, { bit: 1, name: msg("capture_ai_button") },
  { bit: 2, name: msg("capture_dial_press") }, { bit: 4, name: msg("capture_volume") }, { bit: 8, name: msg("capture_volume_alt") },
] as const;

export function captureStatus(input: HeadsetInput | null | undefined, streaming: boolean) {
  if (!streaming) return msg("waiting_for_headset");
  if (!input) return msg("headset_input_offline");
  if (!input.live) return msg("headset_input_interrupted");
  if (input.paused) return msg("control_paused_for_session");
  if (!input.authorized) return msg("awaiting_accessibility_permission");
  if (!input.bound) return msg("awaiting_input_service");
  if (!input.focused) return msg("return_to_the_stream");
  if (!input.rotating && !input.intercept && !input.navigation) return input.settings || input.home ? msg("awaiting_control") : msg("system_controlled");
  return input.navigation ? msg("system_menu_blocked") : msg("system_menu_available");
}

export const alignmentPhases = {
  external: msg("external_calibration_active"), paused: msg("paused"),
  disabled: msg("off"), waiting: msg("pending"), ready: msg("ready"),
  creating: msg("creating_anchor"), applying: msg("applying_transform"),
  conflict: msg("anchor_conflict"), deleting: msg("deleting_anchor"), syncing: msg("syncing_anchors"),
  previewing: msg("requesting_preview"),
  active: msg("aligned"), blocked: msg("unavailable"), error: msg("alignment_failed"), manual: msg("calibrating_manually"),
} as const;

export const transformSources = {
  external: msg("external_calibration"),
  identity: msg("identity"), anchor: msg("spatial_anchors"), manual: msg("manual_calibration"),
} as const;

export type SpatialAnchor = {
  target: string;
  anchor: string;
  name: string;
  saved: boolean;
  visible: boolean;
  selected: boolean;
  stations: number;
  live_stations: number;
  can_update: boolean;
  can_delete: boolean;
  can_preview?: boolean;
  station_summary?: string;
  warning: string;
};

export type Matrix3x4 = [
  number, number, number, number,
  number, number, number, number,
  number, number, number, number,
];

type XYZ = [number, number, number];
export type ManualTarget = { serial: string; tracker: boolean; role: string; valid: boolean };
export type ManualCalibration = {
  id: number;
  serial: string;
  measuring?: boolean;
  fitted?: boolean;
  offset_mm: XYZ;
  ready: boolean;
  points: { source_m: XYZ; target_m: XYZ; error_mm?: number }[];
  fit?: { transform: Matrix3x4; rms_mm: number; max_mm: number };
  message: string;
};

export type ManualChange =
  | { action: "start"; serial: string }
  | { action: "offset"; id: number; offset_mm: XYZ }
  | { action: "remove"; id: number; index: number }
  | { action: "center" | "sample" | "apply" | "end"; id: number };

function fixed(value: number, digits: number) {
  const text = value.toFixed(digits);
  return Number(text) === 0 ? (0).toFixed(digits) : text;
}

export function positionPreview(point: [number, number, number]) {
  return point.map(v => fixed(v, 3));
}

// Row-major transform acting on column vectors. Intrinsic Y-X-Z rotation
// R = Ry(yaw) Rx(pitch) Rz(roll), with pitch in [-90°, 90°].
export function posePreview(m: Matrix3x4) {
  const cosPitch = Math.hypot(m[4], m[5]);
  // Near a pole yaw and roll are not independently observable. Keep their
  // combined rotation in yaw and fix roll to zero instead of amplifying noise.
  const singular = cosPitch < 1e-6;
  const yaw = singular ? Math.atan2(-m[8], m[0]) : Math.atan2(m[2], m[10]);
  const pitch = Math.atan2(-m[6], cosPitch);
  const roll = singular ? 0 : Math.atan2(m[4], m[5]);
  return {
    position: positionPreview([m[3], m[7], m[11]]),
    angles: [yaw, pitch, roll].map(v => fixed(v * 180 / Math.PI, 2)),
    singular,
  };
}

export type StationPose = {
  serial: string;
  database: Matrix3x4 | null;
  reported: Matrix3x4 | null;
};

export type StationStatus = StationPose & {
  connected: boolean | null;
  valid: boolean | null;
  standing?: Matrix3x4 | null;
  openhouse_uncertainty_mm: number | null;
  database_variance: number | null;
  origin: boolean;
};

type StationSource = "openhouse" | "database";

function available(value: number | null): value is number {
  return value != null && Number.isFinite(value) && value >= 0;
}

export function stationSource(alignment: Pick<Alignment, "station_source" | "stations">): StationSource {
  // Older cores only supplied per-station values. Even then keep one source
  // for the entire table, including stations with no estimate.
  return alignment.station_source ??
    (alignment.stations.some(s => available(s.openhouse_uncertainty_mm)) ? "openhouse" : "database");
}

const millimetres = new Intl.NumberFormat(locale, { maximumFractionDigits: 3 });
export function driverPose(station: StationStatus) {
  return station.connected === true && station.valid === true ? station.reported : null;
}

export function stationUncertainty(station: StationStatus, source: StationSource) {
  if (!driverPose(station)) return { text: "—", title: undefined };
  const estimate = source === "database";
  const value = estimate ? station.database_variance : station.openhouse_uncertainty_mm;
  if (!available(value)) return { text: msg("not_provided"), title: undefined };
  const mm = estimate ? Math.sqrt(value) * 1000 : value;
  return {
    text: mm > 0 && mm < 0.001 ? "< 0.001 mm" : (estimate ? msg("approx") : "") + millimetres.format(mm) + " mm",
    title: estimate ? msg("historical_variance_0_reference_only", value) : msg("raw_openhouse_value_0_mm", value),
  };
}

export type AnchorDetails = {
  target: string;
  anchor: string;
  format: string | null;
  revision: number;
  universe: string | null;
  origin: string | null;
  anchor_from_lighthouse: Matrix3x4 | null;
  center_m?: [number, number, number] | null;
  stations: (StationPose & { anchor_from_station?: Matrix3x4 | null })[];
  station_check?: {
    summary: string;
    rows: {
      serial: string;
      note: string;
      position_mm: number | null;
      angle_deg: number | null;
      exceeded: boolean;
    }[];
  };
};

export type Alignment = {
  enabled: boolean;
  external_active?: boolean;
  catalog_ready: boolean;
  cached: boolean;
  phase: keyof typeof alignmentPhases;
  message: string;
  devices: number;
  station_status_known: boolean;
  station_universe: string | null;
  station_source?: StationSource;
  online_stations: number;
  valid_stations: number;
  stations: StationStatus[];
  saved: number;
  applied: boolean;
  can_add: boolean;
  current?: { source: keyof typeof transformSources; transform: Matrix3x4; external?: boolean } | null;
  can_cancel: boolean;
  targets?: ManualTarget[];
  can_manual?: boolean;
  manual?: ManualCalibration;
  anchors: SpatialAnchor[];
  details?: AnchorDetails;
  position_error_mm: number | null;
  angle_error_deg: number | null;
};

export function alignmentPhase(alignment: Alignment) {
  if (!alignment.enabled) return "disabled";
  if (alignment.manual) return "manual";
  if (alignment.applied && alignment.phase === "conflict") return "active";
  // A local correction stays active even when the anchor catalog is unavailable.
  if (alignment.applied && !alignment.catalog_ready &&
      alignment.current?.source === "manual" &&
      ["syncing", "waiting", "error"].includes(alignment.phase)) return "active";
  return alignment.phase;
}

export type AlignmentChange =
  | { command: "set_alignment"; args: { enabled: boolean } }
  | { command: "manual_calibration"; args: { change: ManualChange } }
  | { command: "alignment_action"; args:
    | { action: "add" | "cancel" }
    | { action: "update" | "forget" | "delete" | "preview"; target: string }
    | { action: "rename"; target: string; name: string }
  };

export const codecs = [
  { value: "avc", name: "AVC", detail: "H.264" },
  { value: "hevc", name: "HEVC", detail: "H.265" },
] as const;

export const encoderPresets = [
  { value: 1, name: "P1", detail: msg("speed") },
  { value: 3, name: "P3", detail: msg("balanced") },
  { value: 5, name: "P5", detail: msg("quality_first") },
] as const;

export type Video = {
  // Fixed IPC fields select the VID4 layout. Scale does not describe the per-eye resolution.
  scale: number;
  foveated: boolean;
  quad_views: boolean;
  encoder?: "auto" | "nvenc" | "amf";
  legend_plus: boolean;
  outer: number;
  inner: number;
  codec: typeof codecs[number]["value"];
  preset: typeof encoderPresets[number]["value"];
  render_size: number;
  mbps: number;
};

const fusionLabels = {
  off: msg("inactive"),
  private: msg("private_mode_lacks_fusion"),
  no_hands: msg("hand_tracking_unavailable_at_startup"),
  missing: msg("no_controller_profile"),
  ambiguous: msg("skipped_conflicting_profile"),
  proxy_unavailable: msg("lighthouse_proxy_missing_or_conflicting"),
  stock_profile: msg("original_controller_bindings_without_gestures"),
  matched: msg("built_in_index_1_0_profile"),
  preset: msg("controller_preset_active"),
  unavailable: msg("preset_missing_standard_input"),
  learning: msg("learning_with_standard_input"),
  learned: msg("learned_profile_active"),
  incompatible: msg("incompatible_profile_standard_input"),
};
type FusionState = keyof typeof fusionLabels;

export type Lab = { flags: number; gaze_steps: number };
export const labDefaults: Readonly<Lab> = { flags: 1 | 2 | 8 | 16, gaze_steps: 1 };

export type Telemetry = {
  revision: number;
  samples: number;
  phase_samples: number;
  opaque_pct?: number;
  actual_mbps: number;
  tcp_rtt_ms: number | null;
  tcp_retrans_bytes: number | null;
  tcp_in_flight: number | null;
  receive_to_pred_p95_ms: number;
  pose_to_pred_p95_ms: number;
  send_p95_ms: number;
  encode_p95_ms: number;
  fresh_fps: number;
  xr_fps: number;
  reuse_pct: number;
  pose_jitter_pct: number;
  decode_left_ms: number;
  decode_right_ms: number;
  decode_p95_ms: number;
  pair_gap_p95_ms: number;
  backlog: number;
  received_gap_p95_ms: number;
  receive_to_pred_ms: number;
  pick_to_pred_ms: number;
  pose_to_pred_ms: number;
  phase_us: number;
  phase_spread_us: number;
};

export type Snapshot = Audio & {
  lab?: Lab;
  phase: string;
  peer: string | null;
  video: Video;
  private_steamvr?: boolean;
  index_fusion?: boolean;
  fusion_preset?: string;
  fusion_presets?: Device[];
  share_inputs: boolean;
  sharing_error: string | null;
  wireless_adb?: { automatic: boolean; busy: boolean; message: string | null; error: string | null } | null;
  alignment?: Alignment;
  gestures?: Gestures;
  dial?: Dial;
  face?: FaceReport;
  capture?: Capture;
  passthrough?: Passthrough;
  headset_setup?: HeadsetSetup;
  stream?: {
    address: string | null;
    private_steamvr?: boolean | null;
    steamvr_running?: boolean | null;
    index_fusion?: [FusionState, FusionState] | null;
    fusion_preset?: string | null;
    fusion_sources?: [number | null, number | null] | null;
    headset_input?: HeadsetInput | null;
    passthrough_supported?: boolean;
    projection_mode?: "native" | "calibrated" | "unavailable" | null;
    encoder_active?: "nvenc" | "amf" | null;
    active_video: Video | null;
    quad_mode: "stereo" | "fixed" | "gaze";
    hfov_deg: number | null;
    gaze_active: boolean;
    hands_enabled: boolean;
    hands_active: [boolean, boolean];
    vrs_supported: boolean;
    dynamic_supported: boolean;
    hevc_supported: boolean;
    video_error: string | null;
    error: string | null;
    frames: number;
    dropped: number;
    fps: number;
    encode_us: number;
    frame_event_active?: boolean;
    telemetry?: Telemetry | null;
    server_pid: number | null;
  } | null;
  devices: Device[];
  outputs: Device[];
  active_audio: Audio | null;
  audio_error: string | null;
  downlink_active: boolean;
  uplink_active: boolean;
};

export function steamVrExitReminder(snapshot: Snapshot | null) {
  return snapshot?.phase === "listening" && snapshot.stream?.steamvr_running === true
    ? msg("exit_steamvr_first") : "";
}

export function steamVrMode(snapshot: Snapshot | null) {
  const saved = snapshot?.private_steamvr ?? false;
  // A session survives a headset disconnect. Only the core knows whether
  // SteamVR has started and which environment it actually loaded.
  const active = snapshot?.stream?.private_steamvr ?? null;
  return { saved, active, pending: active !== null && active !== saved };
}

export function fusionOptions(snapshot: Snapshot) {
  // Only the core knows which controller profiles exist on this machine.
  const names = new Map([["off", msg("disable")], ["auto", msg("auto_detect")]]);
  for (const { id, name } of snapshot.fusion_presets ?? []) {
    if (id && name && !names.has(id)) names.set(id, name);
  }
  const saved = snapshot.fusion_preset;
  const unavailable = saved !== undefined && !names.has(saved);
  if (unavailable) names.set(saved, msg("unavailable_0", saved));
  return { names, unavailable };
}

export function fusionNote(snapshot: Snapshot) {
  const sides = snapshot.stream?.index_fusion;
  const [left, right] = sides?.map(s => fusionLabels[s] ?? msg("update_desktop_app")) ?? [];
  const result = left === right ? left : msg("left_0_right_1", left, right);
  const saved = snapshot.fusion_preset;
  if (saved !== undefined) {
    const active = snapshot.stream?.fusion_preset;
    if (active == null || (active === "off" && saved === "off")) return "";
    const { names, unavailable } = fusionOptions(snapshot);
    const current = names.get(active) ?? active;
    const note = msg("current_0_1", current, result && active !== "off" ? " · " + result : "");
    if (active === saved || unavailable) return note;
    return note + (saved === "off" ? msg("fusion_off_next_launch") : msg("next_launch_0", names.get(saved)));
  }
  if (!sides || (!snapshot.index_fusion && sides.every(s => s === "off"))) return "";
  const pending = (sides[0] !== "off") !== snapshot.index_fusion;
  return msg("current_0", result) + (pending ? msg("fusion_next_launch_0", snapshot.index_fusion ? msg("enable") : msg("disable")) : "");
}

// PVR1 fusion_sources is independent of the raw PICO hand tracking badges.
const sourceLabels = [
  msg("fusion_inactive"), msg("pico_hands"), msg("controller"), msg("no_tracking"),
  msg("controller_active_invalid_pose"), msg("registration_failed_using_hands"),
];

export function currentFusionSources(snapshot: Snapshot) {
  const stream = snapshot.stream;
  if (snapshot.phase !== "streaming" || !stream?.fusion_sources) return [];
  return stream.fusion_sources.flatMap((code, i) => {
    const state = stream.index_fusion?.[i];
    if (code === null || (state !== "matched" && state !== "preset" && state !== "learned" && state !== "stock_profile")) return [];
    const source = sourceLabels[code] ?? msg("unknown_source");
    return [{ hand: i === 0 ? msg("left") : msg("right"), source, tracked: code === 1 || code === 2 }];
  });
}

export const minMbps = 20;
export const maxMbps = 1000;
export const qualityLevels = [
  { name: msg("smooth"), size: 1728 },
  { name: msg("standard"), size: 1920 },
  { name: msg("high"), size: 2208 },
  { name: msg("ultra"), size: 2592 },
  { name: msg("ultra_hd"), size: 3120 },
  { name: msg("ultra_hd_alt"), size: 3480 },
  { name: msg("legend"), size: 4320 },
  { name: msg("legend_alt"), size: 5184 },
].map(({ name, size }) => ({
  name, size,
  outer: size < 3000 ? 60 : 40,
  color: size < 3000 ? size / 2 : 5 * size / 12,
}));

export function validBitrate(mbps: number): boolean {
  return Number.isInteger(mbps) && mbps >= minMbps && mbps <= maxMbps;
}

export function validVideo(v: Video): boolean {
  return v.legend_plus && v.foveated && typeof v.quad_views === "boolean"
    && (v.encoder === undefined || ["auto", "nvenc", "amf"].includes(v.encoder))
    && v.scale === 200 && v.inner === 100
    && codecs.some(codec => codec.value === v.codec)
    && encoderPresets.some(preset => preset.value === v.preset)
    && qualityLevels.some(level => level.size === v.render_size && level.outer === v.outer)
    && validBitrate(v.mbps);
}

export function videoChanged(a: Video, b: Video): boolean {
  return (a.encoder ?? "auto") !== (b.encoder ?? "auto") ||
    a.render_size !== b.render_size || a.mbps !== b.mbps ||
    a.codec !== b.codec || a.preset !== b.preset || a.quad_views !== b.quad_views;
}

export function applyingVideo(core: Snapshot): boolean {
  const stream = core.stream;
  const active = stream?.active_video;
  if (core.phase !== "streaming" || !active || stream.video_error) return false;
  const target = core.video;
  // An AVC fallback or an option deferred to the next session must not
  // keep the fast status poll running.
  const codec = stream.hevc_supported ? target.codec : "avc";
  return target.mbps !== active.mbps || target.preset !== active.preset ||
    (stream.dynamic_supported && (target.render_size !== active.render_size || codec !== active.codec));
}

// PPD describes SteamVR's recommended render target. The AADT colour area
// excludes alpha and padding on the AVC canvas.
export function picture({ size, color }: typeof qualityLevels[number], hfov?: number | null) {
  const measured = !!hfov && Number.isFinite(hfov) && hfov > 0 && hfov < 180;
  const degrees = measured ? hfov : 105;
  return {
    render: `${size} × ${size}`,
    color: `${color} × ${color}`,
    ppd: (size / degrees).toFixed(1),
    measured, degrees,
  };
}

export function gazeStatus(stream: Snapshot["stream"]): string {
  if (!stream?.active_video) return msg("no_headset");
  // The game's per-frame foveation request can differ from sensor availability.
  if (stream.active_video.quad_views) return stream.gaze_active ? msg("eyes_ready") : msg("no_gaze_data");
  return stream.gaze_active ? msg("follow_gaze") : msg("no_gaze_fixed_center");
}

export function preferences(s: Snapshot): Audio {
  const { downlink, uplink, device_id, output_id, mic_source } = s;
  return { downlink, uplink, device_id, output_id, mic_source };
}

export function changed(a: Audio, b: Audio): boolean {
  return a.downlink !== b.downlink || a.uplink !== b.uplink || a.device_id !== b.device_id
    || a.output_id !== b.output_id || a.mic_source !== b.mic_source;
}

export function hasDevice(devices: Device[] | undefined, id: string | null): boolean {
  return !!id && !!devices?.some(d => d.id === id);
}

export function canApply(s: Snapshot | null, audio: Audio): boolean {
  if (!s || !changed(s, audio) || !Object.hasOwn(micSources, audio.mic_source)) return false;
  // A missing saved endpoint must never prevent editing the other direction
  // or disabling a route. Only a new selection or activation needs a match.
  if (audio.device_id !== s.device_id && audio.device_id && !hasDevice(s.devices, audio.device_id)) return false;
  if (audio.uplink && !s.uplink && !hasDevice(s.devices, audio.device_id)) return false;
  if (audio.output_id && (audio.output_id !== s.output_id || (audio.downlink && !s.downlink))
    && !hasDevice(s.outputs, audio.output_id)) return false;
  return !audio.uplink || !!audio.device_id;
}

type Direction = "downlink" | "uplink";

export function pendingAudio(s: Snapshot, key: Direction): boolean {
  const active = s.active_audio;
  if (!active || !s[key]) return false;
  return !active[key] || (key === "downlink"
    ? active.output_id !== s.output_id
    : active.device_id !== s.device_id || active.mic_source !== s.mic_source);
}

export function direction(s: Snapshot | null, key: Direction): string {
  if (!s) return msg("status_unknown");
  if (key === "downlink" ? s.downlink_active : s.uplink_active) return msg("active");
  if (!s[key]) return msg("off");
  if (key === "uplink" && !hasDevice(s.devices, s.device_id)) return msg("device_unavailable");
  if (key === "downlink" && s.output_id && !hasDevice(s.outputs, s.output_id)) return msg("device_unavailable");
  if (pendingAudio(s, key)) return msg("on_reconnect");
  return s.active_audio ? msg("not_transmitting") : msg("awaiting_connection");
}

// Each direction can start or stop independently. Until a new connection
// picks up a saved change, show the endpoint and mode actually in use.
export function audioSummary(s: Snapshot) {
  const output = s.downlink_active && s.active_audio ? s.active_audio : s;
  const input = s.uplink_active && s.active_audio ? s.active_audio : s;
  return {
    output: output.output_id
      ? s.outputs.find(d => d.id === output.output_id)?.name ?? msg("device_unavailable")
      : msg("system_default_output"),
    input: input.device_id
      ? s.devices.find(d => d.id === input.device_id)?.name ?? msg("device_unavailable")
      : s.devices.length ? msg("none_selected") : msg("no_virtual_mic"),
    mode: micSources[input.mic_source],
  };
}

export const phases: Record<string, [string, string]> = {
  idle: [msg("service_off"), msg("use_only_on_a_trusted_lan")],
  listening: [msg("waiting_for_headset"), msg("select_this_pc_on_the_headset")],
  connected: [msg("headset_connected"), msg("starting_steamvr")],
  streaming: [msg("streaming"), msg("headset_connected")],
  reconnecting: [msg("headset_on_standby"), msg("waiting_for_headset_to_reconnect")],
  stopping: [msg("stopping_stream"), msg("closing_steamvr")],
  error: [msg("stream_ended"), msg("check_device_connection")],
};
