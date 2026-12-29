package moe.svr.psvrp.headset

import java.util.UUID

// The launcher and the immersive activity can be visible at the same time.
// A tap owns the slot until the XR worker has released its resources.
internal val anchorPreviews = PreviewSessions()

internal class PreviewSessions {
    class Session(val id: UUID) {
        @Volatile var exiting = false
            internal set
        internal var cancelWait: (() -> Unit)? = null
    }

    @Volatile var current: Session? = null
        private set
    @Volatile var changed: (() -> Unit)? = null

    @Synchronized fun reserve(id: UUID): Session? {
        if (current != null) return null
        val session = Session(id)
        current = session
        changed?.invoke()
        return session
    }

    // A PC request or a direct launch may arrive without a launcher reservation.
    @Synchronized fun enter(id: UUID, cancelWait: () -> Unit = {}): Session? {
        val session = current ?: reserve(id) ?: return null
        if (session.id != id || session.cancelWait != null) return null
        session.cancelWait = cancelWait
        if (session.exiting) cancelWait()
        return session
    }

    @Synchronized fun exit(session: Session) {
        if (current !== session || session.exiting) return
        session.exiting = true
        session.cancelWait?.invoke()
        changed?.invoke()
    }

    @Synchronized fun reject(id: UUID) {
        current?.takeIf { it.id == id && it.cancelWait == null }?.let(::finish)
    }

    @Synchronized fun finish(session: Session) {
        if (current !== session) return
        current = null
        changed?.invoke()
    }
}
