package dev.svr2k.psvrp.headset

import dev.svr2k.psvrp.headset.protocol.Pose
import dev.svr2k.psvrp.headset.protocol.Transform
import java.nio.ByteBuffer
import kotlin.math.cos
import kotlin.math.sin
import org.junit.Assert.*
import org.junit.Test

class FocusSweepTest {
    private val sweep = FocusSweep()
    private val head = Transform(0f, 0f, 0f, 0f, 0f, 0f, 1f)

    private fun sample(ms: Long, transform: Transform = head): FloatArray {
        val pose = Pose(ms + 1, 123_456_789L + ms * 1_000_000L, transform, .064f)
        val packet = ByteBuffer.wrap(pose.packet(true, sweep.sample(pose)))
        packet.position(52)
        assertEquals(0x45594531, packet.int)
        assertEquals(if (ms % 6000 < 800) 0L else pose.sampleNs, packet.long)
        return FloatArray(4) { packet.float }
    }

    @Test fun dropoutAndAllFourDirectionsRepeatOnThePoseClock() {
        for (start in listOf(0L, 6000L)) {
            for (ms in listOf(0, 799, 800)) {
                assertArrayEquals(floatArrayOf(0f, 0f, 0f, 1f), sample(start + ms), 1e-6f)
            }
            for (step in 0..3) {
                val at = start + 800 + step * 1300
                val axis = if (step < 2) 1 else 0
                val half = (if (step < 2) .32f else .275f) * (if (step % 2 == 0) 1 else -1)
                val expected = floatArrayOf(0f, 0f, 0f, cos(half))
                expected[axis] = sin(half)
                assertEquals(sin(half / 2), sample(at + 200)[axis], 1e-6f)
                assertArrayEquals(expected, sample(at + 400), 1e-6f)
                assertArrayEquals(expected, sample(at + 900), 1e-6f)
                assertEquals(sin(half / 2), sample(at + 1100)[axis], 1e-6f)
            }
        }
    }

    @Test fun localExcursionFollowsARolledHead() {
        val h = .70710677f
        val roll = head.copy(qz = h, qw = h)
        sample(0, roll)
        val y = sin(.32f) * h
        val w = cos(.32f) * h
        assertArrayEquals(floatArrayOf(-y, y, w, w), sample(1450, roll), 1e-6f)
    }
}
