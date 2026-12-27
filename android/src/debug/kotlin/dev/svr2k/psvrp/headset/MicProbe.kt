package dev.svr2k.psvrp.headset

import dev.svr2k.psvrp.headset.protocol.PCM_MONO_BYTES

/** Synthetic, low-level bipolar pulses. This debug path never opens a recorder. */
internal fun StreamActivity.createMicProbe(): (() -> ByteArray)? =
    if (intent.getBooleanExtra("syntheticMic", false)) MicProbe() else null

internal class MicProbe : () -> ByteArray {
    private var frame = 0
    private val silence = ByteArray(PCM_MONO_BYTES)
    private val pulse = silence.copyOf().apply {
        repeat(24) {
            this[it * 2 + 1] = 4
            this[it * 2 + 49] = -4
        }
    }

    override fun invoke() = if (frame++ % 10 == 0) pulse else silence
}
