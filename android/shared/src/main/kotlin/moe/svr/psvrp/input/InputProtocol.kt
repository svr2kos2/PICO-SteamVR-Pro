package moe.svr.psvrp.input

import android.os.Message
import android.os.Messenger
import android.os.RemoteException

/** Local, signature-only Binder contract. Delayed messages must never extend a capture lease. */
internal object InputProtocol {
    const val PACKAGE = "moe.svr.psvrp.input"
    const val BRIDGE = "$PACKAGE.InputBridge"
    const val SERVICE = "$PACKAGE.CrownService"
    const val LEASE = 1
    const val STATUS = 2
    const val KEY = 3
    const val TURN = 4
    const val PAUSE = 5
    const val UNBOUND = -1
    const val ROTATE = 16
    const val HOME = 32
    // Lease only. Never persist as part of the user's capture selection.
    const val OBSERVE = 64
    const val OBSERVE_KEY = "observe"
    const val TIMEOUT = 250L
    const val HOLD = 3_000L
    const val SENT = "sent"
    const val DELTA = "delta"

    fun send(to: Messenger?, what: Int, token: Int, value: Int = 0, reply: Messenger? = null,
             timestamp: Long = 0, delta: Long = 0): Boolean {
        if (to == null) return false
        // Older companions reject arg2 > 63. They can ignore the extra and
        // confirm the original capture mask without disabling mapped keys.
        val message = Message.obtain(null, what, token, if (what == LEASE) value and 63 else value)
        if (what == LEASE && value and OBSERVE != 0) message.data.putBoolean(OBSERVE_KEY, true)
        message.replyTo = reply
        if (what == LEASE || what == STATUS) message.data.putLong(SENT, timestamp)
        if (what == TURN) message.data.putLong(DELTA, delta)
        return try {
            to.send(message)
            true
        } catch (_: RemoteException) { false }
    }
}
