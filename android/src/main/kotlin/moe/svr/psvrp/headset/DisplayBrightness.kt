package moe.svr.psvrp.headset

import android.content.Context
import android.provider.Settings
import kotlin.math.roundToInt

/** Read-only XHI2 telemetry. Only the PC can change the display through ADB. */
internal class DisplayBrightness {
    @Volatile private var subscribed = false
    private var nextRead = 0L
    private var report = 0

    fun subscribe() { subscribed = true }

    fun poll(context: Context, now: Long): Int = refresh(now) {
        runCatching { Settings.System.getInt(context.contentResolver, Settings.System.SCREEN_BRIGHTNESS) }.getOrNull()
    }

    fun refresh(now: Long, read: () -> Int?): Int {
        if (!subscribed) return 0
        if (now >= nextRead) {
            nextRead = now + 1000
            report = read()?.takeIf { it in 0..255 }?.let {
                (it * 100f / 255).roundToInt().coerceAtLeast(1)
            } ?: 0
        }
        return report
    }
}
