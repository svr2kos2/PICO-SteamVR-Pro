package moe.svr.psvrp.headset

import moe.svr.psvrp.input.InputProtocol
import java.nio.file.Files
import org.junit.Assert.*
import org.junit.Test

class CrownSubscriptionTest {
    @Test fun oldCompanionCanConfirmCaptureButCannotClaimPassiveSupport() {
        val sub = CrownSubscription()
        sub.change(InputProtocol.OBSERVE)
        assertTrue(sub.status(sub.token, 0, 100, 101))
        assertFalse(sub.armed(101))
        sub.change(InputProtocol.OBSERVE or 2)
        assertFalse(sub.status(sub.token, 1, 102, 103))
        assertTrue(sub.status(sub.token, 2, 102, 103))
        assertTrue(sub.armed(103))
        assertFalse(sub.observing(103))
        sub.change(InputProtocol.OBSERVE)
        assertTrue(sub.status(sub.token, InputProtocol.OBSERVE, 104, 105))
        assertTrue(sub.observing(105))
        assertFalse(sub.observing(354))
    }

    @Test fun onlyTheCurrentBridgeAndExactSelectionCanArmCapture() {
        val sub = CrownSubscription()
        sub.change(16)
        val old = sub.token
        assertFalse(sub.status(old, 1, 100, 102))
        assertFalse(sub.status(old, 16, 100, 350))
        assertFalse(sub.armed(350))
        assertTrue(sub.status(old, 16, 400, 404))
        assertTrue(sub.armed(649))
        assertFalse(sub.armed(650))
        sub.change(0)
        sub.change(16)
        assertFalse(sub.status(old, 16, 700, 704))
        assertFalse(sub.armed(705))
        assertTrue(sub.status(sub.token, 16, 706, 710))
        assertTrue(sub.armed(711))
        assertTrue(sub.status(sub.token, InputProtocol.UNBOUND, 0, 720))
        assertFalse(sub.armed(721))
    }

    @Test fun checkingTheIdleServiceNeverArmsIt() {
        val sub = CrownSubscription()
        assertTrue(sub.status(sub.token, 0, 100, 101))
        assertTrue(sub.bound(1100))
        assertFalse(sub.armed(1100))
        assertFalse(sub.bound(1600))
    }

    @Test fun aLateRenewalCannotCarryAHeldCrownAcrossExpiry() {
        val sub = CrownSubscription()
        sub.change(2)
        val token = sub.token
        assertTrue(sub.status(token, 2, 100, 102))
        assertFalse(sub.expire(349))
        assertTrue(sub.expire(350))
        assertFalse(sub.status(token, 2, 310, 351))
        assertFalse(sub.armed(351))
        assertEquals(2, sub.requested)
        assertTrue(sub.status(sub.token, 2, 352, 355))
        assertTrue(sub.armed(356))
    }

    @Test fun onlyASignedCompanionAllowsInputSetupAndStaleSessionCleanupIsHarmless() {
        val dir = Files.createTempDirectory("psvrp-companion").toFile()
        val session = dir.resolve("psvrp-session-id")
        val input = dir.resolve("psvrp-input-id")
        try {
            SessionMarker.create(dir).use {
                assertTrue(session.exists())
                assertFalse(input.exists())
            }
            val first = SessionMarker.create(dir, true)
            assertEquals(session.readText(), input.readText())
            SessionMarker.create(dir, true).use {
                first.close()
                assertEquals(session.readText(), input.readText())
            }
            assertFalse(session.exists())
            assertFalse(input.exists())
        } finally {
            session.delete()
            input.delete()
            dir.delete()
        }
    }
}
