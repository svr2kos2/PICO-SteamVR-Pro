package moe.svr.psvrp.headset

import moe.svr.psvrp.input.CrownButtons
import moe.svr.psvrp.input.InputProtocol
import java.nio.ByteBuffer

/** Main looper only. The pause latch survives a sleep/reconnect, the wire counters do not. */
internal class CrownState(saved: Int = 0, @Volatile var paused: Boolean = false) {
    companion object {
        const val ROTATE = InputProtocol.ROTATE
        const val CROWN = CrownButtons.CROWN
        const val PAUSE = 32
        const val RESUME = 33
        const val HOME_OFF = 34
        const val HOME_ON = 35
        private const val HOME = InputProtocol.HOME
        const val HOLD_MS = InputProtocol.HOLD
        const val LEASE_MS = InputProtocol.TIMEOUT

        fun fresh(now: Long, frame: Long) = frame > 0 && now - frame in 0 until LEASE_MS
        fun canCapture(presentation: XrPresentation, now: Long, frame: Long) =
            presentation != XrPresentation.HIDDEN && fresh(now, frame)
        fun canGuardHome(presentation: XrPresentation, windowFocused: Boolean) =
            presentation == XrPresentation.FOCUSED && windowFocused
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
    private val buttons = CrownButtons()
    private var total = 0L
    private var events = 0L
    val active get() = buttons.observing || guardingHome || status > 0 && status and 3 != 0
    val observation get() = if (buttons.observing && !paused)
        (1 shl 17) or (buttons.observed shl 18) or (buttons.edges shl 22) else 0
    val privateGuard get() = buttons.privateGuard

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
    fun configure(eligible: Boolean, armed: Boolean, navigating: Boolean = false, observe: Boolean = false): Boolean {
        val selected = requested(eligible && armed)
        val keys = selected and 15
        // XHI1 bit 2 enables physical input. Eye sampling has its own XHI2 bit.
        val next = (if (eligible) 4 else 0) or (if (keys != 0) 2 else 0) or
            (if (selected and ROTATE != 0) 1 else 0) or (keys shl 8)
        val guard = navigating && eligible && armed && home && !paused
        val watch = observe && eligible && armed && !paused
        if (status == next && guard == guardingHome && watch == buttons.observing) return false
        status = next
        guardingHome = guard
        epoch++
        buttons.reset(keys or (if (guard) HOME else 0) or (if (watch) InputProtocol.OBSERVE else 0))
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

    // On the app side the return value indicates a report, never OS consumption.
    fun key(scan: Int, pressed: Boolean, repeat: Boolean, now: Long): Boolean {
        if (!active || paused) return false
        val previous = buttons.observed
        return buttons.key(scan, pressed, repeat, now) || previous != buttons.observed
    }

    fun escape(now: Long): Boolean {
        if (!buttons.escape(now)) return false
        paused = true
        return true
    }

    fun packet(authorized: Boolean, bound: Boolean, navigation: Boolean): ByteArray {
        check(status >= 0)
        val report = (ack shl 16) or 0x8000 or (if (navigation) 0x4000 else 0) or
            (if (paused) 0x2000 else 0) or (settings shl 8) or
            (if (authorized) 1 else 0) or (if (authorized && bound) 2 else 0)
        val bytes = ByteBuffer.allocate(52).putInt(0x58484931).putInt(status or (buttons.down shl 4))
            .putInt(++sequence).putInt(epoch).putLong(total).putLong(events)
        buttons.presses.forEach { bytes.putInt(it) }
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
