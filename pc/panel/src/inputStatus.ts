import type { FaceReport, Gestures, Snapshot } from "./model";

export type InputUpdate = {
  peer: string | null;
  fusion_sources: [number | null, number | null] | null;
  controller_buttons: [number | null, number | null];
  headset_buttons: number | null;
  dial_turn?: -1 | 0 | 1 | null;
  passthrough_pct?: number | null;
  arm_only?: boolean;
  arm_active?: boolean | null;
  arm_unavailable?: boolean | null;
  passthrough_shown?: boolean | null;
  gaze_sampling?: boolean | null;
  hands_active: [boolean, boolean];
  gaze_active: boolean;
  gestures: [string, number, number][];
  face: FaceReport | null;
};

const controllerKeys = ["A", "B", "扳机", "握把", "摇杆", "触控板", "系统", "菜单", "X", "Y", "其他"];
const headsetKeys = ["AI", "旋钮", "音量 +", "音量 −"];

export function keys(mask: number | null | undefined, headset = false) {
  if (mask == null) return null;
  return (headset ? headsetKeys : controllerKeys).filter((_, i) => mask & (1 << i));
}

export function handStatus(stream: NonNullable<Snapshot["stream"]>, input: InputUpdate | null, side: number) {
  const source = (input ? input.fusion_sources : stream.fusion_sources)?.[side];
  const physical = source === 2 || source === 4;
  const seen = (input?.hands_active ?? stream.hands_active)?.[side];
  const fallback = seen ? "PICO 手追" : stream.hands_enabled ? "未追踪" : "手追未启用";
  const label = source === 4 ? "手柄 · 位姿无效" :
    source === 2 ? "实体手柄" : source === 1 ? "PICO 手追" :
    source === 3 ? "未追踪" : source === 0 ? "融合未激活" :
    source === 5 && seen ? "手追 · 已回退" :
    source != null && source !== 5 ? "未知来源" : fallback;
  return {
    label, physical, tracked: source === 1 || source === 2 || ((source == null || source === 5) && !!seen),
    buttons: physical ? keys(input?.controller_buttons[side]) : null,
  };
}

export function faceSummary(face?: FaceReport | null) {
  if (!face) return "未回报";
  if (face.state !== "tracking") return {
    off: "已关闭", disconnected: "未连接", not_negotiated: "本次不可用", waiting: "等待确认",
    permission: "需授权", unsupported: "不支持", unfocused: "已失焦", lost: "追踪中断",
  }[face.state];
  if (face.settings.output === "paused") return "已暂停输出";
  switch (face.route) {
    case "native": return "原生 · 102 通道";
    case "parameters": return face.parameter_count == null ? "avatar v2" : "v2 · " + face.parameter_count + " 个参数";
    case "eyes": return "仅眼动";
    case "external": return "转发至 VRCFT";
    case "error": return "输出失败";
    case "waiting": return "等待 VRChat";
    default: return "正在采集";
  }
}

export function gestureStatus(gestures: Gestures | undefined, input: InputUpdate | null) {
  // Preserve output order during release, even when multiple outputs have the same name.
  const items: { id: string; side: number | null; label: string; released: boolean }[] = [];
  for (const module of gestures?.modules ?? []) {
    if (!module.enabled || module.error) continue;
    const masks = input?.gestures.find(([id]) => id === module.id);
    module.outputs.forEach((out, i) => {
      // The built-ins expose analog companions even when no pinch is held.
      if ((module.id === "psvrp.index" || module.id === "psvrp.middle") && out.kind !== "button") return;
      const held = !!(masks && (masks[1] & (1 << i)));
      const recent = input ? masks && (masks[2] & (1 << i)) : out.active;
      if (!held && !recent) return;
      const side = out.name.startsWith("左手") ? 0 : out.name.startsWith("右手") ? 1 : null;
      items.push({ id: module.id + ":" + i, side, label: out.name.replace(/^[左右]手/, "") || out.name, released: !held });
    });
  }
  return items;
}
