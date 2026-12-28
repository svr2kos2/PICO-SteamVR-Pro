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

export const codecs = [
  { value: "avc", name: "AVC", detail: "H.264" },
  { value: "hevc", name: "HEVC", detail: "H.265" },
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
  legend_plus: boolean;
  outer: number;
  inner: number;
  codec: typeof codecs[number]["value"];
  preset: typeof encoderPresets[number]["value"];
  render_size: number;
  mbps: number;
};

export type Snapshot = Audio & {
  phase: string;
  peer: string | null;
  video: Video;
  private_steamvr?: boolean;
  share_inputs: boolean;
  sharing_error: string | null;
  gestures?: Gestures;
  stream?: {
    address: string | null;
    private_steamvr?: boolean | null;
    active_video: Video | null;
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
    server_pid: number | null;
  } | null;
  devices: Device[];
  outputs: Device[];
  active_audio: Audio | null;
  audio_error: string | null;
  downlink_active: boolean;
  uplink_active: boolean;
};

export function steamVrMode(snapshot: Snapshot | null) {
  const saved = snapshot?.private_steamvr ?? false;
  // A session can survive a short disconnect. Only the core knows whether
  // SteamVR has started and which environment it actually loaded.
  const active = snapshot?.stream?.private_steamvr ?? null;
  return { saved, active, pending: active !== null && active !== saved };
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
  return v.legend_plus && v.foveated && !v.quad_views
    && v.scale === 200 && v.inner === 100
    && codecs.some(codec => codec.value === v.codec)
    && encoderPresets.some(preset => preset.value === v.preset)
    && qualityLevels.some(level => level.size === v.render_size && level.outer === v.outer)
    && validBitrate(v.mbps);
}

export function videoChanged(a: Video, b: Video): boolean {
  return a.render_size !== b.render_size || a.mbps !== b.mbps ||
    a.codec !== b.codec || a.preset !== b.preset;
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
  if (!stream?.active_video) return "未连接头显";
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

export const phases: Record<string, [string, string]> = {
  idle: ["串流服务已关闭", "开启服务后，头显就能在同一局域网内发现这台电脑。"],
  listening: ["等待头显连接", "请先退出 SteamVR，再在头显端选择这台电脑。"],
  connected: ["正在启动 SteamVR", "已收到头显位姿，正在等待第一帧。"],
  streaming: ["正在串流", "关闭控制面板不会中断串流。"],
  reconnecting: ["等待重新连接", "请用同一台头显重新连接，30 秒后将重新等待新会话。"],
  stopping: ["正在停止串流", "正在关闭本次启动的 SteamVR。"],
  error: ["串流已结束", "请检查设备连接后重试。"],
};
