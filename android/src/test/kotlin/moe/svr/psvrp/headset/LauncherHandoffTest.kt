package moe.svr.psvrp.headset

import org.junit.Assert.*
import org.junit.Test

class LauncherHandoffTest {
    @Test fun onlyTheFirstVideoOfThisLaunchGetsItsWindow() {
        val handoff = LauncherHandoff<Any>()
        val launcher = Any()
        val ticket = handoff.begin(launcher)
        assertTrue(handoff.pending(launcher))
        assertNull(handoff.take(null)) // preview or adb
        assertNull(handoff.take("foreign"))
        assertSame(launcher, handoff.take(ticket))
        assertFalse(handoff.pending(launcher))
        assertNull(handoff.take(ticket)) // wake reconnect or final cleanup
    }

    @Test fun staleCallbackCannotCloseAReopenedPage() {
        val handoff = LauncherHandoff<Any>()
        val first = Any()
        val old = handoff.begin(first)
        val reopened = Any()
        val latest = handoff.begin(reopened)
        assertNull(handoff.take(old))
        assertFalse(handoff.pending(first))
        assertTrue(handoff.pending(reopened))
        assertSame(reopened, handoff.take(latest))
    }

    @Test fun retryAfterFailedConnectionOwnsAFreshTicket() {
        val handoff = LauncherHandoff<Any>()
        val page = Any()
        val failed = handoff.begin(page)
        assertSame(page, handoff.take(failed))
        assertFalse(handoff.pending(page))
        val next = handoff.begin(page)
        assertNull(handoff.take(failed))
        assertSame(page, handoff.take(next))
    }
}
