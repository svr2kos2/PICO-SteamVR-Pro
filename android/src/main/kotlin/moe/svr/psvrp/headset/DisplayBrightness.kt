package moe.svr.psvrp.headset

import android.content.Context
import android.provider.Settings
import moe.svr.psvrp.headset.protocol.DisplayCommand
import kotlin.math.roundToInt

/** Coalesce input on the socket, access the system setting only on the UI heartbeat. */
internal class DisplayBrightness {
    private var subscribed = false
    private var pending: Float? = null
    private var turns = 0f
    private var position = 0f
    private var last = -1
    private var nextRead = 0L
    private var report = 0
    var rejected = false
        private set

    @Synchronized fun offer(command: DisplayCommand) {
        subscribed = true
        when (command) {
            DisplayCommand.Query -> Unit
            is DisplayCommand.Set -> {
                pending = command.level
                turns = 0f
            }
            is DisplayCommand.Turn -> turns = (turns + command.delta).coerceIn(-1f, 1f)
        }
    }

    fun poll(context: Context, now: Long): Int = refresh(now, {
        runCatching { Settings.System.getInt(context.contentResolver, Settings.System.SCREEN_BRIGHTNESS) }.getOrNull()
    }, {
        runCatching { Settings.System.canWrite(context) }.getOrDefault(false)
    }, { value ->
        runCatching {
            Settings.System.putInt(context.contentResolver, Settings.System.SCREEN_BRIGHTNESS, value)
        }.getOrDefault(false)
    })

    // Base turns on the current setting, retaining sub-step travel between integer writes.
    fun refresh(now: Long, read: () -> Int?, allowed: () -> Boolean, write: (Int) -> Boolean): Int {
        val level: Float?
        val delta: Float
        synchronized(this) {
            if (!subscribed) return 0
            level = pending
            delta = turns
            pending = null
            turns = 0f
        }
        if (now < nextRead && level == null && delta == 0f) return report
        nextRead = now + 1000
        report = 0
        val current = read()?.takeIf { it in 0..255 } ?: return 0
        if (current != last) position = current / 255f
        last = current
        val writable = allowed()
        if (!writable) rejected = false
        if (writable && (level != null || delta != 0f)) {
            position = ((level ?: position) + delta).coerceIn(.04f, 1f)
            val target = (position * 255).roundToInt()
            if (target != current) {
                val accepted = write(target)
                last = read()?.takeIf { it in 0..255 } ?: return 0
                rejected = !accepted || last != target
                if (rejected) position = last / 255f
            }
        }
        // Never echo the requested value as a successful write.
        report = (last * 100f / 255).roundToInt().coerceAtLeast(1) + if (writable) 0 else 100
        return report
    }
}
