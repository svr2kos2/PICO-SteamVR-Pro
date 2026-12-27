package dev.svr2k.psvrp.headset

import dev.svr2k.psvrp.headset.protocol.END1
import dev.svr2k.psvrp.headset.protocol.Optics
import dev.svr2k.psvrp.headset.protocol.Stream
import java.io.DataInputStream
import java.io.EOFException
import java.io.IOException
import java.net.Socket
import java.net.SocketException
import java.net.SocketTimeoutException
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException
import java.util.concurrent.atomic.AtomicReference

/** Only the initial projection exchange may replace the socket. No POS1 has been sent yet. */
internal class Startup(
    private val connection: Connection,
    private val newSocket: () -> Socket = { Socket() },
) : AutoCloseable {
    private val active = AtomicReference<Socket?>(newSocket())
    private lateinit var input: DataInputStream
    private lateinit var original: Stream.Offer
    private var interrupted: IOException? = null
    private var attempted = false

    val socket: Socket get() = active.get() ?: throw Stream.HostStopped()

    private fun connect(retry: Boolean): Stream.Offer {
        val current = socket
        current.tcpNoDelay = true
        current.connect(connection.address, if (retry) 2_000 else 5_000)
        current.soTimeout = if (retry) 3_000 else 10_000
        input = DataInputStream(current.getInputStream().buffered(64 * 1024))
        return connection.negotiate(input, current.getOutputStream())
    }

    fun negotiate(): Stream.Offer = connect(false).also { original = it }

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

    fun accept(optics: Optics, onRetry: (IOException) -> Unit = {}): Stream {
        check(!attempted)
        attempted = true
        try {
            interrupted?.let { throw it }
            socket.soTimeout = 15_000
            if (input.available() > 0) checkStop()
            return original.accept(optics)
        } catch (error: IOException) {
            if (!recoverable(error)) throw error
            val previous = socket
            val replacement = newSocket()
            if (!active.compareAndSet(previous, replacement)) {
                replacement.close()
                throw Stream.HostStopped()
            }
            runCatching { previous.close() }
            onRetry(error)
        }

        val next = connect(true)
        require(next.config == original.config && next.layout == original.layout) {
            "电脑端画面或眼动设置已更改，请重新连接"
        }
        if (input.available() > 0) checkStop()
        return next.accept(optics)
    }

    override fun close() {
        runCatching { active.getAndSet(null)?.close() }
    }
}
