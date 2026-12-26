import test from "node:test";
import assert from "node:assert/strict";
import { canApply, direction, preferences } from "../src/model.ts";

const base = {
  phase: "idle",
  peer: null,
  downlink: true,
  uplink: false,
  downlink_active: false,
  uplink_active: false,
  device_id: null,
  devices: [],
};

test("an unavailable core cannot receive settings", () => {
  assert.equal(direction(null, "uplink"), "状态未知");
  assert.equal(canApply(null, preferences(base)), false);
});

test("changing playback does not require a microphone", () => {
  assert.equal(canApply(base, preferences(base)), false);
  assert.equal(canApply(base, { ...preferences(base), downlink: false }), true);
  const missing = { ...base, uplink: true, device_id: "old" };
  assert.equal(direction(missing, "uplink"), "设备不可用");
  assert.equal(canApply(missing, { ...preferences(missing), downlink: false }), true);
  assert.equal(canApply(missing, { ...preferences(missing), uplink: false }), true);
});

test("microphone activation requires an explicit available device", () => {
  const status = { ...base, devices: [{ id: "mic", name: "Virtual microphone" }] };
  const draft = { ...preferences(base), uplink: true };
  assert.equal(canApply(status, draft), false);
  assert.equal(canApply(status, { ...draft, device_id: "old" }), false);
  assert.equal(canApply(status, { ...draft, device_id: "mic" }), true);
});

test("configured audio is distinct from negotiated audio", () => {
  assert.equal(direction(base, "downlink"), "已开启 · 未传输");
  assert.equal(direction(base, "uplink"), "已关闭");
  assert.equal(direction({ ...base, downlink_active: true }, "downlink"), "传输中");
});

test("cannot retain a new device that disappeared while editing", () => {
  assert.equal(canApply(base, { ...preferences(base), device_id: "lost" }), false);
});
