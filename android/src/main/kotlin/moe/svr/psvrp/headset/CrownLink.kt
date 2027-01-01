package moe.svr.psvrp.headset

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.Message
import android.os.Messenger
import android.os.SystemClock
import moe.svr.psvrp.input.InputProtocol as Wire
import kotlin.math.abs

/** Bound only inside an authorized foreground stream. All callbacks are on the main looper. */
internal class CrownLink(private val context: Context, private val owner: CrownController) {
    private val subscription = CrownSubscription()
    private val inbox = Messenger(Handler(Looper.getMainLooper()) { message ->
        if (remote != null && message.sendingUid == uid && message.arg1 == subscription.token)
            receive(message)
        true
    })
    private var uid = -1
    private var connection: ServiceConnection? = null
    private var remote: Messenger? = null
    private var retryAt = 0L
    private var pollAt = 0L
    private val component = ComponentName(Wire.PACKAGE, Wire.BRIDGE)

    private fun receive(message: Message) {
        val now = SystemClock.elapsedRealtime()
        if (subscription.expire(now)) {
            owner.refresh()
            return
        }
        when (message.what) {
            Wire.STATUS -> if (subscription.status(message.arg1, message.arg2, message.data.getLong(Wire.SENT), now))
                owner.refresh()
            Wire.PAUSE -> if (subscription.requested != 0) owner.pause()
            Wire.TURN -> if (armed(now)) owner.turn(message.data.getLong(Wire.DELTA))
            Wire.KEY -> if (armed(now)) owner.key(abs(message.arg2), message.arg2 > 0, false)
        }
    }

    private inner class Connection : ServiceConnection {
        override fun onServiceConnected(name: ComponentName, binder: IBinder) {
            if (connection !== this || name != component) return
            remote = Messenger(binder)
            pollAt = 0
            owner.refresh()
        }

        override fun onServiceDisconnected(name: ComponentName) = lost()
        override fun onBindingDied(name: ComponentName) = lost()
        override fun onNullBinding(name: ComponentName) = lost()

        private fun lost() {
            if (connection !== this) return
            close()
            owner.refresh()
        }
    }

    private fun connect(now: Long) {
        if (now < retryAt) return
        if (connection != null) close()
        retryAt = now + 2_000
        if (!HeadsetSetup.trustedInput(context)) return
        val next = Connection()
        connection = next
        try {
            uid = context.packageManager.getPackageUid(Wire.PACKAGE, 0)
            if (!context.bindService(Intent().setComponent(component), next, Context.BIND_AUTO_CREATE)) close()
        } catch (_: Exception) { close() }
    }

    fun bound(now: Long) = subscription.bound(now)
    fun armed(now: Long) = subscription.armed(now)
    fun observing(now: Long) = subscription.observing(now)

    fun update(selection: Int, now: Long) {
        if (remote == null) {
            connect(now)
            return
        }
        if (selection != subscription.requested) {
            subscription.change(selection)
            pollAt = 0
        } else if (subscription.expire(now)) {
            pollAt = 0
        }
        if (now < pollAt) return
        pollAt = now + if (selection == 0) 1_000 else 50
        if (!Wire.send(remote, Wire.LEASE, subscription.token, selection, inbox, now)) close()
    }

    fun close() {
        val old = connection ?: return
        subscription.change(0)
        Wire.send(remote, Wire.LEASE, subscription.token, 0, inbox, SystemClock.elapsedRealtime())
        connection = null
        remote = null
        uid = -1
        runCatching { context.unbindService(old) }
    }
}
