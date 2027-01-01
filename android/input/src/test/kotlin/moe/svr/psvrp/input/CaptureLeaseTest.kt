package moe.svr.psvrp.input

import org.junit.Assert.*
import org.junit.Test

class CaptureLeaseTest {
    @Test fun delayedRenewalsCannotExtendCapturePastTheOriginalDeadline() {
        val lease = CaptureLease()
        assertFalse(lease.active(100))
        for (flags in listOf(-1, 0, 128, 255)) assertFalse(lease.renew(flags, 100, 100))
        assertFalse(lease.renew(16, 100, 99))
        assertFalse(lease.renew(16, 100, 350))
        assertTrue(lease.renew(16, 100, 300))
        assertTrue(lease.active(349))
        assertFalse(lease.active(350))
        assertFalse(lease.active(8_000))
    }

    @Test fun observationNeverConsumesUncheckedKeysOrCreatesMappedPresses() {
        for (mask in 0..63) {
            val lease = CaptureLease()
            val keys = lease.buttons
            assertTrue(lease.renew(mask or InputProtocol.OBSERVE, 100, 101))
            assertFalse(keys.key(999, true, false, 102))
            assertEquals(0, keys.observed)
            for ((i, scan) in listOf(212, 172, 115, 114).withIndex()) {
                val bit = 1 shl i
                val consume = mask and bit != 0
                assertFalse(keys.key(scan, true, true, 103))
                assertEquals(0, keys.observed)
                assertEquals(consume, keys.key(scan, true, false, 104))
                assertEquals(consume, keys.key(scan, true, true, 105))
                assertEquals(bit, keys.observed)
                assertEquals(mask and bit, keys.down)
                if (scan == 172) assertEquals(mask and 34 != 0, keys.escapeAt != 0L)
                assertEquals(consume, keys.key(scan, false, false, 106))
                assertEquals(0, keys.observed)
                assertEquals(0L, keys.escapeAt)
                assertEquals(if (consume) 1 else 0, keys.presses[i])
            }
            assertEquals(15, keys.edges)
            lease.clear()
            assertEquals(0, keys.edges)
            assertFalse(keys.observing)
        }
    }

    @Test fun aHeldKeySurvivesRenewalButNeverExpiryReleaseOrModeChanges() {
        val lease = CaptureLease()
        val keys = lease.buttons
        assertTrue(lease.renew(2, 100, 102))
        assertFalse(keys.key(212, true, false, 110))
        assertTrue(keys.key(172, true, false, 120))
        assertTrue(lease.renew(2, 300, 301))
        assertEquals(2, keys.down)
        assertEquals(3120L, keys.escapeAt)
        assertTrue(lease.renew(2, 550, 550))
        assertEquals(0, keys.down)
        assertFalse(keys.key(172, false, false, 570))
        assertFalse(keys.escape(3_150))
        assertTrue(keys.key(172, true, false, 580))
        assertTrue(lease.renew(1, 590, 594))
        assertEquals(0, keys.down)
        assertTrue(keys.key(212, true, false, 600))
        lease.clear()
        assertFalse(lease.active(610))
        assertFalse(keys.key(212, false, false, 620))
    }

    @Test fun homeOnlyKeepsTheEscapeInsideTheInputComponent() {
        val lease = CaptureLease()
        lease.renew(32, 100, 100)
        assertTrue(lease.buttons.privateGuard)
        assertTrue(lease.buttons.key(172, true, false, 101))
        for (now in 200L..3100L step 100) assertTrue(lease.renew(32, now, now))
        assertTrue(lease.active(3101))
        assertTrue(lease.buttons.escape(3101))
        assertEquals(0, lease.buttons.down)
        assertEquals(0, lease.buttons.presses.sum())
    }
}
