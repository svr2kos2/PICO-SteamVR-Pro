package moe.svr.psvrp.input

import android.app.Service
import android.content.Intent
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.Message
import android.os.Messenger
import android.os.SystemClock
import moe.svr.psvrp.input.InputProtocol as Wire

/** Signature permission at bind time, known client UID on every request. No network or polling. */
class InputBridge : Service() {
    private val main = Handler(Looper.getMainLooper())
    private val inbox = Messenger(Handler(Looper.getMainLooper()) { message ->
        if (message.what == Wire.LEASE && message.sendingUid == headsetUid) receive(message)
        true
    })
    private val headsetUid by lazy {
        runCatching { packageManager.getPackageUid("moe.svr.psvrp.headset", 0) }.getOrNull()
    }

    private var peer: Messenger? = null
    private var token = 0
    private var suspended = false
    private val lease = CaptureLease()
    private var service: CrownService? = null
    private var checkAt = 0L
    private val watchdog = Runnable { unavailable() }
    private val escape = Runnable {
        val now = SystemClock.elapsedRealtime()
        if (lease.active(now) && lease.buttons.escape(now)) pause()
    }

    override fun onBind(intent: Intent): IBinder = inbox.binder
    override fun onUnbind(intent: Intent): Boolean {
        release()
        return false
    }

    override fun onDestroy() {
        release()
        super.onDestroy()
    }

    private fun receive(message: Message) {
        val caller = message.replyTo ?: return
        if (message.arg2 !in 0..63) return
        val selection = message.arg2 or (if (message.data.getBoolean(Wire.OBSERVE_KEY)) Wire.OBSERVE else 0)
        val now = SystemClock.elapsedRealtime()
        val sent = message.data.getLong(Wire.SENT)
        if (sent <= 0 || now - sent !in 0 until Wire.TIMEOUT) return
        if (selection == 0) {
            if (peer == caller) release()
            val bound = CrownService.bound?.connected() == true
            Wire.send(caller, Wire.STATUS, message.arg1, if (bound) 0 else Wire.UNBOUND, timestamp = sent)
            return
        }
        if (caller != peer || token != message.arg1) {
            release()
            peer = caller
            token = message.arg1
        }
        if (suspended) {
            emit(Wire.PAUSE)
            return
        }
        val current = CrownService.bound
        if (current == null || (service !== current || now >= checkAt) && current.connected() != true) {
            unavailable()
            return
        }
        if (service !== current || now >= checkAt) checkAt = now + 1_000
        if (!lease.renew(selection, sent, now) || !current.capture(this, selection)) {
            unavailable()
            return
        }
        service = current
        main.removeCallbacks(watchdog)
        main.postDelayed(watchdog, lease.deadline - now)
        emit(Wire.STATUS, selection, timestamp = sent)
    }

    private fun stopCapture() {
        main.removeCallbacks(watchdog)
        main.removeCallbacks(escape)
        service?.capture(this, 0)
        service = null
        lease.clear()
    }

    private fun release() {
        stopCapture()
        peer = null
        suspended = false
    }

    private fun emit(what: Int, value: Int = 0, timestamp: Long = 0, delta: Long = 0): Boolean {
        if (Wire.send(peer, what, token, value, timestamp = timestamp, delta = delta)) return true
        release()
        return false
    }

    fun unavailable() {
        emit(Wire.STATUS, Wire.UNBOUND)
        release()
    }

    fun pause() {
        stopCapture()
        suspended = true
        emit(Wire.PAUSE)
    }

    fun turn(delta: Long) {
        if (lease.active(SystemClock.elapsedRealtime())) emit(Wire.TURN, delta = delta)
    }

    fun key(scan: Int, down: Boolean, repeat: Boolean): Boolean {
        val now = SystemClock.elapsedRealtime()
        if (!lease.active(now)) return false
        val buttons = lease.buttons
        val previous = buttons.observed
        val escapeAt = buttons.escapeAt
        val consume = buttons.key(scan, down, repeat, now)
        if (escapeAt != buttons.escapeAt) {
            main.removeCallbacks(escape)
            if (buttons.escapeAt != 0L) main.postDelayed(escape, Wire.HOLD)
        }
        val forward = if (buttons.observing) previous != buttons.observed
            else consume && !repeat && !(scan == CrownButtons.CROWN_SCAN && buttons.privateGuard)
        if (forward && !emit(Wire.KEY, if (down) scan else -scan)) return false
        return consume
    }
}
