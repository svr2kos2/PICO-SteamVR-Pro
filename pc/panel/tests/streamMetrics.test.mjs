import test from "node:test";
import assert from "node:assert/strict";
import { appendSample, sample, trend } from "../src/streamMetrics.ts";

const stream = { fps: 89, encode_us: 1750 };
const telemetry = { actual_mbps: 455, fresh_fps: 88, decode_p95_ms: 3.6 };

test("unavailable headset data stays separate from host and target values", () => {
  assert.deepEqual(sample(stream, 0), { at: 0, fps: 89, encode: 1.75, bitrate: null, decode: null });
  assert.equal(sample({ ...stream, telemetry }).decode, 3.6);
  const stalled = sample({ ...stream, telemetry: { ...telemetry, fresh_fps: 0 } });
  assert.equal(stalled.bitrate, 455);
  assert.equal(stalled.decode, null);
});

test("short histories align to the right, gaps and missing reports split paths", () => {
  const points = [0, 1000, 2000, 3000, 4000, 8000].map(at =>
    sample({ ...stream, telemetry: at === 2000 ? null : telemetry }, at));
  const host = trend(points, "fps", 6);
  assert.match(host, /^M110.00,16.00/);
  assert.equal(host.match(/M/g).length, 2);
  assert.equal(trend(points, "decode", 1).match(/M/g).length, 3);
  assert.equal(trend([points[0]], "encode", 1), "");
});

test("history merges initial samples and expires observations after 30 seconds", () => {
  let history = [];
  for (const at of [0, 100, 1000, 2000, 30100]) history = appendSample(history, sample(stream, at));
  assert.deepEqual(history.map(p => p.at), [100, 1000, 2000, 30100]);
  assert.deepEqual(appendSample(history, sample(stream, 31500)).map(p => p.at), [2000, 30100, 31500]);
});
