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

/** Version fallback and the initial projection exchange can retry before the first POS1. */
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

    private fun connect(version: Stream.Version, retry: Boolean): Stream.Offer {
        val current = socket
        current.tcpNoDelay = true
        current.connect(connection.address, if (retry) 2_000 else 5_000)
        current.soTimeout = if (retry) 3_000 else 10_000
        input = DataInputStream(current.getInputStream().buffered(64 * 1024))
        return connection.negotiate(input, current.getOutputStream(), version)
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

    fun negotiate(hevc: Boolean = false, hands: Boolean = false, controls: Boolean = false): Stream.Offer {
        val first = when {
            controls && hevc -> Stream.Version.PSP9
            controls -> Stream.Version.PSP8
            hands && hevc -> Stream.Version.PSP7
            hands -> Stream.Version.PSP6
            hevc -> Stream.Version.PSP5
            else -> Stream.Version.PSP4
        }
        var version = first
        while (true) {
            try {
                original = connect(version, retry = version != first)
                return original
            } catch (e: Connection.NoReply) {
                version = when (version) {
                    Stream.Version.PSP9 -> Stream.Version.PSP7
                    Stream.Version.PSP8 -> Stream.Version.PSP6
                    Stream.Version.PSP7 -> Stream.Version.PSP5
                    Stream.Version.PSP6 -> Stream.Version.PSP4
                    Stream.Version.PSP5 -> Stream.Version.PSP4
                    Stream.Version.PSP4 -> Stream.Version.PSP3
                    Stream.Version.PSP3 -> throw e
                }
                replaceSocket()
            }
        }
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

    fun accept(optics: Optics, peripheralVrs: Boolean = false, dynamic: Boolean = false,
               handsReady: Boolean = false,
               onRetry: (IOException) -> Unit = {}): Stream {
        check(!attempted)
        attempted = true
        val resize = dynamic && original.layout?.legend == true
        fun reconnect(error: IOException): Stream.Offer {
            if (!recoverable(error)) throw error
            replaceSocket()
            onRetry(error)
            val next = connect(checkNotNull(original.version), retry = true)
            require(next.config == original.config && next.layout == original.layout) {
                "电脑端画面或眼动设置已更改，请重新连接"
            }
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
            return initial.accept(optics, peripheralVrs, resize, handsReady)
        } catch (error: IOException) {
            val modern = original.version?.requiresVid4 == true
            if (initial !== original && (!resize || modern)) throw error
            val next = reconnect(error)
            // A host answering PSP5 or newer already understands XRD0/XRD1.
            if (modern) return next.accept(optics, peripheralVrs, dynamic = true, handsReady = handsReady)
            // Older VID4 hosts may only accept XRV1 or even just XRF2.
            // Downgrade strictly before the first POS1, never on a live session.
            if (resize && peripheralVrs) {
                try {
                    return next.accept(optics, peripheralVrs = true)
                } catch (legacy: IOException) {
                    return reconnect(legacy).accept(optics)
                }
            }
            return next.accept(optics)
        }
    }

    override fun close() {
        runCatching { active.getAndSet(null)?.close() }
    }
}
