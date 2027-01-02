package moe.svr.psvrp.headset

import java.util.concurrent.CompletableFuture
import java.util.concurrent.Executor

/** One per video connection. Permission and disk work can outlive a toggle or a reconnect. */
internal class LiveAnchorAccess<T : Any>(
    private val ui: Executor,
    private val wanted: () -> Boolean,
    private val allowed: () -> Boolean,
    private val open: () -> CompletableFuture<T>,
    private val attach: (T) -> Unit,
    private val failed: () -> Unit,
) : () -> Unit {
    private var pending = false // UI thread only

    override fun invoke() = ui.execute {
        if (pending || !wanted() || !allowed()) return@execute
        pending = true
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
}
