import test from "node:test";
import assert from "node:assert/strict";
import {
  applyingVideo, canApply, direction, gazeStatus, micSources, pendingAudio, picture, preferences,
  qualityLevels, steamVrMode, validVideo, videoChanged,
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
  outputs: [{ id: "out", name: "Speakers" }],
  output_id: null,
  mic_source: "UNPROCESSED",
  audio_error: null,
  active_audio: null,
};

test("an unavailable core cannot receive settings", () => {
  assert.equal(direction(null, "uplink"), "状态未知");
  assert.equal(canApply(null, preferences(base)), false);
});

test("SteamVR defaults to the user's environment without guessing the running mode", () => {
  for (const status of [null, base, { ...base, stream: {} }]) {
    assert.deepEqual(steamVrMode(status), { saved: false, active: null, pending: false });
  }
  for (const saved of [true, false]) {
    for (const [active, pending] of [[null, false], [saved, false], [!saved, true]]) {
      const status = { ...base, private_steamvr: saved, stream: { private_steamvr: active } };
      assert.deepEqual(steamVrMode(status), { saved, active, pending });
    }
  }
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
  assert.equal(direction(base, "downlink"), "等待连接");
  assert.equal(direction(base, "uplink"), "已关闭");
  assert.equal(direction({ ...base, downlink_active: true }, "downlink"), "传输中");
});

test("the system default is explicit and a missing saved output never silently falls back", () => {
  const s = { ...base, output_id: "unplugged" };
  assert.equal(preferences(s).output_id, "unplugged");
  assert.equal(direction(s, "downlink"), "设备不可用");
  assert(canApply(s, { ...s, mic_source: "MIC" }));
  assert(canApply(s, { ...s, downlink: false }));
  assert(canApply(s, { ...s, output_id: null }));
  assert(canApply(s, { ...s, output_id: "out" }));
  assert(!canApply({ ...s, downlink: false }, s));
  assert(!canApply(base, s));
});

test("mic processing is saved independently of permissions and the live device", () => {
  for (const source of Object.keys(micSources)) {
    const s = { ...base, mic_source: source };
    assert.equal(preferences(s).mic_source, source);
    assert.equal(canApply(base, s), source !== "UNPROCESSED");
    assert.equal(direction(s, "uplink"), "已关闭");
  }
  assert(!canApply(base, { ...base, mic_source: "UNKNOWN" }));
});

test("live transfer, missing permissions and pending device changes are independent", () => {
  const s = {
    ...base, active_audio: preferences(base), output_id: "out", uplink: true,
    device_id: "mic", devices: [{ id: "mic", name: "Virtual microphone" }], downlink_active: true,
  };
  assert.equal(direction(s, "downlink"), "传输中");
  assert(pendingAudio(s, "downlink"));
  assert.equal(direction(s, "uplink"), "下次连接生效");
  s.active_audio = preferences(s);
  assert(!pendingAudio(s, "uplink"));
  assert.equal(direction(s, "uplink"), "未传输");
  assert(pendingAudio({ ...s, mic_source: "VOICE_COMMUNICATION" }, "uplink"));
  assert(!pendingAudio({ ...s, uplink: false }, "uplink"));
});

test("cannot retain a new device that disappeared while editing", () => {
  assert.equal(canApply(base, { ...preferences(base), device_id: "lost" }), false);
});

const video = {
  scale: 200, foveated: true, quad_views: false, legend_plus: true,
  outer: 40, inner: 100, codec: "avc", preset: 1, render_size: 5184, mbps: 600,
};

test("AADT reports reference and visible dimensions per eye", () => {
  const legendPlus = qualityLevels.at(-1);
  assert.deepEqual(picture(legendPlus, null), {
    render: "5184 × 5184", color: "2160 × 2160", ppd: "49.4", measured: false, degrees: 105,
  });
  assert.deepEqual(picture(legendPlus, 100), {
    render: "5184 × 5184", color: "2160 × 2160", ppd: "51.8", measured: true, degrees: 100,
  });
  for (const fov of [NaN, 0, -1, 180]) assert(!picture(legendPlus, fov).measured);
});

test("quality steps pair each render target with its AADT colour area and outer density", () => {
  const sizes = [1728, 1920, 2208, 2592, 3120, 3480, 4320, 5184];
  const colors = [864, 960, 1104, 1296, 1300, 1450, 1800, 2160];
  assert.deepEqual(qualityLevels.map(q => q.size), sizes);
  for (const [i, q] of qualityLevels.entries()) {
    const draft = { ...video, render_size: sizes[i], outer: i < 4 ? 60 : 40 };
    assert(validVideo(draft));
    assert(!validVideo({ ...draft, outer: i < 4 ? 40 : 60 }));
    assert.equal(videoChanged(video, draft), i !== 7);
    const preview = picture(q, 100);
    assert.equal(preview.render, `${sizes[i]} × ${sizes[i]}`);
    assert.equal(preview.color, `${colors[i]} × ${colors[i]}`);
    assert.equal(preview.ppd, (sizes[i] / 100).toFixed(1));
  }
});

test("AADT accepts exactly AVC and HEVC at P1, P3 or P5", () => {
  for (const codec of ["avc", "hevc"]) {
    for (const preset of [1, 3, 5]) {
      const draft = { ...video, codec, preset };
      assert(validVideo(draft));
      assert.equal(videoChanged(video, draft), codec !== "avc" || preset !== 1);
    }
  }
  for (const changes of [
    { scale: 100 }, { outer: 41 }, { inner: 99 }, { quad_views: true },
    { codec: undefined }, { codec: "HEVC" }, { codec: "av1" },
    { preset: 2 }, { preset: 4 }, { preset: 7 }, { preset: "1" },
    { foveated: false }, { legend_plus: false }, { legend_plus: undefined },
    { render_size: 5000 }, { render_size: 5184.1 }, { render_size: undefined },
  ]) assert(!validVideo({ ...video, ...changes }));
});

test("only pending live changes request fast status updates", () => {
  const stream = { active_video: video, dynamic_supported: true, hevc_supported: true };
  const pending = (changes, capabilities = {}) => applyingVideo({
    phase: "streaming", video: { ...video, ...changes }, stream: { ...stream, ...capabilities },
  });
  assert(!pending({}));
  assert(pending({ codec: "hevc" }));
  assert(!pending({ codec: "hevc" }, { hevc_supported: false }));
  assert(pending({ codec: "hevc", preset: 3 }, { hevc_supported: false }));
  assert(pending({ render_size: 4320 }));
  assert(!pending({ render_size: 4320, codec: "hevc" }, { dynamic_supported: false }));
  assert(pending({ preset: 5 }, { dynamic_supported: false }));
  assert(pending({ mbps: 400 }, { dynamic_supported: false }));
  assert(!pending({ preset: 5 }, { video_error: "切换失败" }));
  assert(!pending({ preset: 5 }, { active_video: null }));
});

test("only a total integer bitrate in range can be saved", () => {
  for (const mbps of [20, 21, 500, 501, 599, 600, 999, 1000]) assert(validVideo({ ...video, mbps }));
  for (const mbps of [19, 1001, NaN, 600.5, Infinity]) assert(!validVideo({ ...video, mbps }));
  assert(!videoChanged(video, { ...video }));
  assert(videoChanged(video, { ...video, mbps: 599 }));
});

test("gaze tracking and centre fallback reflect the live session", () => {
  assert.equal(gazeStatus(null), "未连接头显");
  assert.equal(gazeStatus({ active_video: null, gaze_active: true }), "未连接头显");
  assert.equal(gazeStatus({ active_video: video, gaze_active: true }), "眼动跟随");
  assert.equal(gazeStatus({ active_video: video, gaze_active: false }), "暂无眼动数据 · 固定中心");
});
