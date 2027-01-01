export const micSources = {
  UNPROCESSED: "原始采集",
  VOICE_COMMUNICATION: "语音通话",
  VOICE_RECOGNITION: "语音识别",
  MIC: "普通麦克风",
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
  button: "按键",
  trigger: "扳机",
  joystick: "摇杆",
  trackpad: "触控板",
  pose: "位姿",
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
  parameter_count?: number | null;
};

export type FaceSample = { blob: number[]; pitch: number; yaw: number };

export function faceStatus(face: FaceReport) {
  switch (face.state) {
    case "off": return "已关闭面部采集和输出";
    case "disconnected": return "等待头显连接，首次使用请按头显系统提示授权";
    case "not_negotiated": return "本次连接不支持面部追踪，请更新电脑和头显应用，再从头显连接页重新连接";
    case "waiting": return "等待头显确认";
    case "permission": return "请在头显允许面部追踪和录音权限，再重新连接";
    case "unsupported": return "头显不支持面部追踪，或追踪器启动失败";
    case "unfocused": return "头显应用已失焦，请返回串流画面";
    case "lost": return "追踪已中断，等待头显恢复";
    case "tracking": break;
  }
  if (face.settings.output === "paused") return "已暂停输出，仍在采集并可预览";
  switch (face.route) {
    case "none": return "正在采集，尚未输出";
    case "waiting": return "等待 VRChat，请开启 OSC 并加载 avatar";
    case "native": return "正在向 VRChat 发送原生面捕";
    case "parameters": return "正在向 VRChat 发送 avatar v2 参数";
    case "eyes": return "avatar 未启用完整面捕，未发现兼容的 v2 参数，仅发送原生眼动";
    case "external": return "正在转发至本机 VRCFT 端口";
    case "error": return "发送失败，请检查本机输出程序";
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
  gaze_sampling?: boolean | null;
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
  adb: "请连接 ADB 同步手臂透视",
  unmatched: "未匹配到头显，手臂透视未同步",
  runtime: "当前无法使用手臂透视",
  unsupported: "头显应用不支持手臂透视",
  error: "手臂透视同步失败",
};

const armWarnings = {
  adb: "手臂透视配置与电脑设置不一致。未通过 ADB 连接这台头显，无法修改。连接后会自动同步。",
  unmatched: "无法匹配头显，手臂透视配置未同步。请重新连接串流。",
  runtime: "当前头显无法使用手臂透视，仍可使用全景透视。",
  unsupported: "当前头显应用不支持手臂透视，请更新后重新连接。",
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
    else if (setup?.arm_sync_busy) armStatus = "正在通过 ADB 同步…";
    else if (setup?.arm_sync_pending) armStatus = "等待头显确认…";
    else if (!report) armStatus = wantArms ? "等待头显回报…" : "";
    else if (!flagsReady) {
      // Only the core knows whether the matching ADB transport was absent.
      // A null field alone cannot distinguish an unreadable key from an empty value.
      if (setup?.arm_sync_needs_adb) armIssue = "adb";
      else if (flags.some(f => report[f.field] != null && report[f.field] !== f.expected)) {
        if (missingSession(setup)) armIssue = "unmatched";
        else armStatus = "正在同步…";
      } else armStatus = "头显尚未确认";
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
  const selected = snapshot.passthrough?.projection_correction ? "透视投影" : "头显原始投影";
  if (mode === "unavailable") return { warning: true, text: "透视投影不可用，驱动正在使用头显原始投影。" };
  if (mode !== "native" && mode !== "calibrated") return { warning: false, text: `已选${selected}，等待驱动回报。` };
  const active = mode === "calibrated" ? "透视投影" : "头显原始投影";
  const prefix = active === selected ? "" : `已选${selected}，`;
  return { warning: false, text: `${prefix}驱动正在使用${active}。` };
}

// The PC owns saved preferences. Live subscriptions may lag after a reconnect or while paused.
export const captureOptions = [
  { bit: 16, name: "旋转控制" }, { bit: 1, name: "拦截 AI 键" },
  { bit: 2, name: "拦截旋钮按下" }, { bit: 4, name: "拦截音量 +" }, { bit: 8, name: "拦截音量 −" },
] as const;

export function captureStatus(input: HeadsetInput | null | undefined, streaming: boolean) {
  if (!streaming) return "等待头显连接";
  if (!input) return "未连接头显输入";
  if (!input.live) return "头显输入已中断";
  if (input.paused) return "本次接管已暂停";
  if (!input.authorized) return "等待无障碍授权";
  if (!input.bound) return "等待输入服务";
  if (!input.focused) return "等待串流回到前台";
  if (!input.rotating && !input.intercept && !input.navigation) return input.settings || input.home ? "等待接管" : "由系统控制";
  return input.navigation ? "已拦截系统菜单" : "系统菜单可用";
}

export const alignmentPhases = {
  external: "外部校准生效", paused: "已暂停",
  disabled: "已关闭", waiting: "等待就绪", ready: "已就绪",
  creating: "正在创建锚点", applying: "正在应用变换",
  conflict: "锚点冲突", deleting: "正在删除锚点", syncing: "正在同步锚点",
  previewing: "正在请求预览",
  active: "已对齐", blocked: "暂时不可用", error: "对齐失败", manual: "手动校准中",
} as const;

export const transformSources = {
  external: "外部校准",
  identity: "单位变换", anchor: "空间锚点", manual: "手动校准",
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

const millimetres = new Intl.NumberFormat("zh-CN", { maximumFractionDigits: 3 });
export function driverPose(station: StationStatus) {
  return station.connected === true && station.valid === true ? station.reported : null;
}

export function stationUncertainty(station: StationStatus, source: StationSource) {
  if (!driverPose(station)) return { text: "—", title: undefined };
  const estimate = source === "database";
  const value = estimate ? station.database_variance : station.openhouse_uncertainty_mm;
  if (!available(value)) return { text: "未提供", title: undefined };
  const mm = estimate ? Math.sqrt(value) * 1000 : value;
  return {
    text: mm > 0 && mm < 0.001 ? "< 0.001 mm" : (estimate ? "约 " : "") + millimetres.format(mm) + " mm",
    title: estimate ? `数据库历史方差原值（variance） ${value}，仅供参考` : `OpenHouse 原值 ${value} mm`,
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

export function overviewAlignment(state?: Alignment, privateMode = false) {
  if (!state?.enabled) return null;
  if (privateMode) return { label: "暂不可用", tone: "warning", detail: "私有 SteamVR 实例不支持空间对齐" };

  const phase = alignmentPhase(state);
  const external = phase === "external" || state.external_active || state.current?.external;
  const issue = ["conflict", "blocked", "error"].includes(state.phase);
  const detail = [
    external && "其他驱动的校准正在生效，PSVRP 已暂停自动对齐和手动校准。",
    state.message,
    issue && state.applied && "当前校准仍然生效。",
  ].filter(Boolean).join("\n");
  if (issue && state.applied) return { label: "已校准", tone: "warning", detail };
  if (issue) return { label: alignmentPhases[state.phase], tone: "warning", detail };
  if (external) return { label: alignmentPhases.external, tone: "external", detail };
  if (phase === "active") return { label: "已校准", tone: "online", detail };
  if (phase === "ready" || phase === "waiting") {
    const label = !state.devices ? "等待设备" : phase === "ready" ? "待校准" : "等待就绪";
    return { label, tone: "pending", detail };
  }
  return { label: alignmentPhases[phase] ?? "状态未知", tone: "pending", detail };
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
  { value: "avc", family: "avc", ten: false, planar: false, name: "AVC", detail: "H.264" },
  { value: "hevc", family: "hevc", ten: false, planar: false, name: "HEVC", detail: "H.265" },
  { value: "av1", family: "av1", ten: false, planar: false, name: "AV1", detail: "NVENC" },
  { value: "hevc10", family: "hevc", ten: true, planar: false, name: "HEVC 10-bit", detail: "4:2:0" },
  { value: "av1_10", family: "av1", ten: true, planar: false, name: "AV1 10-bit", detail: "4:2:0" },
  { value: "hevc444_8", family: "hevc", ten: false, planar: true, name: "HEVC 8-bit 全色度", detail: "分区打包" },
  { value: "hevc444", family: "hevc", ten: true, planar: true, name: "HEVC 10-bit 全色度", detail: "分区打包" },
  { value: "av1_444_8", family: "av1", ten: false, planar: true, name: "AV1 8-bit 全色度", detail: "分区打包" },
  { value: "av1_444_10", family: "av1", ten: true, planar: true, name: "AV1 10-bit 全色度", detail: "分区打包" },
] as const;

export const encoderPresets = [
  { value: 1, name: "P1", detail: "速度优先" },
  { value: 3, name: "P3", detail: "均衡" },
  { value: 5, name: "P5", detail: "质量优先" },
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
  off: "未开启",
  private: "私有实例不支持融合",
  no_hands: "启动时手追不可用",
  missing: "未找到可用的手柄配置",
  ambiguous: "配置冲突，已跳过",
  proxy_unavailable: "Lighthouse 代理缺失或与当前驱动设置冲突",
  stock_profile: "已匹配，沿用手柄原版配置，未合并手势绑定",
  matched: "已启用 Index 1.0 内置配置",
  preset: "已启用手柄预设",
  unavailable: "预设已不可用，保留普通输入",
  learning: "正在学习手柄输入，保留普通输入",
  learned: "已启用学习配置",
  incompatible: "学习配置与本机资源不兼容，保留普通输入",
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
    listen_port?: number | null;
    peer_port?: number | null;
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
    last_hfov_deg?: number | null;
    gaze_active: boolean;
    hands_enabled: boolean;
    hands_active: [boolean, boolean];
    vrs_supported: boolean;
    dynamic_supported: boolean;
    hevc_supported: boolean;
    av1_supported?: boolean;
    ten_bit_supported?: boolean;
    expanded_planar_supported?: boolean;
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
    ? "请先退出 SteamVR" : "";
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
  const names = new Map([["off", "关闭"], ["auto", "自动识别"]]);
  for (const { id, name } of snapshot.fusion_presets ?? []) {
    if (id && name && !names.has(id)) names.set(id, name);
  }
  const saved = snapshot.fusion_preset;
  const unavailable = saved !== undefined && !names.has(saved);
  if (unavailable) names.set(saved, `不可用（${saved}）`);
  return { names, unavailable };
}

export function fusionNote(snapshot: Snapshot) {
  const sides = snapshot.stream?.index_fusion;
  const [left, right] = sides?.map(s => fusionLabels[s] ?? "请更新桌面程序") ?? [];
  const result = left === right ? left : `左手${left}，右手${right}`;
  const saved = snapshot.fusion_preset;
  if (saved !== undefined) {
    const active = snapshot.stream?.fusion_preset;
    if (active == null || (active === "off" && saved === "off")) return "";
    const { names, unavailable } = fusionOptions(snapshot);
    const current = names.get(active) ?? active;
    const note = `本次启动 · ${current}${result && active !== "off" ? " · " + result : ""}。`;
    if (active === saved || unavailable) return note;
    return note + (saved === "off" ? "下次启动将关闭融合。" : `下次启动将使用「${names.get(saved)}」。`);
  }
  if (!sides || (!snapshot.index_fusion && sides.every(s => s === "off"))) return "";
  const pending = (sides[0] !== "off") !== snapshot.index_fusion;
  return `本次启动 · ${result}。` + (pending ? `下次启动将${snapshot.index_fusion ? "开启" : "关闭"}融合。` : "");
}

// PVR1 fusion_sources is independent of the raw PICO hand tracking badges.
const sourceLabels = [
  "融合未激活", "PICO 手追", "实体手柄", "暂无有效追踪",
  "实体手柄已接管输入，位姿无效", "注册失败，已回退普通手追",
];

export function currentFusionSources(snapshot: Snapshot) {
  const stream = snapshot.stream;
  if (snapshot.phase !== "streaming" || !stream?.fusion_sources) return [];
  return stream.fusion_sources.flatMap((code, i) => {
    const state = stream.index_fusion?.[i];
    if (code === null || (state !== "matched" && state !== "preset" && state !== "learned" && state !== "stock_profile")) return [];
    const source = sourceLabels[code] ?? "未知来源";
    return [{ hand: i === 0 ? "左手" : "右手", source, tracked: code === 1 || code === 2 }];
  });
}

export const minMbps = 20;
export const maxMbps = 1000;
export const qualityLevels = [
  { name: "流畅", size: 1728 },
  { name: "标清", size: 1920 },
  { name: "高清", size: 2208 },
  { name: "超清", size: 2592 },
  { name: "超高清", size: 3120 },
  { name: "超高清+", size: 3480 },
  { name: "传奇", size: 4320 },
  { name: "传奇+", size: 5184 },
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
    && (!codecMode(v.codec).planar || v.render_size <= 3120)
    && encoderPresets.some(preset => preset.value === v.preset)
    && qualityLevels.some(level => level.size === v.render_size && level.outer === v.outer)
    && validBitrate(v.mbps);
}

export function videoChanged(a: Video, b: Video): boolean {
  return (a.encoder ?? "auto") !== (b.encoder ?? "auto") ||
    a.render_size !== b.render_size || a.mbps !== b.mbps ||
    a.codec !== b.codec || a.preset !== b.preset || a.quad_views !== b.quad_views;
}

export function codecMode(codec: Video["codec"]) {
  return codecs.find(c => c.value === codec)!;
}

export function codecFor(family: typeof codecs[number]["family"], ten: boolean, planar: boolean): Video["codec"] {
  if (family === "avc") return "avc";
  return codecs.find(c => c.family === family && c.ten === ten && c.planar === planar)!.value;
}

export function sessionCodec(codec: Video["codec"], stream: NonNullable<Snapshot["stream"]>) {
  if (!stream.hevc_supported) return "avc";
  const amd = stream.active_video?.encoder === "amf";
  const { family, ten, planar } = codecMode(codec);
  if (family === "av1" && (amd || !stream.av1_supported)) return "hevc";
  if (amd || !stream.ten_bit_supported) return family;
  return codecFor(family, ten, planar && (codec === "hevc444" || !!stream.expanded_planar_supported));
}

export function applyingVideo(core: Snapshot): boolean {
  const stream = core.stream;
  const active = stream?.active_video;
  if (core.phase !== "streaming" || !active || stream.video_error) return false;
  const target = core.video;
  // An AVC fallback or an option deferred to the next session must not
  // keep the fast status poll running.
  const codec = sessionCodec(target.codec, stream);
  return target.mbps !== active.mbps || target.preset !== active.preset ||
    (stream.dynamic_supported && (target.render_size !== active.render_size || codec !== active.codec));
}

// PPD describes SteamVR's recommended render target. The AADT colour area
// excludes alpha and padding on the AVC canvas.
export function picture({ size, color }: typeof qualityLevels[number], hfov?: number | null, lastHfov?: number | null) {
  const valid = (fov?: number | null): fov is number => typeof fov === "number" && fov > 0 && fov < 180;
  const [degrees, source] = valid(hfov) ? [hfov, "水平视场"] as const
    : valid(lastHfov) ? [lastHfov, "上次视场"] as const : [95, "参考视场"] as const;
  return {
    render: `${size} × ${size}`,
    color: `${color} × ${color}`,
    ppd: (size / degrees).toFixed(1),
    source, degrees,
  };
}

export function gazeIndicator(active: boolean, sampling?: boolean | null) {
  if (sampling === false) return { label: "眼动已停止", color: "stopped" };
  return active ? { label: "眼动正在捕获", color: "online" } : { label: "眼动无数据", color: "waiting" };
}

export function gazeStatus(stream: Snapshot["stream"]): string {
  if (!stream?.active_video) return "未连接头显";
  // The game's per-frame foveation request can differ from sensor availability.
  const gaze = gazeIndicator(stream.gaze_active, stream.headset_input?.gaze_sampling);
  if (stream.active_video.quad_views || gaze.color === "stopped") return gaze.label;
  return stream.gaze_active ? "眼动跟随" : "暂无眼动数据 · 固定中心";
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
  if (!s) return "状态未知";
  if (key === "downlink" ? s.downlink_active : s.uplink_active) return "传输中";
  if (!s[key]) return "已关闭";
  if (key === "uplink" && !hasDevice(s.devices, s.device_id)) return "设备不可用";
  if (key === "downlink" && s.output_id && !hasDevice(s.outputs, s.output_id)) return "设备不可用";
  if (pendingAudio(s, key)) return "下次连接生效";
  return s.active_audio ? "未传输" : "等待连接";
}

// Each direction can start or stop independently. Until a new connection
// picks up a saved change, show the endpoint and mode actually in use.
export function audioSummary(s: Snapshot) {
  const output = s.downlink_active && s.active_audio ? s.active_audio : s;
  const input = s.uplink_active && s.active_audio ? s.active_audio : s;
  return {
    output: output.output_id
      ? s.outputs.find(d => d.id === output.output_id)?.name ?? "设备不可用"
      : "系统默认播放设备",
    input: input.device_id
      ? s.devices.find(d => d.id === input.device_id)?.name ?? "设备不可用"
      : s.devices.length ? "未选择" : "未检测到虚拟麦克风",
    mode: micSources[input.mic_source],
  };
}

export const phases: Record<string, [string, string]> = {
  idle: ["串流服务已关闭", "仅在可信局域网开启"],
  listening: ["等待头显连接", "在头显上选择这台电脑"],
  connected: ["头显已连接", "正在启动 SteamVR"],
  streaming: ["正在串流", "头显已连接"],
  reconnecting: ["头显待机", "等待头显重新连接"],
  stopping: ["正在停止串流", "正在关闭 SteamVR"],
  error: ["串流已结束", "请检查设备连接"],
};
