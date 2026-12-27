import test from "node:test";
import assert from "node:assert/strict";
import {
  canApply, direction, gazeStatus, picture, preferences, validVideo, videoChanged,
} from "../src/model.ts";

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

const video = {
  scale: 100, foveated: false, quad_views: false,
  inner: 100, outer: 33, preset: 1, mbps: 100,
};

test("render dimensions use each eye, video dimensions include both eyes", () => {
  assert.deepEqual(picture(video, null), {
    render: "1920 × 1776", video: "3840 × 1776", ppd: "18.3", measured: false, degrees: 105, capped: false,
  });
  assert.deepEqual(picture({ ...video, foveated: true, scale: 125, inner: 90, outer: 67 }, 100), {
    render: "2400 × 2224", video: "3488 × 1616", ppd: "24.0", measured: true, degrees: 100, capped: false,
  });
  assert.equal(picture({ ...video, foveated: true }).video, "1920 × 888");
  assert.equal(picture({ ...video, scale: 105, foveated: true, inner: 75, outer: 25 }).video, "1520 × 696");
  for (const fov of [NaN, 0, -1, 180]) assert(!picture(video, fov).measured);
});

test("half-percent scale preserves existing profiles and caps only the encoded dimensions", () => {
  assert.equal(picture({ ...video, scale: 50 }).render, "960 × 888");
  assert.equal(picture({ ...video, scale: 200 }).render, "3840 × 3552");
  assert.deepEqual(picture({ ...video, scale: 400 }, 100), {
    render: "7680 × 7104", video: "7680 × 3552", capped: true, ppd: "76.8", measured: true, degrees: 100,
  });
  const scaled = { ...video, scale: 395, foveated: true, inner: 93, outer: 34 };
  assert.equal(picture(scaled).video, "7392 × 3424");
  assert.equal(picture(scaled).capped, false);
  assert.equal(picture({ ...scaled, outer: 67 }).video, "7680 × 3552");
  assert.equal(picture({ ...scaled, outer: 67 }).capped, true);
});

test("video constraints and change detection match the core", () => {
  assert(validVideo({ ...video, scale: 50, mbps: 10 }));
  assert(validVideo({ ...video, scale: 400, mbps: 500 }));
  for (let inner = 75; inner <= 100; inner++) {
    for (let outer = 25; outer <= 67; outer++) {
      assert(validVideo({ ...video, scale: 205, inner, outer }));
    }
  }
  for (const invalid of [
    { scale: 45 }, { scale: 101 }, { scale: 405 }, { inner: 74 }, { outer: 24 },
    { inner: 101 }, { outer: 68 }, { inner: 88.5 }, { outer: 41.5 },
    { preset: 4 }, { mbps: 9 }, { mbps: 501 }, { mbps: 10.5 }, { mbps: NaN },
  ]) {
    assert(!validVideo({ ...video, ...invalid }));
    assert(videoChanged(video, { ...video, ...invalid }));
  }
  assert(videoChanged(video, { ...video, foveated: true }));
  assert(!videoChanged(video, { ...video }));
});

test("quad views requires foveated encoding without changing the video layout", () => {
  assert(!validVideo({ ...video, quad_views: true }));
  const stereo = { ...video, foveated: true };
  const quad = { ...stereo, quad_views: true };
  assert(validVideo(quad));
  assert(videoChanged(stereo, quad));
  assert.deepEqual(picture(quad), picture(stereo));
});

test("gaze availability is reported with both encoding layouts", () => {
  assert.equal(gazeStatus(null), "未连接头显");
  const status = (foveated, gaze_active) => gazeStatus({ active_video: { ...video, foveated }, gaze_active });
  assert.equal(status(false, false), "暂无眼动数据");
  assert.equal(status(false, true), "眼动有效");
  assert.equal(status(true, false), "暂无眼动数据 · 固定中心");
  assert.equal(status(true, true), "眼动跟随");
});

test("the encoded view mode takes priority over live gaze when quad views is enabled", () => {
  const active_video = { ...video, foveated: true, quad_views: true };
  const stream = { active_video, gaze_active: true };
  assert.equal(gazeStatus(stream), "双眼 · 眼动跟随");
  assert.equal(gazeStatus({ ...stream, quad_mode: "stereo", gaze_active: false }), "双眼 · 固定中心");
  assert.equal(gazeStatus({ ...stream, quad_mode: "fixed" }), "四视图 · 固定中心");
  assert.equal(gazeStatus({ ...stream, quad_mode: "fixed", gaze_active: false }), "四视图 · 固定中心");
  assert.equal(gazeStatus({ ...stream, quad_mode: "gaze" }), "四视图 · 眼动跟随");
  assert.equal(gazeStatus({ ...stream, quad_mode: "fixed", active_video: { ...active_video, quad_views: false } }), "眼动跟随");
});
