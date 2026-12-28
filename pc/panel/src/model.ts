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

export type Video = {
  // Fixed IPC fields select the VID4 layout. Scale does not describe the per-eye resolution.
  scale: number;
  foveated: boolean;
  quad_views: boolean;
  legend_plus: boolean;
  outer: number;
  inner: number;
  preset: number;
  mbps: number;
};

export type Snapshot = Audio & {
  phase: string;
  peer: string | null;
  video: Video;
  peripheral_vrs: boolean;
  share_inputs: boolean;
  sharing_error: string | null;
  stream?: {
    address: string | null;
    active_video: Video | null;
    hfov_deg: number | null;
    gaze_active: boolean;
    vrs_supported: boolean;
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

export const minMbps = 20;
export const maxMbps = 1000;

export function validBitrate(mbps: number): boolean {
  return Number.isInteger(mbps) && mbps >= minMbps && mbps <= maxMbps;
}

export function validVideo(v: Video): boolean {
  return v.legend_plus && v.foveated && !v.quad_views
    && v.scale === 200 && v.inner === 100 && v.outer === 40 && v.preset === 1
    && validBitrate(v.mbps);
}

export function videoChanged(a: Video, b: Video): boolean {
  return a.mbps !== b.mbps;
}

// The reference grid and visible colour area stay fixed even when the AVC
// frame has extra rows for auxiliary data or padding.
export function picture(hfov?: number | null) {
  const measured = !!hfov && Number.isFinite(hfov) && hfov > 0 && hfov < 180;
  const degrees = measured ? hfov : 105;
  const reference = 5184;
  return {
    render: `${reference} × ${reference}`,
    color: "2160 × 2160",
    ppd: (reference / degrees).toFixed(1),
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
