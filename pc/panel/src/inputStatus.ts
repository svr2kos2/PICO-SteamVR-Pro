import { msg } from "./i18n.ts";
import type { FaceReport, Gestures, Snapshot } from "./model";

export type InputUpdate = {
  peer: string | null;
  fusion_sources: [number | null, number | null] | null;
  controller_buttons: [number | null, number | null];
  headset_buttons: number | null;
  dial_turn?: -1 | 0 | 1 | null;
  passthrough_pct?: number | null;
  arm_only?: boolean;
  room_only?: boolean;
  arm_active?: boolean | null;
  arm_unavailable?: boolean | null;
  passthrough_shown?: boolean | null;
  gaze_sampling?: boolean | null;
  xr_focused?: boolean | null;
  hands_active: [boolean, boolean];
  gaze_active: boolean;
  gestures: [string, number, number][];
  face: FaceReport | null;
};

const controllerKeys = () => ["A", "B", msg("trigger"), msg("grip"), msg("stick"), msg("touchpad"), msg("system_key"), msg("menu_key"), "X", "Y", msg("other_key")];
const headsetKeys = () => ["AI", msg("dial_key"), msg("volume_plus"), msg("volume_minus")];

export function keys(mask: number | null | undefined, headset = false) {
  if (mask == null) return null;
  return (headset ? headsetKeys() : controllerKeys()).filter((_, i) => mask & (1 << i));
}

export function handStatus(stream: NonNullable<Snapshot["stream"]>, input: InputUpdate | null, side: number) {
  const source = (input ? input.fusion_sources : stream.fusion_sources)?.[side];
  const physical = source === 2 || source === 4;
  const seen = (input?.hands_active ?? stream.hands_active)?.[side];
  const fallback = seen ? msg("pico_hands") : stream.hands_enabled ? msg("lost") : msg("hands_off");
  const label = source === 4 ? msg("invalid_pose") :
    source === 2 ? msg("controller") : source === 1 ? msg("pico_hands") :
    source === 3 ? msg("lost") : source === 0 ? msg("fusion_inactive") :
    source === 5 && seen ? msg("hand_fallback") :
    source != null && source !== 5 ? msg("unknown_source") : fallback;
  return {
    label, physical, tracked: source === 1 || source === 2 || ((source == null || source === 5) && !!seen),
    buttons: physical ? keys(input?.controller_buttons[side]) : null,
  };
}

export function faceSummary(face?: FaceReport | null) {
  if (!face) return msg("no_report");
  if (face.state !== "tracking") return {
    off: msg("off"), disconnected: msg("disconnected"), not_negotiated: msg("unavailable_session"), waiting: msg("wait_confirm"),
    permission: msg("permission_needed"), unsupported: msg("unsupported"), unfocused: msg("lost_focus"), lost: msg("lost_tracking"),
  }[face.state];
  if (face.settings.output === "paused") return msg("paused_output");
  switch (face.route) {
    case "native": return msg("native_channels");
    case "parameters": return face.parameter_count == null ? "avatar v2" : msg("parameters_count", face.parameter_count);
    case "eyes": return msg("eyes_only");
    case "external": return msg("forward_vrcft");
    case "error": return msg("output_error");
    case "waiting": return msg("wait_vrc");
    default: return msg("capturing_now");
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
      if (["psvrp.index", "psvrp.middle", "psvrp.pinch"].includes(module.id) && out.kind !== "button") return;
      const held = !!(masks && (masks[1] & (1 << i)));
      const recent = input ? masks && (masks[2] & (1 << i)) : out.active;
      if (!held && !recent) return;
      const pinch = module.builtin && ["psvrp.index", "psvrp.middle", "psvrp.pinch"].includes(module.id);
      const swipe = module.builtin && module.id === "psvrp.swipes";
      const side = swipe ? (out.id.startsWith("right_") ? 1 : 0)
        : pinch ? (out.id.startsWith("left_") ? 0 : 1) : null;
      const finger = out.id.replace(/^left_/, "");
      const label = module.id === "psvrp.pinch" ? msg(finger === "index" ? "pinch_index"
        : finger === "middle" ? "pinch_middle" : finger === "ring" ? "pinch_ring" : "pinch_little")
        : pinch ? msg(module.id === "psvrp.index" ? "pinch_index" : "pinch_middle")
        : swipe && side === 1 ? msg(out.id === "right_down" ? "right_down" : "right_up")
        : swipe ? msg(out.id === "down" ? "swipe_down" : "swipe_up") : out.name;
      items.push({ id: module.id + ":" + i, side, label, released: !held });
    });
  }
  return items;
}
