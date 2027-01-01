package moe.svr.psvrp.input

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.AccessibilityServiceInfo
import android.content.Intent
import android.os.SystemClock
import android.util.Log
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.accessibility.AccessibilityEvent
import kotlin.math.roundToInt

/** Bound solely by Android. No window events, screen access, gesture injection or networking. */
class CrownService : AccessibilityService() {
    companion object {
        @Volatile internal var bound: CrownService? = null
            private set
    }

    private var owner: InputBridge? = null
    private var selection = 0
    private var since = 0L

    internal fun connected(): Boolean? = try {
        serviceInfo != null && bound === this
    } catch (_: RuntimeException) { null }

    override fun onServiceConnected() {
        if (configure(null, 0)) bound = this
    }

    /** A stale service after device sleep may have lost its connection without onUnbind. */
    private fun configure(target: InputBridge?, settings: Int): Boolean {
        val filter = AccessibilityServiceInfo.FLAG_REQUEST_FILTER_KEY_EVENTS
        val keys = settings and (15 or InputProtocol.HOME or InputProtocol.OBSERVE) != 0
        val sources = if (settings and InputProtocol.ROTATE != 0) InputDevice.SOURCE_ROTARY_ENCODER else 0
        owner = null
        selection = 0
        return try {
            val info = checkNotNull(serviceInfo)
            info.motionEventSources = sources
            info.flags = if (keys) info.flags or filter else info.flags and filter.inv()
            serviceInfo = info
            val actual = checkNotNull(serviceInfo)
            check(actual.motionEventSources == sources && (actual.flags and filter != 0) == keys)
            selection = settings
            since = SystemClock.uptimeMillis()
            owner = target
            true
        } catch (error: RuntimeException) {
            if (bound === this) bound = null
            // Do not revoke the user's grant. Try to give back rotary dispatch even after a partial change.
            runCatching {
                serviceInfo?.let { info ->
                    info.motionEventSources = 0
                    info.flags = info.flags and filter.inv()
                    serviceInfo = info
                }
            }
            Log.w("PSVRP-Input", "Crown input unavailable, waiting for Android to reconnect", error)
            false
        }
    }

    internal fun capture(target: InputBridge, settings: Int): Boolean {
        if (owner != null && owner !== target) return false
        if (settings == 0) {
            if (owner === target) configure(null, 0)
            return false
        }
        return (owner === target && settings == selection) || configure(target, settings)
    }

    override fun onMotionEvent(event: MotionEvent) {
        val target = owner ?: return
        if (selection and InputProtocol.ROTATE == 0 || event.actionMasked != MotionEvent.ACTION_SCROLL ||
            !event.isFromSource(InputDevice.SOURCE_ROTARY_ENCODER) || event.eventTime < since ||
            event.device?.name != "angle_sensor") return
        fun angle(value: Float) = if (value.isFinite()) value.roundToInt().toLong() else 0L
        var delta = angle(event.getAxisValue(MotionEvent.AXIS_SCROLL))
        for (i in 0 until event.historySize) {
            if (event.getHistoricalEventTime(i) >= since)
                delta += angle(event.getHistoricalAxisValue(MotionEvent.AXIS_SCROLL, i))
        }
        if (delta != 0L) target.turn(delta)
    }

    override fun onKeyEvent(event: KeyEvent): Boolean {
        val target = owner ?: return false
        if (event.action != KeyEvent.ACTION_DOWN && event.action != KeyEvent.ACTION_UP ||
            event.downTime < since || event.device?.name != "angle_sensor") return false
        return target.key(event.scanCode, event.action == KeyEvent.ACTION_DOWN, event.repeatCount != 0)
    }

    override fun onUnbind(intent: Intent): Boolean {
        if (bound === this) bound = null
        val target = owner
        owner = null
        target?.unavailable()
        return super.onUnbind(intent)
    }

    override fun onInterrupt() { owner?.pause() }
    override fun onAccessibilityEvent(event: AccessibilityEvent) {}
}
