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
    private var requestSession = false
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

    private fun connect(version: Stream.Version, retry: Boolean): Stream.Offer {
        // Each replacement before POS1 needs a new offer. Only an explicit
        // wake-up or preview return may send RSM1 with the original session's ID.
        acceptedId = null
        var output = open(retry)
        val id = if (requestSession) connection.session(input, output, requestedId) else null
        if (requestSession && id == null) {
            check(requestedId == null)
            requestSession = false
            replaceSocket()
            output = open(retry = true)
        }
        // A legacy peer may have rejected NEW1. Never offer a preview that
        // would strand the user without a way back to their SteamVR session.
        val actual = if (id == null && version.preview) withoutPreview(version) else version
        return connection.negotiate(input, output, actual).also { acceptedId = id }
    }

    private fun withoutPreview(version: Stream.Version) = when (version) {
        Stream.Version.PSS1, Stream.Version.PSR1, Stream.Version.PSQ1, Stream.Version.PSPZ, Stream.Version.PSPX, Stream.Version.PSPV, Stream.Version.PSPT, Stream.Version.PSPP -> Stream.Version.PSPL
        Stream.Version.PSPY, Stream.Version.PSPW, Stream.Version.PSPU, Stream.Version.PSPS, Stream.Version.PSPO -> Stream.Version.PSPK
        Stream.Version.PSPR, Stream.Version.PSPN -> Stream.Version.PSPH
        Stream.Version.PSPQ, Stream.Version.PSPM -> Stream.Version.PSPG
        else -> version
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

    fun negotiate(hevc: Boolean = false, hands: Boolean = false, controls: Boolean = false,
                  anchors: Boolean = false, resumable: Boolean = false, resumeId: ByteArray? = null,
                  crown: Boolean = false, setup: Boolean = false, liveAnchors: Boolean = anchors,
                  face: Boolean = false, floor: Boolean = false, telemetry: Boolean = false,
                  av1: Boolean = false, tenBit: Boolean = false, expandedPlanar: Boolean = false): Stream.Offer {
        requestSession = resumable || resumeId != null
        requestedId = resumeId?.copyOf()
        val preview = anchors && requestSession
        val first = when {
            preview && liveAnchors && setup && face && floor && telemetry && hevc && av1 ->
                if (tenBit && expandedPlanar) Stream.Version.PSS1 else if (tenBit) Stream.Version.PSR1 else Stream.Version.PSQ1
            preview && liveAnchors && setup && face && floor && telemetry -> if (hevc) Stream.Version.PSPZ else Stream.Version.PSPY
            preview && liveAnchors && setup && face && floor -> if (hevc) Stream.Version.PSPX else Stream.Version.PSPW
            preview && liveAnchors && setup && face -> if (hevc) Stream.Version.PSPV else Stream.Version.PSPU
            preview && liveAnchors && setup -> if (hevc) Stream.Version.PSPT else Stream.Version.PSPS
            preview && liveAnchors && !crown -> if (hevc) Stream.Version.PSPR else Stream.Version.PSPQ
            preview && setup -> if (hevc) Stream.Version.PSPP else Stream.Version.PSPO
            preview && !crown -> if (hevc) Stream.Version.PSPN else Stream.Version.PSPM
            setup && hevc -> Stream.Version.PSPL
            setup -> Stream.Version.PSPK
            crown && hevc -> Stream.Version.PSPJ
            crown -> Stream.Version.PSPI
            anchors && hevc -> Stream.Version.PSPH
            anchors -> Stream.Version.PSPG
            controls && hevc && av1 && telemetry -> if (tenBit && expandedPlanar) Stream.Version.PSS9 else if (tenBit) Stream.Version.PSR9 else Stream.Version.PSQ9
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
                val tried = if (requestSession) version else withoutPreview(version)
                version = when (tried) {
                    Stream.Version.PSS1 -> Stream.Version.PSR1
                    Stream.Version.PSS9 -> Stream.Version.PSR9
                    Stream.Version.PSR1 -> Stream.Version.PSQ1
                    Stream.Version.PSR9 -> Stream.Version.PSQ9
                    Stream.Version.PSQ1 -> Stream.Version.PSPZ
                    Stream.Version.PSPZ -> Stream.Version.PSPX
                    Stream.Version.PSPY -> Stream.Version.PSPW
                    Stream.Version.PSPX -> Stream.Version.PSPV
                    Stream.Version.PSPW -> Stream.Version.PSPU
                    Stream.Version.PSPV -> Stream.Version.PSPT
                    Stream.Version.PSPU -> Stream.Version.PSPS
                    Stream.Version.PSPT -> Stream.Version.PSPP
                    Stream.Version.PSPS -> Stream.Version.PSPO
                    Stream.Version.PSPR -> Stream.Version.PSPN
                    Stream.Version.PSPQ -> Stream.Version.PSPM
                    Stream.Version.PSPP, Stream.Version.PSPO, Stream.Version.PSPN, Stream.Version.PSPM -> withoutPreview(tried)
                    Stream.Version.PSPL -> Stream.Version.PSPJ
                    Stream.Version.PSPK -> Stream.Version.PSPI
                    Stream.Version.PSPJ -> Stream.Version.PSPH
                    Stream.Version.PSPI -> Stream.Version.PSPG
                    Stream.Version.PSPH -> Stream.Version.PSP9
                    Stream.Version.PSPG -> Stream.Version.PSP8
                    Stream.Version.PSQ9 -> Stream.Version.PSP9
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
            if (!(next.config == original.config && next.layout == original.layout &&
                next.version?.floor == original.version?.floor &&
                next.version?.telemetry == original.version?.telemetry &&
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

internal class SettingsChanged : IllegalArgumentException("PC settings changed")
