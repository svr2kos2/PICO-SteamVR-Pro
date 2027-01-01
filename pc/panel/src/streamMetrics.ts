import type { Snapshot } from "./model";

export const windowMs = 30_000;

export function sample(stream: NonNullable<Snapshot["stream"]>, at = performance.now()) {
  const t = stream.telemetry;
  return {
    at,
    fps: stream.fps,
    bitrate: t?.actual_mbps ?? null,
    encode: stream.encode_us / 1000,
    decode: t?.fresh_fps ? t.decode_p95_ms : null,
  };
}

export type Sample = ReturnType<typeof sample>;
type Metric = Exclude<keyof Sample, "at">;

export function appendSample(history: Sample[], next: Sample) {
  // Coalesce an initial status read and a near-simultaneous subscription reply.
  return [...history.filter(p => next.at - p.at <= windowMs && next.at - p.at >= 400), next];
}

export function trend(history: Sample[], key: Metric, minimumRange: number) {
  if (history.length < 2) return "";
  const end = history[history.length - 1].at;
  const values = history.flatMap(p => p[key] ?? []);
  if (values.length < 2) return "";
  const high = Math.max(...values);
  const low = Math.min(...values);
  const range = Math.max(high - low, minimumRange);
  const middle = (high + low) / 2;
  let previous = -Infinity;
  let path = "";
  for (const point of history) {
    const value = point[key];
    if (value == null) {
      previous = -Infinity;
      continue;
    }
    // Keep the true time scale. Never bridge a gap in headset reports.
    const x = 150 * (1 - (end - point.at) / windowMs);
    const y = 16 - 26 * (value - middle) / range;
    path += (point.at - previous > 1800 ? "M" : "L") + x.toFixed(2) + "," + y.toFixed(2);
    previous = point.at;
  }
  return path;
}
