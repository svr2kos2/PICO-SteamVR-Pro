package moe.svr.psvrp.input

/** Used on both sides of Binder. A repeat or UP without a captured DOWN belongs to Android. */
internal class CrownButtons {
    companion object {
        const val CROWN = 2
        const val CROWN_SCAN = 172
        private val scans = intArrayOf(212, CROWN_SCAN, 115, 114)
    }

    val presses = IntArray(scans.size)
    var down = 0
        private set
    var observed = 0
        private set
    var edges = 0
        private set
    var observing = false
        private set
    var escapeAt = 0L
        private set
    private var mask = 0
    private var guard = false
    val privateGuard get() = guard && mask and CROWN == 0

    fun reset(selection: Int) {
        mask = selection and 15
        guard = selection and InputProtocol.HOME != 0
        observing = selection and InputProtocol.OBSERVE != 0
        observed = 0
        edges = 0
        presses.fill(0)
        down = 0
        escapeAt = 0
    }

    fun key(scan: Int, pressed: Boolean, repeat: Boolean, now: Long): Boolean {
        val index = scans.indexOf(scan)
        if (index < 0) return false
        val bit = 1 shl index
        // Monitor only the four supported scan codes. Neither observation
        // nor its per-key tap parity counts as a captured press.
        if (observing && !repeat) {
            if (pressed && observed and bit == 0) edges = edges xor bit
            observed = if (pressed) observed or bit else observed and bit.inv()
        }
        if (bit == CROWN && privateGuard) {
            // Home has its own window flag. Keep the local escape timer
            // independent of the optional crown short-press binding.
            if (escapeAt == 0L) {
                if (!pressed || repeat) return false
                escapeAt = now + InputProtocol.HOLD
            } else if (!pressed) escapeAt = 0
            return !observing
        }
        if (mask and bit == 0) return false
        if (down and bit == 0) {
            if (!pressed || repeat) return false
            presses[index]++
            down = down or bit
            if (bit == CROWN) escapeAt = now + InputProtocol.HOLD
        } else if (!pressed) {
            down = down and bit.inv()
            if (bit == CROWN) escapeAt = 0
        }
        return true
    }

    fun escape(now: Long): Boolean {
        if (escapeAt == 0L || now < escapeAt) return false
        escapeAt = 0
        return true
    }
}
