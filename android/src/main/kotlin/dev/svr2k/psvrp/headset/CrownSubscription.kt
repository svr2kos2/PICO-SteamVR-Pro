package dev.svr2k.psvrp.headset

import dev.svr2k.psvrp.input.InputProtocol as Wire

/** Reject late replies (including a previous stream with the same selection). */
internal class CrownSubscription {
    var token = 0
        private set
    var requested = 0
        private set
    private var confirmed = Wire.UNBOUND
    private var expires = 0L

    fun bound(now: Long) = confirmed >= 0 && now < expires
    fun armed(now: Long) = requested != 0 && confirmed == requested && bound(now)

    fun change(selection: Int) {
        token++
        requested = selection
        confirmed = Wire.UNBOUND
        expires = 0
    }

    // Force a zero baseline before a late renewal can resurrect held keys.
    fun expire(now: Long): Boolean {
        if (confirmed <= 0 || now < expires) return false
        change(requested)
        return true
    }

    fun status(id: Int, selection: Int, sent: Long, now: Long): Boolean {
        if (id != token || selection != requested && selection != Wire.UNBOUND) return false
        if (selection != Wire.UNBOUND && (sent <= 0 || now - sent !in 0 until Wire.TIMEOUT)) return false
        val changed = confirmed != selection || !bound(now) && selection >= 0
        confirmed = selection
        expires = if (selection == 0) sent + 1_500 else sent + Wire.TIMEOUT
        return changed
    }
}
