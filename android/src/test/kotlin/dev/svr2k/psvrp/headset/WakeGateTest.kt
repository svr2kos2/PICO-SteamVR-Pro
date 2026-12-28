package dev.svr2k.psvrp.headset

import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit
import org.junit.Assert.*
import org.junit.Test

class WakeGateTest {
    @Test fun backgroundAndPermissionDialogAloneDoNotArmReconnect() {
        val gate = WakeGate()
        gate.foreground(true)
        val start = gate.generation
        gate.foreground(false)
        gate.foreground(true)
        assertFalse(gate.slept(start, 0))
    }

    @Test fun fastWakeSurvivesDecoderShutdownAndDuplicateSignals() {
        val gate = WakeGate()
        gate.foreground(true)
        val start = gate.generation
        gate.display(false)
        gate.display(false)
        assertFalse(gate.active())
        gate.display(true)
        assertTrue(gate.slept(start, 0))
        assertEquals(start + 1, gate.awaitForeground(0))
        assertFalse(gate.slept(gate.generation, 0))
    }

    @Test fun waitForBothScreenAndForegroundAndCancelOnExit() {
        val gate = WakeGate()
        gate.display(false)
        val wait = CompletableFuture.supplyAsync { gate.awaitForeground(0) }
        gate.display(true)
        assertFalse(wait.isDone)
        gate.foreground(true)
        assertEquals(1L, wait.get(2, TimeUnit.SECONDS))
        gate.display(false)
        val cancel = CompletableFuture.supplyAsync { gate.awaitForeground(0) }
        gate.close()
        assertNull(cancel.get(2, TimeUnit.SECONDS))
        assertFalse(gate.slept(1L, 0))
    }
}
