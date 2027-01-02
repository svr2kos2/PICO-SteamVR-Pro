// Offline experiment. Always start from the user's original Index binding.
// No SteamVR settings, active binding, or registered device is changed here.
import assert from "node:assert/strict";
import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { isDeepStrictEqual } from "node:util";

export function mergeGestures(profile, base, actions, edits) {
  assert.equal(profile.controller_type, "knuckles");
  assert.equal(base.controller_type, profile.controller_type);
  assert(base.app_key && base.app_key !== "openvr.component.vrcompositor");
  assert(edits.length > 0);
  const outputs = new Set(actions.actions.map(a => a.name.toLowerCase()));
  const result = structuredClone(base);
  const sides = new Set();
  const changes = [];
  for (const edit of edits) {
    assert.equal(edit.app_key, base.app_key);
    const side = /^psvrp_pro_(left|right)$/.exec(edit.controller_type)?.[1];
    assert(side && !sides.has(side), "Expected one binding per virtual hand");
    sides.add(side);
    const root = `/user/hand/${side}`;
    const prefix = side === "left" ? "psvrp_left_" : "psvrp_";
    // The Dashboard suppresses losing clicks during pointer handoff. Games
    // receive both raw pinch edges independently, even with no gaze sample.
    const raw = new Map([
      [`/input/${prefix}pinch`, "/input/psvrp_index_pinch"],
      [`/input/${prefix}scroll_lock`, "/input/psvrp_middle_pinch"],
    ]);
    for (const [set, group] of Object.entries(edit.bindings)) {
      assert(/^\/actions\/[a-z0-9_-]+$/i.test(set));
      assert(!group.chords?.length, "Chords require separate translation");
      for (const source of group.sources ?? []) {
        if (source.mode === "none" || !Object.keys(source.inputs ?? {}).length) continue;
        assert(source.path.startsWith(root + "/input/psvrp_"), source.path);
        const key = source.path.slice(root.length);
        const target = raw.get(key) ?? key;
        for (const path of [key, target]) {
          const info = profile.input_source[path];
          assert(info && (!info.side || info.side === side), "Missing fusion input: " + path);
        }
        for (const value of Object.values(source.inputs)) {
          const name = value.output.toLowerCase();
          assert(name.startsWith(set.toLowerCase() + "/in/") && outputs.has(name), name);
        }
        const sources = ((result.bindings[set] ??= {}).sources ??= []);
        // The fused driver already feeds palm movement to the Index stick.
        // Never double-bind that axis or silently change its physical mapping.
        if (key === `/input/${prefix}move`) {
          const equivalent = sources.some(s => s.path === root + "/input/thumbstick" &&
            s.mode === source.mode && isDeepStrictEqual(s.inputs?.position, source.inputs.position) &&
            Object.keys(source.inputs).length === 1 && source.inputs.position &&
            !Object.keys(source.parameters ?? {}).length);
          assert(equivalent, "Custom palm movement needs separate stick routing");
          continue;
        }
        const translated = { ...source, path: root + target };
        if (sources.some(s => isDeepStrictEqual(s, translated))) continue;
        assert(!sources.some(s => s.path === translated.path && s.mode === translated.mode),
          "Conflicting gesture binding: " + translated.path);
        sources.push(translated);
        changes.push({ set, from: source.path, to: translated.path });
      }
    }
  }
  const file = "fusion_game.json";
  const defaults = (profile.default_bindings ?? []).filter(b => b.app_key !== base.app_key);
  defaults.push({ app_key: base.app_key, binding_url: file });
  return { profile: { ...profile, default_bindings: defaults }, binding: result, file, changes };
}

if (import.meta.main) {
  const [out, profile, base, actions, ...edits] = process.argv.slice(2);
  assert(edits.length, "Usage: node fusion-bindings.mjs NEW_DIR PROFILE INDEX ACTIONS HAND [HAND]");
  const load = path => JSON.parse(readFileSync(path, "utf8").replace(/^\uFEFF/, ""));
  const merged = mergeGestures(load(profile), load(base), load(actions), edits.map(load));
  const files = [["fusion_profile.json", merged.profile], [merged.file, merged.binding]];
  if (merged.profile.default_bindings.some(b => b.binding_url === "fusion_dashboard.json")) {
    files.push(["fusion_dashboard.json", load(join(dirname(profile), "fusion_dashboard.json"))]);
  }
  mkdirSync(out);
  for (const [file, data] of files) {
    writeFileSync(join(out, file), JSON.stringify(data, null, 2) + "\n", { flag: "wx" });
  }
  console.log(merged.changes);
}
