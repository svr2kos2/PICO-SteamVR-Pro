package moe.svr.psvrp.headset

import java.util.concurrent.CompletableFuture
import java.util.concurrent.Executor

/** A user decision belongs to the selected PC across wake and preview resumes. */
internal class AnchorPermission(private val prompt: () -> Unit) {
    val decision = CompletableFuture<Boolean>()
    private var prompted = false

    // UI thread only. Never call Startup.awaitPermission on a live video socket.
    fun request(): CompletableFuture<Boolean> {
        if (!prompted && !decision.isDone) {
            prompted = true
            try {
                prompt()
            } catch (_: RuntimeException) {
                decision.complete(false)
            }
        }
        return decision
    }
}

/** One per video connection. Permission and disk work can outlive a toggle or a reconnect. */
internal class LiveAnchorAccess<T : Any>(
    private val ui: Executor,
    private val wanted: () -> Boolean,
    private val allowed: () -> Boolean,
    private val permission: AnchorPermission,
    private val open: () -> CompletableFuture<T>,
    private val attach: (T) -> Unit,
    private val failed: () -> Unit,
) : () -> Unit {
    private var pending = false // UI thread only

    override fun invoke() = ui.execute {
        if (pending || !wanted()) return@execute
        pending = true
        val result = if (allowed()) CompletableFuture.completedFuture(true) else permission.request()
        result.whenCompleteAsync({ granted, error ->
            if (error != null || !granted || !wanted() || !allowed()) {
                // Clear pending in this very UI task. A new enable can already
                // be queued immediately behind the permission result.
                pending = false
                if (error != null) failed()
            } else {
                try {
                    open().whenCompleteAsync({ store, failure ->
                        pending = false
                        if (failure != null) failed()
                        else if (wanted() && allowed()) attach(store)
                    }, ui)
                } catch (_: RuntimeException) {
                    pending = false
                    failed()
                }
            }
        }, ui)
    }
}
