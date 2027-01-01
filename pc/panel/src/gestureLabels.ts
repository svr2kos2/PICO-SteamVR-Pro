import { msg, locale } from "./i18n.ts";
import type { GestureModule } from "./model";

function labels() {
  const builtin = new Map([
    ["psvrp.index", msg("pinch_index")],
    ["psvrp.middle", msg("pinch_middle")],
    ["psvrp.swipes", msg("two_swipes")],
  ]);

  const outputs = new Map([
    ["psvrp.swipes.down", msg("swipe_down")], ["psvrp.swipes.up", msg("swipe_up")],
    ...(["left", "right"] as const).flatMap(side => {
      const port = side === "left" ? "left_" : "";
      return [
        ["psvrp.index." + port + "pinch", msg("side_index", msg(side))],
        ["psvrp.index." + port + "strength", msg("side_pressure", msg(side))],
        ["psvrp.middle." + port + "pinch", msg("side_middle", msg(side))],
        ["psvrp.middle." + port + "movement", msg("side_stick", msg(side))],
      ] as [string, string][];
    }),
  ]);

  const destinations = new Map([
    ["steamvr.left", "SteamVR · " + msg("left")],
    ["steamvr.right", "SteamVR · " + msg("right")],
    ["steamvr.hmd", "SteamVR · " + msg("headset")],
    ["psvrp.passthrough_toggle", "PSVRP · " + msg("toggle_full")],
    ["psvrp.mic_mute", "PSVRP · " + msg("toggle_mute")],
  ]);

  for (const [id, label] of [
    ["opacity", msg("opacity")], ["volume", msg("stream_volume")], ["brightness", msg("stream_brightness")],
  ]) {
    destinations.set("psvrp." + (id === "opacity" ? "passthrough_opacity" : id), "PSVRP · " + label);
    destinations.set("psvrp." + id + "_up", "PSVRP · " + label + " +10%");
    destinations.set("psvrp." + id + "_down", "PSVRP · " + label + " −10%");
  }
  return { builtin, outputs, destinations };
}

const tables = new Map<string, ReturnType<typeof labels>>();
function current() {
  const code = locale();
  if (!tables.has(code)) tables.set(code, labels());
  return tables.get(code)!;
}

// Only the bundled manifests have stable, product-owned labels.
export function displayModule(module: GestureModule): GestureModule {
  const { builtin, outputs } = current();
  if (!module.builtin || !builtin.has(module.id)) return module;
  return {
    ...module, name: builtin.get(module.id)!,
    outputs: module.outputs.map(output => ({
      ...output, name: outputs.get(module.id + "." + output.id) ?? output.name,
    })),
  };
}

export function targetName(target: { id: string; name: string }) {
  return current().destinations.get(target.id) ?? target.name;
}
