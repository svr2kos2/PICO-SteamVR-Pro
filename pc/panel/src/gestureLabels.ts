import { msg, locale } from "./i18n.ts";
import type { GestureModule } from "./model";

function labels() {
  const builtin = new Map([
    ["psvrp.pinch", msg("four_pinch")],
    ["psvrp.index", msg("pinch_index")],
    ["psvrp.middle", msg("pinch_middle")],
    ["psvrp.swipes", msg("two_swipes")],
  ]);

  const outputs = new Map([
    ["psvrp.swipes.right_down", msg("right_down")], ["psvrp.swipes.right_up", msg("right_up")],
    ["psvrp.swipes.down", msg("swipe_down")], ["psvrp.swipes.up", msg("swipe_up")],
    ...(["left", "right"] as const).flatMap(side => {
      const port = side === "left" ? "left_" : "";
      return [
        ["psvrp.pinch." + port + "index", msg("side_index", msg(side))],
        ["psvrp.pinch." + port + "middle", msg("side_middle", msg(side))],
        ["psvrp.pinch." + port + "ring", msg(side) + " · " + msg("pinch_ring")],
        ["psvrp.pinch." + port + "little", msg(side) + " · " + msg("pinch_little")],
        ["psvrp.pinch." + port + "strength", msg("side_pressure", msg(side))],
        ["psvrp.pinch." + port + "movement", msg("side_stick", msg(side))],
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
    ["opacity", msg("opacity")], ["volume", msg("stream_volume")],
  ]) {
    destinations.set("psvrp." + (id === "opacity" ? "passthrough_opacity" : id), "PSVRP · " + label);
    destinations.set("psvrp." + id + "_up", "PSVRP · " + label + " +10%");
    destinations.set("psvrp." + id + "_down", "PSVRP · " + label + " −10%");
  }
  const settings = new Map<string, string>();
  for (const key of ["dead_mm", "travel_cm", "index_enabled", "middle_enabled", "ring_enabled", "little_enabled",
    "index_close_mm", "middle_close_mm", "ring_close_mm", "little_close_mm", "release_gap_mm", "rearm_gap_mm"] as const)
    settings.set(key, msg(key));
  const layout = new Map<string, string>([
    ["左手", msg("left")], ["右手", msg("right")], ["摇杆", msg("stick")], ["扳机", msg("trigger")],
  ]);
  for (const finger of ["index", "middle", "ring", "little"] as const) {
    for (const side of ["left", "right"] as const)
      settings.set(side + "_" + finger + "_trigger", msg(side) + " " + msg(`${finger}_trigger` as const));
    layout.set(({ index:"食指捏合", middle:"中指捏合", ring:"无名指捏合", little:"小指捏合" })[finger], msg(`pinch_${finger}` as const));
  }
  return { builtin, outputs, destinations, settings, layout };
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
  const grid = module.ui?.grid;
  const local = (s: string) => current().layout.get(s) ?? s;
  return {
    ...module,
    ui: module.id === "psvrp.pinch" && grid ? {
      hint: msg("pinch_modes"),
      grid: { columns: grid.columns.map(local), labels: [local(grid.labels[0]), local(grid.labels[1])],
        rows: grid.rows.map(row => ({ ...row, name: local(row.name) })) },
    } : module.ui,
    name: builtin.get(module.id)!,
    settings: module.id === "psvrp.pinch" ? module.settings?.map(s =>
      ({ ...s, name: current().settings.get(s.id) ?? s.name })) : module.settings,
    outputs: module.outputs.map(output => ({
      ...output, name: outputs.get(module.id + "." + output.id) ?? output.name,
    })),
  };
}

export function targetName(target: { id: string; name: string }) {
  return current().destinations.get(target.id) ?? target.name;
}
