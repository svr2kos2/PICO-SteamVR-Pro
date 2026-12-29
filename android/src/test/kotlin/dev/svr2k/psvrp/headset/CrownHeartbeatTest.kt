package dev.svr2k.psvrp.headset

import org.junit.Assert.*
import org.junit.Test

class CrownHeartbeatTest {
    private val wake = WakeGate()
    private var generation = wake.generation
    private val timers = mutableListOf<Runnable>()
    private var ticks = 0
    private var releases = 0
    private var live = false
    private val state = CrownState(CrownState.CROWN or CrownState.ROTATE)
    private val heartbeat = CrownHeartbeat(
        post = { task, delay ->
            assertEquals(50L, delay)
            timers.add(task)
        },
        remove = { timers.remove(it) },
        refresh = {
            ticks++
            if (live) state.configure(true, true)
        },
        release = {
            releases++
            state.configure(false, false)
        },
    )

    private fun update() = heartbeat.update(wake.active() && generation == wake.generation)

    @Test fun fastWakeSkipsOldStreamAndWaitsForNewVideo() {
        wake.foreground(true)
        live = true
        update()
        val stale = timers.single()
        assertTrue(state.key(172, true, false, 0))
        wake.display(false)
        update()
        update()
        wake.display(true)
        update()
        assertFalse(state.active)
        assertFalse(state.escape(4_000))
        assertEquals(1, releases)
        assertTrue(timers.isEmpty())

        generation = wake.generation
        live = false
        update()
        update()
        val current = timers.single()
        val before = ticks
        stale.run()
        assertEquals(before, ticks)
        assertSame(current, timers.single())
        timers.removeAt(0).run()
        assertFalse(state.active)
        live = true
        timers.removeAt(0).run()
        assertTrue(state.active)
        assertEquals(1, timers.size)
        assertFalse(state.key(172, false, false, 4_100))
    }

    @Test fun pauseAndResumeNeedBothDisplayAndActivityAndRespectManualPause() {
        live = true
        wake.foreground(true)
        update()
        state.accept((1 shl 6) or CrownState.PAUSE)
        wake.foreground(false)
        update()
        assertTrue(timers.isEmpty())
        wake.foreground(true)
        update()
        assertTrue(state.paused)
        assertEquals(1, state.ack)
        assertEquals(CrownState.CROWN or CrownState.ROTATE, state.selection)
        assertFalse(state.active)

        wake.display(false)
        wake.foreground(false)
        update()
        generation = wake.generation
        wake.display(true)
        update()
        assertTrue(timers.isEmpty())
        wake.foreground(true)
        update()
        assertEquals(1, timers.size)
        assertFalse(state.active)
    }

    @Test fun destroyedActivityCannotRestartOnLateSignal() {
        wake.foreground(true)
        update()
        val stale = timers.single()
        heartbeat.close()
        heartbeat.close()
        update()
        stale.run()
        assertEquals(1, ticks)
        assertEquals(1, releases)
        assertTrue(timers.isEmpty())
    }
}
