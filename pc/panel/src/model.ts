export type Audio = {
  downlink: boolean;
  uplink: boolean;
  device_id: string | null;
};

export type Snapshot = Audio & {
  phase: string;
  peer: string | null;
  devices: { id: string; name: string }[];
  downlink_active: boolean;
  uplink_active: boolean;
};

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
  idle: ["核心已就绪", "当前没有运行中的串流会话。"],
  listening: ["等待头显连接", "请在同一局域网的头显中打开串流客户端。"],
  connected: ["头显已连接", "正在等待串流开始。"],
  streaming: ["正在串流", "关闭控制面板不会中断串流。"],
};
