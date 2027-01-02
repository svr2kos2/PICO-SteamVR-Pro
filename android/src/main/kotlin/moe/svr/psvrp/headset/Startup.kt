package moe.svr.psvrp.headset

import moe.svr.psvrp.headset.protocol.END1
import moe.svr.psvrp.headset.protocol.Optics
import moe.svr.psvrp.headset.protocol.Stream
import java.io.DataInputStream
import java.io.EOFException
import java.io.IOException
import java.io.OutputStream
import java.net.Socket
import java.net.SocketException
import java.net.SocketTimeoutException
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException
import java.util.concurrent.atomic.AtomicReference

/** The initial projection exchange can retry before the first POS1. */
internal class Startup(
    private val connection: Connection,
    private val newSocket: () -> Socket = { Socket() },
) : AutoCloseable {
    private val active = AtomicReference<Socket?>(newSocket())
    private lateinit var input: DataInputStream
    private lateinit var original: Stream.Offer
    private var interrupted: IOException? = null
    private var attempted = false
    private var requestedId: ByteArray? = null
    @Volatile private var acceptedId: ByteArray? = null

    val socket: Socket get() = active.get() ?: throw Stream.HostStopped()
    val resumeId: ByteArray? get() = acceptedId?.copyOf()

    private fun open(retry: Boolean): OutputStream {
        val current = socket
        current.tcpNoDelay = true
        current.connect(connection.address, if (retry) 2_000 else 5_000)
        current.soTimeout = if (retry) 3_000 else 10_000
        input = DataInputStream(current.getInputStream().buffered(64 * 1024))
        return current.getOutputStream()
    }

    private fun connect(features: Stream.Features, retry: Boolean): Stream.Offer {
        // Each replacement before POS1 needs a new offer. Only an explicit
        // wake-up or preview return may send RSM1 with the original session's ID.
        acceptedId = null
        val output = open(retry)
        val id = connection.session(input, output, requestedId)
        return connection.negotiate(input, output, features).also { acceptedId = id }
    }

    private fun replaceSocket() {
        val previous = socket
        val replacement = newSocket()
        if (!active.compareAndSet(previous, replacement)) {
            replacement.close()
            throw Stream.HostStopped()
        }
        runCatching { previous.close() }
    }

    fun negotiate(features: Stream.Features, resumeId: ByteArray? = null): Stream.Offer {
        requestedId = resumeId?.copyOf()
        original = connect(features, retry = false)
        return original
    }

    private fun recoverable(error: IOException) = active.get() != null &&
        (error is EOFException || error is SocketException || error is SocketTimeoutException)

    /** During this phase only an explicit stop may precede the headset's XRF2. */
    private fun checkStop() {
        input.mark(4)
        try {
            if (input.readInt() == END1) throw Stream.HostStopped()
        } finally {
            input.reset()
        }
    }

    fun awaitPermission(decision: CompletableFuture<Boolean>): Boolean {
        val until = System.nanoTime() + TimeUnit.SECONDS.toNanos(45)
        socket.soTimeout = 200
        while (!decision.isDone && active.get() != null && System.nanoTime() < until) {
            try {
                checkStop()
            } catch (_: SocketTimeoutException) {
                // Silence is expected while waiting for the user's decision.
            } catch (error: IOException) {
                if (!recoverable(error)) throw error
                // Wait for this same dialog. Reconnect only once the real VIEW sample is ready.
                interrupted = error
                try {
                    decision.get((until - System.nanoTime()).coerceAtLeast(0), TimeUnit.NANOSECONDS)
                } catch (_: TimeoutException) {
                    decision.complete(false)
                }
            }
        }
        decision.complete(false)
        return decision.getNow(false)
    }

    fun accept(optics: Optics, peripheralVrs: Boolean = false,
               handsReady: Boolean = false,
               onRetry: (IOException) -> Unit = {}): Stream {
        check(!attempted)
        attempted = true
        fun reconnect(error: IOException): Stream.Offer {
            if (!recoverable(error)) throw error
            replaceSocket()
            onRetry(error)
            val next = connect(checkNotNull(original.features), retry = true)
            if (!(next.config == original.config && next.layout == original.layout &&
                next.features?.floor == original.features?.floor &&
                next.features?.telemetry == original.features?.telemetry &&
                next.switchableAnchors == original.switchableAnchors &&
                (original.switchableAnchors || next.anchors == original.anchors))) throw SettingsChanged()
            if (input.available() > 0) checkStop()
            return next
        }
        // A disconnection during a permission prompt says nothing about the
        // host's capabilities. Send the original request on its replacement.
        val initial = try {
            interrupted?.let { throw it }
            socket.soTimeout = 15_000
            if (input.available() > 0) checkStop()
            original
        } catch (error: IOException) {
            reconnect(error)
        }
        try {
            return initial.accept(optics, peripheralVrs, handsReady)
        } catch (error: IOException) {
            if (initial !== original) throw error
            return reconnect(error).accept(optics, peripheralVrs, handsReady)
        }
    }

    override fun close() {
        runCatching { active.getAndSet(null)?.close() }
    }
}

internal class SettingsChanged : IllegalArgumentException("PC settings changed")
