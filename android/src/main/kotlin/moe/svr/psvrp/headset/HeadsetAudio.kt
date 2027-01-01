package moe.svr.psvrp.headset

import android.media.AudioRecord
import android.media.AudioTrack
import android.util.Log
import moe.svr.psvrp.headset.protocol.AudioOffer
import moe.svr.psvrp.headset.protocol.AudioWire
import moe.svr.psvrp.headset.protocol.MicSource
import moe.svr.psvrp.headset.protocol.PCM_MONO_BYTES
import java.io.DataInputStream
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Socket
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

private const val AUDIO_TAG = "PVS-Audio"
private const val PLAY = 1
private const val RECORD = 2

internal data class MicGate(val resumed: Boolean = false, val xrActive: Boolean = false, val muted: Boolean = false) {
    val open get() = resumed && xrActive && !muted

    // Require initial focus. A system window may then share the visible session.
    fun presentation(state: XrPresentation) = copy(xrActive = when (state) {
        XrPresentation.FOCUSED -> true
        XrPresentation.VISIBLE -> xrActive
        XrPresentation.HIDDEN -> false
    })
}

/** One per video connection. Never reuse a recorder, audio key or PCM queue across sessions. */
internal class HeadsetAudio(private val synthetic: (() -> ByteArray)?) : AutoCloseable {
    var permittedSource: MicSource? = null
    private val lock = Object()
    private var gate = MicGate()
    @Volatile var volume = 1f
    private var recordingAllowed = false
    private var recorder: AudioRecord? = null
    private var closed = false
    private val failed = AtomicInteger()
    @Volatile private var link: Socket? = null

    fun start(ip: InetAddress, offer: AudioOffer) {
        if (offer.mask == 0) return
        val allowed = synthetic != null || permittedSource == offer.source
        val wanted = offer.mask and (if (allowed) PLAY or RECORD else PLAY)
        synchronized(lock) {
            if (closed) return
            recordingAllowed = wanted and RECORD != 0
        }
        Log.i(AUDIO_TAG, "AUD1 offered=${offer.mask} allowed=$wanted synthetic=${synthetic != null}")
        thread(name = "PVS audio") {
            runCatching { serve(InetSocketAddress(ip, offer.port), offer, wanted) }
                .onFailure { Log.w(AUDIO_TAG, "Audio closed (${it.javaClass.simpleName})") }
        }
    }

    fun setResumed(value: Boolean) = synchronized(lock) { changeGate(gate.copy(resumed = value)) }
    fun setPresentation(state: XrPresentation) = synchronized(lock) { changeGate(gate.presentation(state)) }
    fun setMuted(value: Boolean) = synchronized(lock) { changeGate(gate.copy(muted = value)) }
    val muted: Boolean get() = synchronized(lock) { gate.muted }

    // PSA1 fixes packet sizes at handshake. A change in recording state requires a new
    // handshake for the remaining directions, never a silent live recorder.
    private fun changeGate(next: MicGate) {
        val changed = gate.open != next.open
        gate = next
        if (changed && recordingAllowed && failed.get() and RECORD == 0) disconnect()
    }

    private fun disconnect() {
        val socket = link
        link = null
        runCatching { recorder?.stop() }
        runCatching { socket?.close() }
        lock.notifyAll()
    }

    override fun close() = synchronized(lock) {
        closed = true
        disconnect()
    }

    private fun serve(address: InetSocketAddress, offer: AudioOffer, wanted: Int) {
        var retries = 0
        while (true) {
            Socket().use { socket ->
                val mask = synchronized(lock) {
                    val available = wanted and failed.get().inv()
                    // Send the initial refusal even when no directions were approved.
                    if (closed || (available == 0 && wanted != 0)) return
                    while (!closed && available == RECORD && !gate.open) lock.wait()
                    if (closed) return
                    link = socket
                    if (gate.open) available else available and PLAY
                }
                try {
                    socket.tcpNoDelay = true
                    socket.connect(address, 3_000)
                    socket.soTimeout = 15_000
                    val wire = offer.connect(DataInputStream(socket.getInputStream()), socket.getOutputStream(), mask)
                    if (wire == null) {
                        Log.i(AUDIO_TAG, "No audio direction in common")
                        socket.close()
                        synchronized(lock) {
                            if (link === socket) {
                                link = null
                                // Renegotiate when the session can record again.
                                if (!recordingAllowed || failed.get() and RECORD != 0 || gate.open) return
                                while (!closed && !gate.open) lock.wait()
                            }
                        }
                    } else {
                        socket.soTimeout = 2_000
                        Log.i(AUDIO_TAG, "PSA1 mode=${wire.mode.mask} source=${offer.source}")
                        pump(socket, offer.source, wire)
                    }
                } catch (error: Exception) {
                    if (link === socket) Log.w(AUDIO_TAG, "Audio interrupted (${error.javaClass.simpleName})")
                }
                synchronized(lock) {
                    if (closed) return
                    if (link === socket) {
                        link = null
                        if (++retries > 3) return
                        lock.wait(250L * retries)
                    } else retries = 0
                }
            }
        }
    }

    private fun pump(socket: Socket, source: MicSource, wire: AudioWire) {
        val queue = ArrayBlockingQueue<ByteArray>(3)
        fun active() = link === socket && !socket.isClosed
        fun worker(name: String, direction: Int, work: () -> Unit) = thread(name = name) {
            try {
                if (active()) work()
            } catch (e: Exception) {
                if (active()) {
                    if (e is RuntimeException) failed.getAndUpdate { it or direction }
                    Log.w(AUDIO_TAG, "$name stopped (${e.javaClass.simpleName})")
                }
            } finally {
                runCatching { socket.close() }
            }
        }
        val player = if (wire.mode.downlinkBytes == 0) null else worker("PVS speakers", PLAY) {
            play(queue, ::active) { volume }
        }
        val sender = worker("PVS mic", RECORD) {
            val stats = Blocks("sent")
            fun send(bytes: ByteArray) {
                wire.sendUplink(bytes)
                if (bytes.isNotEmpty()) stats.add(bytes)
            }
            try {
                if (wire.mode.uplinkBytes != 0 && synthetic == null) {
                    record(source, ::active, ::send)
                } else {
                    val empty = ByteArray(0)
                    var due = System.nanoTime()
                    while (active()) {
                        send(if (wire.mode.uplinkBytes == 0) empty else checkNotNull(synthetic).invoke())
                        val now = System.nanoTime()
                        due = maxOf(due + 10_000_000L, now)
                        TimeUnit.NANOSECONDS.sleep(due - now)
                    }
                }
            } finally {
                stats.finish()
            }
        }

        try {
            while (active()) {
                val block = wire.readDownlink()
                if (player != null && !queue.offer(block)) {
                    queue.poll()
                    queue.offer(block)
                }
            }
        } finally {
            runCatching { socket.close() }
            synchronized(lock) { runCatching { recorder?.stop() } }
            sender.interrupt()
            player?.interrupt()
            sender.join(500)
            player?.join(500)
        }
    }

    private fun record(source: MicSource, active: () -> Boolean, send: (ByteArray) -> Unit) {
        val mic = microphone(source)
        try {
            synchronized(lock) {
                if (!active() || !recordingAllowed || !gate.open || closed) return
                recorder = mic
                mic.startRecording()
                check(mic.recordingState == AudioRecord.RECORDSTATE_RECORDING)
                Log.i(AUDIO_TAG, "Microphone started requested=$source")
            }
            val block = ByteArray(PCM_MONO_BYTES)
            while (active()) {
                var offset = 0
                while (active() && offset < block.size) {
                    val count = mic.read(block, offset, block.size - offset, AudioRecord.READ_BLOCKING)
                    check(count > 0) { "AudioRecord.read failed" }
                    offset += count
                }
                if (active()) send(block)
            }
        } finally {
            synchronized(lock) {
                if (recorder === mic) recorder = null
                runCatching { mic.stop() }
            }
            mic.release()
        }
    }
}

private fun play(queue: ArrayBlockingQueue<ByteArray>, active: () -> Boolean, gain: () -> Float) {
    val track = speaker()
    val stats = Blocks("played")
    try {
        var applied = 1f // New AudioTrack default. Never change system or other apps' volume.
        track.play()
        while (active()) {
            val block = queue.poll(100, TimeUnit.MILLISECONDS) ?: continue
            val requested = gain()
            if (requested != applied) {
                if (track.setVolume(requested) != AudioTrack.SUCCESS) Log.w(AUDIO_TAG, "Volume change rejected")
                applied = requested
            }
            var offset = 0
            while (active() && offset < block.size) {
                // A suspended route must not keep this track alive after a disconnect.
                val count = track.write(block, offset, block.size - offset, AudioTrack.WRITE_NON_BLOCKING)
                check(count >= 0) { "AudioTrack.write failed" }
                if (count == 0) Thread.sleep(2)
                offset += count
            }
            if (offset == block.size) stats.add(block)
        }
    } finally {
        runCatching { track.pause() }
        runCatching { track.flush() }
        track.release()
        stats.finish()
    }
}

private class Blocks(private val name: String) {
    private var total = 0L
    private var nonzero = 0L
    fun add(block: ByteArray) {
        if (block.any { it != 0.toByte() }) ++nonzero
        if (++total % 500L == 0L) finish()
    }

    fun finish() {
        if (total > 0L) Log.i(AUDIO_TAG, "$name=$total nonzero=$nonzero")
    }
}
