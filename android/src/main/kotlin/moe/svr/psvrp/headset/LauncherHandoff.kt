package moe.svr.psvrp.headset

import java.lang.ref.WeakReference
import java.util.UUID

// Main thread only. XR can outlive its launcher or submit a new first frame
// after wake. Neither should close an unrelated Shared Space window.
internal class LauncherHandoff<T : Any> {
    private var owner: WeakReference<T>? = null
    private var ticket: String? = null

    fun begin(window: T): String {
        owner = WeakReference(window)
        return UUID.randomUUID().toString().also { ticket = it }
    }

    fun pending(window: T): Boolean = owner?.get() === window

    fun take(id: String?): T? {
        if (id == null || id != ticket) return null
        val window = owner?.get()
        owner = null
        ticket = null
        return window
    }
}

internal const val LAUNCHER_TICKET = "launcherTicket"
internal val launcherHandoff = LauncherHandoff<MainActivity>()
