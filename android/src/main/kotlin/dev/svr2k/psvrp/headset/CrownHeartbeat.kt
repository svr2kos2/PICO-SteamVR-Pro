package dev.svr2k.psvrp.headset

/** Main looper only. The current foreground interval owns exactly one timer. */
internal class CrownHeartbeat(
    private val post: (Runnable, Long) -> Unit,
    private val remove: (Runnable) -> Unit,
    private val refresh: () -> Unit,
    private val release: () -> Unit,
) {
    private var timer: Runnable? = null
    private var closed = false
    val active get() = timer != null

    fun update(foreground: Boolean) {
        if (!foreground || closed) {
            val old = timer ?: return
            timer = null
            remove(old)
            release()
            return
        }
        if (timer == null) {
            // Wake may precede the new stream's first pose. Keep polling even
            // when the first refresh has no live client to attach to yet.
            val next = object : Runnable {
                override fun run() {
                    if (timer !== this) return
                    refresh()
                    if (timer === this) post(this, 50)
                }
            }
            timer = next
            post(next, 50)
        }
        refresh()
    }

    fun close() {
        closed = true
        update(false)
    }
}
