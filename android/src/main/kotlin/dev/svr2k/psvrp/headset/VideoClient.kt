package dev.svr2k.psvrp.headset

import android.media.MediaCodec
import android.media.MediaFormat
import android.util.Log
import android.view.Surface
import dev.svr2k.psvrp.headset.protocol.Gaze
import dev.svr2k.psvrp.headset.protocol.MAX_VIDEO
import dev.svr2k.psvrp.headset.protocol.Optics
import dev.svr2k.psvrp.headset.protocol.Pose
import dev.svr2k.psvrp.headset.protocol.Stream
import java.io.File
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference
import kotlin.concurrent.thread

internal const val TAG = "PVS"

/** Network and codec work must not block OpenXR submission or head sampling. */
internal class VideoClient(
    private val connection: Connection,
    synthetic: (() -> ByteArray)?,
    private val onFailure: (Exception) -> Unit,
) : AutoCloseable {
    val frames = SurfaceFrames()
    val audio = HeadsetAudio(synthetic)
    private val startup = Startup(connection)
    private val stopped = AtomicBoolean()
    private data class Projection(val optics: Optics, val peripheralVrs: Boolean)
    private val optics = CompletableFuture<Projection>()
    private data class Motion(val pose: Pose, val gaze: Gaze?)
    private val latestPose = AtomicReference<Motion?>()
    private lateinit var offer: Stream.Offer
    private lateinit var surface: Surface
    private var rightSurface: Surface? = null
    private val wake = ArrayBlockingQueue<Unit>(1)
    private val submitted = ConcurrentHashMap<Long, FrameMetadata>()
    private val worker = thread(start = false, name = "PVS input") { receive() }
    private var timingDirectory: File? = null
    private var poseId = 0L
    private var ipd = 0f
    @Volatile private var fps = 0
    @Volatile private var sent = 0L
    @Volatile private var decoded = 0L
    @Volatile private var received = 0L
    @Volatile private var latestFrame = 0L
    @Volatile var hostStopped = false
        private set

    /** Called on the XR worker before creating an instance or requesting permissions. */
    fun negotiate(): Stream.Offer {
        offer = startup.negotiate()
        Log.i(TAG, "PVS9 " + offer.config + " " + offer.layout + " version=" + offer.version)
        return offer
    }

    fun awaitPermission(decision: CompletableFuture<Boolean>) = startup.awaitPermission(decision)

    fun enableTiming(filesDir: File) {
        val layout = requireNotNull(offer.layout)
        if (layout.narrowAtlas || layout.legend) timingDirectory = filesDir
    }

    fun start(target: Surface, right: Surface? = null) {
        check((right != null) == (offer.layout?.legend == true)) { "Unexpected decoder surface count" }
        surface = target
        rightSurface = right
        worker.start()
    }
    fun decoding90Hz() = fps == 90 && !stopped.get() && received > decoded
    fun hasFutureFrame(currentFrame: Long) = fps == 90 && !stopped.get() && latestFrame > currentFrame

    fun onOptics(values: FloatArray, peripheralVrs: Boolean) {
        val sample = values.headsetOptics()
        ipd = sample.poseIpd
        optics.complete(Projection(sample, peripheralVrs))
    }

    fun onPose(ns: Long, sensorNs: Long, values: FloatArray, sweep: ((Pose) -> Gaze?)?): Boolean {
        if (stopped.get()) return false
        val pose = Pose(++poseId, ns, values.transform(), ipd)
        val gaze = when {
            offer.layout?.eyeTracking != true -> null
            sweep != null -> sweep(pose)
            else -> Gaze.tracked(ns, sensorNs, values)
        }
        latestPose.set(Motion(pose, gaze))
        wake.offer(Unit)
        return sweep == null && gaze != null // Only physical samples count towards gazeValid.
    }

    private fun sendPoses(stream: Stream) {
        while (!stopped.get()) {
            wake.take()
            val sample = latestPose.getAndSet(null) ?: continue
            stream.sendPose(sample.pose, sample.gaze)
            if (++sent == 1L) {
                Log.i(TAG, "POS1 started id=" + sample.pose.id)
                stream.audio?.let { audio.start(connection.address.address, it) }
            }
        }
    }

    private fun openCodec(target: Surface, stereo: Boolean, label: String): MediaCodec {
        val mime = if (stereo) MediaFormat.MIMETYPE_VIDEO_AVC else MediaFormat.MIMETYPE_VIDEO_HEVC
        val config = offer.config
        val format = MediaFormat.createVideoFormat(mime, config.width, config.height).apply {
            setInteger(MediaFormat.KEY_FRAME_RATE, fps)
            setInteger(MediaFormat.KEY_OPERATING_RATE, fps)
            setInteger(MediaFormat.KEY_PRIORITY, 0)
            setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
            setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, MAX_VIDEO)
        }
        val active = MediaCodec.createDecoderByType(mime)
        try {
            active.configure(format, target, null, 0)
            active.start()
            Log.i(TAG, "$label ready " + active.name)
            return active
        } catch (error: Throwable) {
            releaseCodec(active)
            throw error
        }
    }

    private fun releaseCodec(codec: MediaCodec?) {
        try { codec?.release() } catch (e: RuntimeException) { Log.w(TAG, "Cannot release decoder", e) }
    }

    private fun prepare(codec: MediaCodec, bytes: ByteArray, offset: Int, size: Int, label: String): Int {
        val slot = codec.dequeueInputBuffer(500_000)
        check(slot >= 0) { "$label input stalled" }
        val buffer = checkNotNull(codec.getInputBuffer(slot))
        buffer.clear()
        require(buffer.remaining() >= size) { "$label access unit exceeds decoder capacity" }
        buffer.put(bytes, offset, size)
        return slot
    }

    private fun receive() {
        var writer: Thread? = null
        var drain: Thread? = null
        var rightDrain: Thread? = null
        var codec: MediaCodec? = null
        var rightCodec: MediaCodec? = null
        val timing = timingDirectory?.let { DecodeTiming(File(it, "decode.csv")) }
        val stereo = if (offer.layout?.legend == true) StereoOutputs(frames, timing) else null
        try {
            // The PC is waiting for the real VIEW poses after negotiation.
            val request = optics.get(45, TimeUnit.SECONDS)
            val stream = startup.accept(request.optics, request.peripheralVrs) {
                Log.w(TAG, "XRF2 interrupted (${it.javaClass.simpleName}), retrying ${offer.version} once")
            }
            val socket = startup.socket
            val applied = requireNotNull(stream.optics)
            val config = stream.config
            fps = config.fps
            Log.i(TAG, "PVS9 XRF2 accepted " + config)
            writer = thread(name = "PVS pose") {
                try { sendPoses(stream) } catch (error: Exception) { fail(error) }
            }
            val label = if (stereo != null) "AVC left" else "HEVC"
            val active = openCodec(surface, stereo != null, label)
            codec = active
            val right = rightSurface?.let { openCodec(it, true, "AVC right") }
            rightCodec = right
            drain = thread(name = "PVS output") {
                try { output(active, timing, stereo, 0, label) } catch (error: Exception) { fail(error) }
            }
            if (right != null) rightDrain = thread(name = "PVS output R") {
                try { output(right, timing, stereo, 1, "AVC right") } catch (error: Exception) { fail(error) }
            }

            socket.soTimeout = 65_000 // First frame may require a SteamVR cold start.
            var lastPts = 0L
            while (!stopped.get()) {
                val frame = stream.readLiveFrame()
                val receivedNs = if (timing != null) System.nanoTime() else 0L
                latestFrame = frame.id
                if (++received == 1L) {
                    socket.soTimeout = 8_000
                    Log.i(TAG, "FRM9 id=" + frame.id + " pose=" + frame.pose.id +
                        " uniform=" + frame.uniform + " videoBytes=" + frame.video.size)
                }
                val slot = prepare(active, frame.video, 0, frame.leftBytes, label)
                val rightSlot = right?.let {
                    prepare(it, frame.video, frame.leftBytes, frame.rightBytes, "AVC right")
                }
                val pts = maxOf(lastPts + 1, System.nanoTime() / 1_000)
                lastPts = pts
                val row = timing?.input(frame, receivedNs, pts) ?: -1
                val metadata = FrameMetadata(frame, applied, row)
                if (stereo != null) stereo.queue(pts, metadata) else {
                    check(submitted.size < 64) { "HEVC output stalled" }
                    submitted[pts] = metadata
                }
                active.queueInputBuffer(slot, 0, frame.leftBytes, pts, 0)
                if (right != null) right.queueInputBuffer(checkNotNull(rightSlot), 0, frame.rightBytes, pts, 0)
            }
        } catch (_: Stream.HostStopped) {
            hostStopped = true
            Log.i(TAG, "Session ended by PC")
        } catch (error: Exception) {
            fail(error)
        } finally {
            stop()
            writer?.interrupt()
            drain?.join()
            rightDrain?.join()
            releaseCodec(codec)
            releaseCodec(rightCodec)
            timing?.close()
            writer?.join(500)
            submitted.clear()
            Log.i(TAG, "End poses=$sent received=$received decoded=$decoded" + (stereo?.let { " " + it.stats() } ?: ""))
        }
    }

    private fun output(codec: MediaCodec, timing: DecodeTiming?, stereo: StereoOutputs?, eye: Int, label: String) {
        val info = MediaCodec.BufferInfo()
        while (!stopped.get()) {
            val slot = codec.dequeueOutputBuffer(info, 10_000)
            val outputNs = if ((timing != null || stereo != null) && slot >= 0) System.nanoTime() else 0L
            if (slot == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) Log.i(TAG, "$label output " + codec.outputFormat)
            if (slot < 0) continue
            if (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0) {
                codec.releaseOutputBuffer(slot, false)
                continue
            }
            if (stereo != null) {
                val pts = info.presentationTimeUs
                stereo.dequeued(eye, pts, outputNs)
                val beforeNs = System.nanoTime()
                codec.releaseOutputBuffer(slot, true)
                val completed = stereo.released(eye, pts, beforeNs, System.nanoTime())
                if (completed != 0L) {
                    decoded = completed
                    if (completed == 1L || completed % 180L == 0L)
                        Log.i(TAG, "poses=$sent received=$received decoded=$completed " + stereo.stats())
                }
                continue
            }
            val metadata = checkNotNull(submitted.remove(info.presentationTimeUs)) { "Unknown codec PTS" }
            frames.submit(info.presentationTimeUs, metadata)
            val beforeNs = if (timing != null) System.nanoTime() else 0L
            codec.releaseOutputBuffer(slot, true)
            timing?.released(metadata.timingRow, outputNs, beforeNs, System.nanoTime())
            if (++decoded % 180L == 0L) Log.i(TAG, "poses=$sent received=$received decoded=$decoded")
        }
    }

    private fun fail(error: Exception) {
        if (stop()) onFailure(error)
    }

    fun stop(): Boolean {
        if (!stopped.compareAndSet(false, true)) return false
        audio.close()
        optics.cancel(false)
        startup.close()
        return true
    }

    override fun close() {
        stop()
        worker.join(1_500)
    }
}
