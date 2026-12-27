export type Audio = {
  downlink: boolean;
  uplink: boolean;
  device_id: string | null;
};

export type Video = {
  // On disk and over IPC, each step is half a percent. Preserve old values.
  scale: number;
  foveated: boolean;
  quad_views: boolean;
  outer: number;
  inner: number;
  preset: number;
  mbps: number;
};

export type Snapshot = Audio & {
  phase: string;
  peer: string | null;
  video: Video;
  share_inputs: boolean;
  sharing_error: string | null;
  stream?: {
    address: string | null;
    active_video: Video | null;
    hfov_deg: number | null;
    gaze_active: boolean;
    quad_mode?: "stereo" | "fixed" | "gaze";
    error: string | null;
    frames: number;
    dropped: number;
    fps: number;
    encode_us: number;
    server_pid: number | null;
  } | null;
  devices: { id: string; name: string }[];
  downlink_active: boolean;
  uplink_active: boolean;
};

export const sampling = [
  { key: "inner", title: "中心采样", min: 75, max: 100 },
  { key: "outer", title: "外围采样", min: 25, max: 67 },
] as const;
export const presets = [
  { id: 1, label: "速度" },
  { id: 3, label: "均衡" },
  { id: 5, label: "质量" },
];

export function validBitrate(mbps: number): boolean {
  return Number.isInteger(mbps) && mbps >= 10 && mbps <= 500;
}

export function validVideo(v: Video): boolean {
  return v.scale >= 50 && v.scale <= 400 && v.scale % 5 === 0
    && (!v.quad_views || v.foveated)
    && sampling.every(({ key, min, max }) => Number.isInteger(v[key]) && v[key] >= min && v[key] <= max)
    && presets.some(option => option.id === v.preset)
    && validBitrate(v.mbps);
}

export function videoChanged(a: Video, b: Video): boolean {
  return a.scale !== b.scale || a.foveated !== b.foveated || a.quad_views !== b.quad_views
    || a.outer !== b.outer || a.inner !== b.inner || a.preset !== b.preset || a.mbps !== b.mbps;
}

// The encoder first rounds each eye's render target, then independently
// rounds each packed axis. The wire video is a side-by-side stereo image.
export function picture(video: Video, hfov?: number | null) {
  const percent = video.scale / 2;
  const width = Math.round(3840 * percent / 800) * 8;
  const height = Math.round(3552 * percent / 800) * 8;
  const outer = video.outer === 33 ? 333 : video.outer === 67 ? 667 : video.outer * 10;
  const packed = (size: number) => video.foveated
    ? Math.round(size * (video.inner * 10 + 3 * outer) / 32000) * 8
    : size;
  const encodedWidth = packed(width);
  const encodedHeight = packed(height);
  const measured = !!hfov && Number.isFinite(hfov) && hfov > 0 && hfov < 180;
  const degrees = measured ? hfov : 105;
  return {
    render: `${width} × ${height}`,
    video: `${Math.min(encodedWidth, 3840) * 2} × ${Math.min(encodedHeight, 3552)}`,
    capped: encodedWidth > 3840 || encodedHeight > 3552,
    ppd: (width / degrees).toFixed(1),
    measured, degrees,
  };
}

export function gazeStatus(stream: Snapshot["stream"]): string {
  if (!stream?.active_video) return "未连接头显";
  const { foveated, quad_views } = stream.active_video;
  if (quad_views) {
    // The encoder can use a fixed focus even with a live gaze feed.
    if (stream.quad_mode === "fixed") return "四视图 · 固定中心";
    if (stream.quad_mode === "gaze") return "四视图 · 眼动跟随";
    return stream.gaze_active ? "双眼 · 眼动跟随" : "双眼 · 固定中心";
  }
  if (stream.gaze_active) return foveated ? "眼动跟随" : "眼动有效";
  return foveated ? "暂无眼动数据 · 固定中心" : "暂无眼动数据";
}

export function preferences(s: Snapshot): Audio {
  return { downlink: s.downlink, uplink: s.uplink, device_id: s.device_id };
}

export function changed(a: Audio, b: Audio): boolean {
  return a.downlink !== b.downlink || a.uplink !== b.uplink || a.device_id !== b.device_id;
}

export function hasDevice(s: Snapshot | null, id: string | null): boolean {
  return !!id && !!s && s.devices.some(d => d.id === id);
}

export function canApply(s: Snapshot | null, audio: Audio): boolean {
  if (!s || !changed(s, audio)) return false;
  // Keep a missing, previously configured input when only playback is changed.
  if (s.device_id === audio.device_id && s.uplink === audio.uplink) return true;
  if (s.device_id !== audio.device_id && audio.device_id && !hasDevice(s, audio.device_id)) return false;
  return !audio.uplink || hasDevice(s, audio.device_id);
}

export function direction(s: Snapshot | null, key: "downlink" | "uplink"): string {
  if (!s) return "状态未知";
  if (key === "downlink" ? s.downlink_active : s.uplink_active) return "传输中";
  if (!s[key]) return "已关闭";
  if (key === "uplink" && !hasDevice(s, s.device_id)) return "设备不可用";
  return "已开启 · 未传输";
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
