package dev.svr2k.psvrp.headset

import java.nio.ByteBuffer

/** Main looper only. The pause latch survives a sleep/reconnect, the wire counters do not. */
internal class CrownState(saved: Int = 0, @Volatile var paused: Boolean = false) {
    companion object {
        const val ROTATE = 16
        const val CROWN = 2
        const val PAUSE = 32
        const val RESUME = 33
        const val HOME_OFF = 34
        const val HOME_ON = 35
        private const val HOME = 1 shl 5
        const val HOLD_MS = 3_000L
        const val LEASE_MS = 250L
        private val scans = intArrayOf(212, 172, 115, 114) // AI, crown, volume up, volume down

        fun fresh(now: Long, frame: Long) = frame > 0 && now - frame in 0 until LEASE_MS
        fun navigation(settings: Int) = settings and HOME != 0
    }

    var selection = saved.takeIf { it in 0..63 } ?: 0
        private set
    val settings get() = selection and 31
    val home get() = navigation(selection)
    var ack = 0
        private set
    private var sequence = 0
    private var epoch = 0
    private var status = -1
    private var guardingHome = false
    private var down = 0
    private var escapeAt = 0L
    private val presses = IntArray(4)
    private var total = 0L
    private var events = 0L
    val active get() = guardingHome || status > 0 && status and 3 != 0
    val privateGuard get() = guardingHome && settings and CROWN == 0

    fun accepts(word: Int, authorized: Boolean) =
        word ushr 6 in (ack + 1)..65535 && word and 63 <= HOME_ON && (authorized || word and 63 == PAUSE)

    fun updated(action: Int): Int = when (action) {
        HOME_ON -> selection or HOME
        HOME_OFF -> settings
        in 0..31 -> (selection and HOME) or action
        else -> selection
    }

    /** Settings reach here only after a successful local commit. A retry cannot undo a local escape. */
    fun accept(word: Int) {
        if (!accepts(word, true)) return
        when (val action = word and 63) {
            PAUSE -> paused = true
            RESUME -> paused = false
            else -> selection = updated(action)
        }
        ack = word ushr 6
    }

    fun requested(ready: Boolean, modern: Boolean = false) = when {
        !ready || paused -> 0
        modern -> selection
        else -> settings
    }

    /** Return true for the start of an epoch, whose first packet must precede its input. */
    fun configure(focused: Boolean, armed: Boolean, navigating: Boolean = false): Boolean {
        val selected = requested(focused && armed)
        val keys = selected and 15
        val next = (if (focused) 4 else 0) or (if (keys != 0) 2 else 0) or
            (if (selected and ROTATE != 0) 1 else 0) or (keys shl 8)
        val guard = navigating && focused && armed && home && !paused
        if (status == next && guard == guardingHome) return false
        status = next
        guardingHome = guard
        epoch++
        down = 0
        escapeAt = 0
        presses.fill(0)
        total = 0
        events = 0
        return true
    }

    fun turn(delta: Long): Boolean {
        if (!active || paused || status and 1 == 0 || delta == 0L) return false
        total += delta
        events++
        return true
    }

    /** A repeat or UP whose DOWN belonged to the system is always passed through. */
    fun key(scan: Int, pressed: Boolean, repeat: Boolean, now: Long): Boolean {
        if (!active || paused) return false
        val index = scans.indexOf(scan)
        if (index < 0) return false
        val bit = 1 shl index
        if (bit == CROWN && privateGuard) {
            // Only the local 3 s escape needs this edge. Neither edge enters XHI2.
            if (escapeAt == 0L) {
                if (!pressed || repeat) return false
                escapeAt = now + HOLD_MS
            } else if (!pressed) escapeAt = 0
            return true
        }
        if (status and (bit shl 8) == 0) return false
        if (down and bit == 0) {
            if (!pressed || repeat) return false
            presses[index]++
            down = down or bit
            if (bit == CROWN) escapeAt = now + HOLD_MS
        } else if (!pressed) {
            down = down and bit.inv()
            if (bit == CROWN) escapeAt = 0
        }
        return true
    }

    fun escape(now: Long): Boolean {
        if (escapeAt == 0L || now < escapeAt) return false
        paused = true
        escapeAt = 0
        return true
    }

    fun packet(authorized: Boolean, bound: Boolean, navigation: Boolean): ByteArray {
        check(status >= 0)
        val report = (ack shl 16) or 0x8000 or (if (navigation) 0x4000 else 0) or
            (if (paused) 0x2000 else 0) or (settings shl 8) or
            (if (authorized) 1 else 0) or (if (authorized && bound) 2 else 0)
        val bytes = ByteBuffer.allocate(52).putInt(0x58484931).putInt(status or (down shl 4))
            .putInt(++sequence).putInt(epoch).putLong(total).putLong(events)
        presses.forEach { bytes.putInt(it) }
        return bytes.putInt(report).array()
    }
}

/** Bounded handoff to the existing POS1 writer. Preserve a zero baseline even across a short tap. */
internal class CrownOutbox {
    private var baseline: ByteArray? = null
    private var latest: ByteArray? = null

    @Synchronized fun offer(packet: ByteArray, reset: Boolean) {
        if (reset) {
            baseline = packet
            latest = null
        } else latest = packet
    }

    @Synchronized fun poll(): ByteArray? =
        baseline?.also { baseline = null } ?: latest?.also { latest = null }
}
