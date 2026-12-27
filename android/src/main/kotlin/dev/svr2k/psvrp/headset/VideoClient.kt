package dev.svr2k.psvrp.headset

import android.media.MediaCodec
import android.media.MediaFormat
import android.util.Log
import android.view.Surface
import dev.svr2k.psvrp.headset.protocol.AUX_SIZE
import dev.svr2k.psvrp.headset.protocol.Gaze
import dev.svr2k.psvrp.headset.protocol.Optics
import dev.svr2k.psvrp.headset.protocol.Pose
import dev.svr2k.psvrp.headset.protocol.Stream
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
    private val optics = CompletableFuture<Optics>()
    private data class Motion(val pose: Pose, val gaze: Gaze?)
    private val latestPose = AtomicReference<Motion?>()
    private lateinit var offer: Stream.Offer
    private lateinit var surface: Surface
    private val wake = ArrayBlockingQueue<Unit>(1)
    private val submitted = ConcurrentHashMap<Long, FrameMetadata>()
    private val worker = thread(start = false, name = "PVS input") { receive() }
    private var poseId = 0L
    private var ipd = 0f
    @Volatile private var fps = 0
    @Volatile private var sent = 0L
    @Volatile private var decoded = 0L
    @Volatile private var received = 0L
    @Volatile var hostStopped = false
        private set

    /** Called on the XR worker before creating an instance or requesting permissions. */
    fun negotiate(): Stream.Offer {
        offer = startup.negotiate()
        Log.i(TAG, "PVS9 " + offer.config + " " + offer.layout)
        return offer
    }

    fun awaitPermission(decision: CompletableFuture<Boolean>) = startup.awaitPermission(decision)

    fun start(target: Surface) {
        surface = target
        worker.start()
    }
    fun decoding90Hz() = fps == 90 && !stopped.get() && received > decoded

    fun onOptics(values: FloatArray) {
        val sample = values.headsetOptics()
        ipd = sample.poseIpd
        optics.complete(sample)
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

    private fun receive() {
        var writer: Thread? = null
        var drain: Thread? = null
        var codec: MediaCodec? = null
        try {
            // The PC is waiting for the real VIEW poses after negotiation.
            val request = optics.get(45, TimeUnit.SECONDS)
            val stream = startup.accept(request) {
                Log.w(TAG, "XRF2 interrupted (${it.javaClass.simpleName}), retrying PSP3 once")
            }
            val socket = startup.socket
            val applied = requireNotNull(stream.optics)
            val config = stream.config
            fps = config.fps
            Log.i(TAG, "PVS9 XRF2 accepted " + config)
            writer = thread(name = "PVS pose") {
                try { sendPoses(stream) } catch (error: Exception) { fail(error) }
            }
            val mime = MediaFormat.MIMETYPE_VIDEO_HEVC
            val format = MediaFormat.createVideoFormat(mime, config.width, config.height).apply {
                setInteger(MediaFormat.KEY_FRAME_RATE, fps)
                setInteger(MediaFormat.KEY_OPERATING_RATE, fps)
                setInteger(MediaFormat.KEY_PRIORITY, 0)
                setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
                setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 8 * 1024 * 1024)
            }
            val active = MediaCodec.createDecoderByType(mime)
            codec = active
            active.configure(format, surface, null, 0)
            active.start()
            Log.i(TAG, "HEVC ready " + active.name)
            drain = thread(name = "PVS output") {
                try { output(active) } catch (error: Exception) { fail(error) }
            }

            socket.soTimeout = 65_000 // First frame may require a SteamVR cold start.
            val auxiliary = ByteArray(AUX_SIZE)
            var lastPts = 0L
            while (!stopped.get()) {
                val frame = stream.readFrame(auxiliary)
                if (++received == 1L) {
                    socket.soTimeout = 8_000
                    Log.i(TAG, "FRM9 id=" + frame.id + " pose=" + frame.pose.id +
                        " uniform=" + frame.uniform + " videoBytes=" + frame.video.size)
                }
                val slot = active.dequeueInputBuffer(500_000)
                check(slot >= 0) { "HEVC input stalled" }
                val buffer = checkNotNull(active.getInputBuffer(slot))
                buffer.clear()
                require(buffer.remaining() >= frame.video.size) { "HEVC access unit exceeds decoder capacity" }
                buffer.put(frame.video)
                check(submitted.size < 64) { "HEVC output stalled" }
                val pts = maxOf(lastPts + 1, System.nanoTime() / 1_000)
                lastPts = pts
                submitted[pts] = FrameMetadata(frame, applied)
                active.queueInputBuffer(slot, 0, frame.video.size, pts, 0)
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
            writer?.join(500)
            codec?.release()
            submitted.clear()
            Log.i(TAG, "End poses=$sent received=$received decoded=$decoded")
        }
    }

    private fun output(codec: MediaCodec) {
        val info = MediaCodec.BufferInfo()
        while (!stopped.get()) {
            val slot = codec.dequeueOutputBuffer(info, 10_000)
            if (slot == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) Log.i(TAG, "HEVC output " + codec.outputFormat)
            if (slot < 0) continue
            if (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0) {
                codec.releaseOutputBuffer(slot, false)
                continue
            }
            val metadata = checkNotNull(submitted.remove(info.presentationTimeUs)) { "Unknown codec PTS" }
            frames.submit(info.presentationTimeUs, metadata)
            codec.releaseOutputBuffer(slot, true)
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
