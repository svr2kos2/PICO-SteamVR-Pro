package dev.svr2k.psvrp.headset

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.AccessibilityServiceInfo
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.SystemClock
import android.provider.Settings
import android.util.Log
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityManager
import kotlin.math.roundToInt

/** Bound solely by Android. No window events, screen access, gesture injection or separate IPC. */
class CrownService : AccessibilityService() {
    companion object {
        @Volatile internal var bound: CrownService? = null
            private set

        internal fun granted(context: Context): Boolean? {
            val component = ComponentName(context, CrownService::class.java)
            // On wake, a granted service can be temporarily missing from the bound list.
            // This is only the grant. Capturing events still requires an actual binding.
            var inaccessible = false
            val saved = try {
                Settings.Secure.getString(context.contentResolver, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES)
            } catch (_: RuntimeException) {
                inaccessible = true
                null
            }
            if (saved != null) return saved.splitToSequence(':').any {
                ComponentName.unflattenFromString(it) == component
            }
            return try {
                val listed = context.getSystemService(AccessibilityManager::class.java)
                    .getEnabledAccessibilityServiceList(AccessibilityServiceInfo.FEEDBACK_ALL_MASK).any {
                        val service = it.resolveInfo.serviceInfo
                        service.packageName == context.packageName && service.name == component.className
                    }
                if (!listed && inaccessible) null else listed
            } catch (_: RuntimeException) { null }
        }
    }

    private var owner: CrownController? = null
    private var selection = 0
    private var since = 0L

    internal fun connected(): Boolean? = try {
        serviceInfo != null && bound === this
    } catch (_: RuntimeException) { null }

    override fun onServiceConnected() {
        if (configure(null, 0)) bound = this
    }

    /** A stale service after device sleep may have lost its connection without onUnbind. */
    private fun configure(target: CrownController?, settings: Int): Boolean {
        val filter = AccessibilityServiceInfo.FLAG_REQUEST_FILTER_KEY_EVENTS
        val keys = settings and 15 != 0 || CrownState.navigation(settings)
        val sources = if (settings and CrownState.ROTATE != 0) InputDevice.SOURCE_ROTARY_ENCODER else 0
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
            Log.w(TAG, "Crown input unavailable, waiting for Android to reconnect", error)
            false
        }
    }

    internal fun capture(target: CrownController, settings: Int): Boolean {
        if (owner != null && owner !== target) return false
        if (settings == 0) {
            if (owner === target) configure(null, 0)
            return false
        }
        return (owner === target && settings == selection) || configure(target, settings)
    }

    override fun onMotionEvent(event: MotionEvent) {
        val target = owner ?: return
        if (selection and CrownState.ROTATE == 0 || event.actionMasked != MotionEvent.ACTION_SCROLL ||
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
        target?.refresh()
        return super.onUnbind(intent)
    }

    override fun onInterrupt() { owner?.pause() }
    override fun onAccessibilityEvent(event: AccessibilityEvent) {}
}
