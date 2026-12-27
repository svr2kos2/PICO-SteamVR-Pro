package dev.svr2k.psvrp.headset

import org.junit.Assert.assertEquals
import org.junit.Test

class MicProbeTest {
    @Test fun sendsOneBalancedPulsePerHundredMilliseconds() {
        val probe = MicProbe()
        repeat(30) { i ->
            val samples = probe()
            assertEquals(960, samples.size)
            assertEquals(if (i % 10 == 0) 48 else 0, samples.count { it != 0.toByte() })
            assertEquals(0, samples.sumOf { it.toInt() })
        }
    }
}
