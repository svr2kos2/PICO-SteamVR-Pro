package dev.svr2k.psvrp.headset

import android.util.Log
import dev.svr2k.psvrp.headset.protocol.Gaze
import dev.svr2k.psvrp.headset.protocol.Pose
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin

internal fun StreamActivity.createFocusSweep(): ((Pose) -> Gaze?)? {
    if (!intent.getBooleanExtra("focusSweep", false)) return null
    Log.i(TAG, "DEBUG synthetic EYE1 focus sweep active, no eye sensor")
    return FocusSweep()::sample
}

/** Run the real PC packing and FRM9 return path, including loss of tracking. */
internal class FocusSweep {
    private var startNs = 0L

    fun sample(pose: Pose): Gaze? {
        if (startNs == 0L) startNs = pose.sampleNs
        val phase = (pose.sampleNs - startNs) % 6_000_000_000L - 800_000_000L
        if (phase < 0) return null

        // Left, right, up, down. Each excursion takes 400 ms out, 500 ms
        // fully off axis, and 400 ms back to the optical center.
        val step = (phase / 1_300_000_000L).toInt()
        val elapsed = phase % 1_300_000_000L
        val ramp = minOf(elapsed, 1_300_000_000L - elapsed, 400_000_000L) / 400_000_000.0
        val angle = if (step < 2) .64 else .55
        val sign = if (step % 2 == 0) 1 else -1
        val half = sign * angle * (1 - cos(PI * ramp)) / 4
        val x = if (step < 2) 0f else sin(half).toFloat()
        val y = if (step < 2) sin(half).toFloat() else 0f
        val w = cos(half).toFloat()

        // EYE1 needs the POS1 world rotation times the local excursion.
        return with(pose.transform) {
            Gaze.sample(pose.sampleNs, qx*w + qw*x - qz*y, qy*w + qw*y + qz*x,
                qz*w + qx*y - qy*x, qw*w - qx*x - qy*y)
        }
    }
}
