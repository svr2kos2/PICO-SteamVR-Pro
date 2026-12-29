// Run after native/build-driver.ps1 -TestGpu. Requires FFmpeg on PATH.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const folder = new URL('../../target/native/driver-build/', import.meta.url);
const side = 256;
const frameBytes = side * side * 3;
const red = [255, 0, 0], green = [0, 255, 0], blue = [0, 0, 255];
const yellow = [255, 255, 0], white = [255, 255, 255];

for (const [size, color, codec] of [[1728, 864, 'h264'], [5184, 2160, 'h265']]) {
    // Independently locate a source mesh knot on the compressed colour plane.
    // Use only the known driver_runtime.cpp inputs, never the driver's output metadata.
    function knot(n, gaze) {
        const [step, bias] = size === 1728 ? [5, 4] : [25, 2];
        const first = Math.ceil((7 * size / 24 - bias) / step);
        const last = Math.floor((17 * size / 24 - bias) / step);
        const aligned = Math.min(last, Math.max(first, Math.round(gaze * size / step)));
        const center = 1.5 * (aligned * step + bias) / size - .25;
        const t = (n < 8 ? n ** 2 : n > 24 ? 512 - (32 - n) ** 2 : 24 * n - 128) / 512;
        const inner = Math.min(3 / 8, Math.max(0, t - center + 3 / 16));
        const outer = size === 1728 ? .6 : .4;
        return (outer * t + (1 - outer) * inner) / (outer + (1 - outer) * 3 / 8);
    }
    for (const eye of ['left', 'right']) {
        const name = `quad-${size}-${eye}.${codec}`;
        const data = execFileSync('ffmpeg', [
            '-v', 'error', '-nostdin', '-xerror', '-i', fileURLToPath(new URL(name, folder)),
            '-vf', `crop=${color}:${color}:0:0,scale=${side}:${side}:flags=area:in_color_matrix=bt709:in_range=tv`,
            '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-'
        ], { maxBuffer: frameBytes * 11, windowsHide: true });
        assert.equal(data.length, frameBytes * 10, `${name} frame count`);
        function sample(id, x, y, expected) {
            const offset = (id - 1) * frameBytes + 3 * (Math.floor(y * side) * side + Math.floor(x * side));
            const rgb = [...data.subarray(offset, offset + 3)];
            assert(rgb.every((v, i) => Math.abs(v - expected[i]) < 32),
                `${name} frame ${id} at (${x},${y}) expected ${expected}, got ${rgb}`);
        }
        const left = eye === 'left';
        const wide = left ? red : green, detail = left ? blue : white;
        const edge = left ? .82 : .18, y = knot(18, .55);
        // Packed fixed insets, then separate gaze-driven insets. The second
        // outer sample would see detail if it followed the clipped centre.
        sample(1, knot(16, left ? 1.2 / 2.2 : 1 / 2.2), y, detail);
        sample(1, .04, y, wide);
        sample(1, .96, y, wide);
        sample(2, knot(left ? 26 : 6, edge), y, detail);
        sample(2, knot(left ? 19 : 13, edge), y, wide);
        // Invalid metadata on the same handles must discard both details.
        for (const x of [.1, .5, .9]) sample(3, x, y, wide);
        for (let id = 4; id <= 10; ++id) {
            sample(id, .5, .2, wide);
            sample(id, .5, .8, left ? blue : yellow);
        }
        console.log(`PASS ${name} fixed / tracked / rejected / stereo`);
    }
}
