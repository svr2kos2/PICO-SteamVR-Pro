package dev.svr2k.psvrp.input

/** One foreground subscription. Use elapsed time on both sides, including time asleep. */
internal class CaptureLease {
    var selection = 0
        private set
    var deadline = 0L
        private set
    val buttons = CrownButtons()
    fun active(now: Long) = selection != 0 && now < deadline

    fun renew(flags: Int, sent: Long, now: Long): Boolean {
        if (flags !in 1..63 || sent <= 0 || now - sent !in 0 until InputProtocol.TIMEOUT) return false
        if (selection != flags || !active(now)) buttons.reset(flags)
        selection = flags
        deadline = sent + InputProtocol.TIMEOUT
        return true
    }

    fun clear() {
        buttons.reset(0)
        selection = 0
        deadline = 0
    }
}
