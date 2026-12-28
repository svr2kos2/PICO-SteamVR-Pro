package dev.svr2k.psvrp.headset

import java.util.concurrent.TimeUnit

/**
 * Only an actual screen-off arms recovery. Permission dialogs, switching apps
 * and XR focus changes alone must never reopen a stream. A generation survives
 * a complete OFF -> ON cycle while the previous renderer is being destroyed.
 */
internal class WakeGate {
    private val lock = Object()
    private var closed = false
    private var interactive = true
    private var resumed = false
    @Volatile var generation = 0L
        private set

    fun display(on: Boolean) = synchronized(lock) {
        if (interactive && !on) generation++
        interactive = on
        lock.notifyAll()
    }

    fun foreground(value: Boolean) = synchronized(lock) {
        resumed = value
        lock.notifyAll()
    }

    fun active(): Boolean = synchronized(lock) { !closed && resumed && interactive }

    fun close() = synchronized(lock) {
        closed = true
        lock.notifyAll()
    }

    // STOPPING can reach the XR worker just before the Android power broadcast.
    fun slept(since: Long, graceMs: Long): Boolean = synchronized(lock) {
        val until = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(graceMs)
        while (!closed && generation == since) {
            val rest = until - System.nanoTime()
            if (rest <= 0) break
            TimeUnit.NANOSECONDS.timedWait(lock, rest)
        }
        !closed && generation != since
    }

    // Do not spend network retry attempts while asleep or behind another app.
    fun awaitForeground(delayMs: Long): Long? = synchronized(lock) {
        val until = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(delayMs)
        while (!closed) {
            val rest = until - System.nanoTime()
            if (!interactive || !resumed) lock.wait()
            else if (rest > 0) TimeUnit.NANOSECONDS.timedWait(lock, rest)
            else return@synchronized generation
        }
        null
    }
}
