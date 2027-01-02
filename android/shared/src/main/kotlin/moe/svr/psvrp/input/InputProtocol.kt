package moe.svr.psvrp.input

import android.content.Intent
import android.net.Uri
import android.os.Message
import android.os.Messenger
import android.os.RemoteException

/** Local, signature-only Binder contract. Delayed messages must never extend a capture lease. */
internal object InputProtocol {
    const val HEADSET = "moe.svr.psvrp.headset"
    const val PACKAGE = "moe.svr.psvrp.input"
    fun uninstallIntent() = Intent(Intent.ACTION_DELETE, Uri.fromParts("package", PACKAGE, null))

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
    const val TIMEOUT = 250L
    const val HOLD = 3_000L
    const val SENT = "sent"
    const val DELTA = "delta"

    fun send(to: Messenger?, what: Int, token: Int, value: Int = 0, reply: Messenger? = null,
             timestamp: Long = 0, delta: Long = 0): Boolean {
        if (to == null) return false
        val message = Message.obtain(null, what, token, value)
        message.replyTo = reply
        if (what == LEASE || what == STATUS) message.data.putLong(SENT, timestamp)
        if (what == TURN) message.data.putLong(DELTA, delta)
        return try {
            to.send(message)
            true
        } catch (_: RemoteException) { false }
    }
}
