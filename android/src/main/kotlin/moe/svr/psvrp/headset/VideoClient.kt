package moe.svr.psvrp.headset

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.media.MediaFormat
import android.os.SystemClock
import android.util.Log
import android.view.Surface
import moe.svr.psvrp.headset.protocol.AadtProfile
import moe.svr.psvrp.headset.protocol.Config
import moe.svr.psvrp.headset.protocol.AnchorAck
import moe.svr.psvrp.headset.protocol.AnchorWrite
import moe.svr.psvrp.headset.protocol.AnchorReport
import moe.svr.psvrp.headset.protocol.AnchorRequest
import moe.svr.psvrp.headset.protocol.Controls
import moe.svr.psvrp.headset.protocol.Face
import moe.svr.psvrp.headset.protocol.Frame
import moe.svr.psvrp.headset.protocol.Gaze
import moe.svr.psvrp.headset.protocol.Hands
import moe.svr.psvrp.headset.protocol.MAX_VIDEO
import moe.svr.psvrp.headset.protocol.Optics
import moe.svr.psvrp.headset.protocol.Pose
import moe.svr.psvrp.headset.protocol.Stream
import moe.svr.psvrp.headset.protocol.VideoCodec
import moe.svr.psvrp.headset.protocol.VideoLayout
import java.io.File
import java.util.UUID
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference
import kotlin.concurrent.thread

internal const val TAG = "PVS"

/** The network thread owns the requested mix. Closing the switch suppresses
 * both layers without losing the selected transparency or arm preference. */
internal class VideoMix {
    private var visible: Boolean? = null
    private var opacity: Float? = null
    private var brightness = 1f
    private var arms = false
    private var protectOverlay = false
    private val pending = AtomicReference<FloatArray?>()

    fun apply(change: Controls) {
        if (change.passthrough == null && change.opacity == null && change.brightness == null &&
            change.arms == null && change.protectOverlay == null) return
        change.passthrough?.let { visible = it }
        change.opacity?.let { opacity = it }
        change.brightness?.let { brightness = it }
        change.arms?.let { arms = it }
        change.protectOverlay?.let { protectOverlay = it }
        val amount = if (visible == false) 0f else opacity ?: if (visible == true) 1f else 0f
        val showArms = arms && (visible == true || amount > 0f)
        pending.set(floatArrayOf(amount, brightness, if (showArms) 1f else 0f, if (protectOverlay) 1f else 0f))
    }

    fun take(): FloatArray? = pending.getAndSet(null)
}

/** Network and codec work must not block OpenXR submission or head sampling. */
internal class VideoClient(
    private val connection: Connection,
    synthetic: (() -> ByteArray)?,
) : AutoCloseable {
    val frames = SurfaceFrames()
    var timings: XrTimings? = null
        private set
    val audio = HeadsetAudio(synthetic)
    val mix = VideoMix()
    private val startup = Startup(connection)
    // Advertise only a low-latency hardware decoder that can cover all live tiers.
    // Creating by MIME can silently select a software or normal-latency decoder.
    private fun hardwareDecoder(mime: String, profile: Int? = null, planar: Boolean = false): String? {
        return try {
            MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos.firstOrNull { info ->
                if (info.isEncoder || !info.isHardwareAccelerated || mime !in info.supportedTypes) {
                    return@firstOrNull false
                }
                val caps = info.getCapabilitiesForType(mime)
                val video = caps.videoCapabilities ?: return@firstOrNull false
                caps.maxSupportedInstances >= 2 &&
                    (profile == null || caps.profileLevels.any { it.profile == profile }) &&
                    caps.isFeatureSupported(MediaCodecInfo.CodecCapabilities.FEATURE_LowLatency) &&
                    AadtProfile.entries.all {
                        video.areSizeAndRateSupported(it.width, it.height, 90.0) &&
                            video.areSizeAndRateSupported(it.width, it.width, 90.0) &&
                            (!planar || it.render > 3120 || video.areSizeAndRateSupported(it.width * 3, it.height, 90.0))
                    }
            }?.name
        } catch (error: RuntimeException) {
            Log.w(TAG, "Unable to query $mime hardware decoder", error)
            null
        }
    }
    private val av1Decoder by lazy { hardwareDecoder(MediaFormat.MIMETYPE_VIDEO_AV1) }
    private val av1Ten by lazy {
        hardwareDecoder(MediaFormat.MIMETYPE_VIDEO_AV1, MediaCodecInfo.CodecProfileLevel.AV1ProfileMain10)
    }
    private val hevcTen by lazy {
        hardwareDecoder(MediaFormat.MIMETYPE_VIDEO_HEVC, MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10, planar = true)
    }
    private val packedHevc by lazy {
        hardwareDecoder(MediaFormat.MIMETYPE_VIDEO_HEVC, MediaCodecInfo.CodecProfileLevel.HEVCProfileMain, planar = true)
    }
    private val packedAv1 by lazy {
        hardwareDecoder(MediaFormat.MIMETYPE_VIDEO_AV1, MediaCodecInfo.CodecProfileLevel.AV1ProfileMain8, planar = true)
    }
    private val packedAv1Ten by lazy {
        hardwareDecoder(MediaFormat.MIMETYPE_VIDEO_AV1, MediaCodecInfo.CodecProfileLevel.AV1ProfileMain10, planar = true)
    }
    private val stopped = AtomicBoolean()
    private data class Projection(val optics: Optics, val peripheralVrs: Boolean, val handsReady: Boolean)
    private val optics = CompletableFuture<Projection>()
    private data class Motion(val pose: Pose, val gaze: Gaze?, val hands: Hands?, val face: Face?)
    private val latestPose = AtomicReference<Motion?>()
    private data class Floor(val generation: Int, val source: Int, val shiftY: Float)
    private val latestFloor = AtomicReference<Floor?>()
    @Volatile private var accepted: Stream? = null
    val faceEpoch get() = if (stopped.get()) 0 else accepted?.faceEpoch ?: 0
    @Volatile var anchorStore: AnchorStore? = null
    var onAnchorsNeeded: (() -> Unit)? = null
    val wantsAnchors get() = !stopped.get() && (accepted?.activeAnchorEpoch ?: 0) != 0
    val anchorEpoch get() = if (anchorStore?.revoked != false || stopped.get()) 0 else accepted?.activeAnchorEpoch ?: 0
    private data class Sample(val epoch: Int, val report: AnchorReport)
    private val acknowledgements = ConcurrentLinkedQueue<AnchorAck>()
    private val anchorRequests = ConcurrentLinkedQueue<AnchorRequest>()
    private val latestAnchor = AtomicReference<Sample?>()
    @Volatile private var observation: Sample? = null
    private val crownReports = CrownOutbox()
    var handshake: CrownHandshake? = null
    @Volatile var passthroughShown: PassthroughReport? = null
    val crownCommands = ArrayBlockingQueue<Int>(8)
    @Volatile var xrPresentation = XrPresentation.HIDDEN
    @Volatile private var lastVideoMs = 0L
    val crownLive get() = sent > 0 && !stopped.get() && offer.version?.crown == true
    fun crownReady(): Boolean {
        val frame = lastVideoMs
        return crownLive && CrownState.canCapture(xrPresentation, SystemClock.elapsedRealtime(), frame)
    }
    fun reportCrown(packet: ByteArray, reset: Boolean) {
        crownReports.offer(packet, reset)
        wake.offer(Unit)
    }
    private lateinit var offer: Stream.Offer
    private data class Targets(val left: Surface, val right: Surface?)
    private class Resize(config: Config, layout: VideoLayout) {
        val video = intArrayOf(config.width, config.height, layout.renderWidth, if (layout.codec.tenBit) 1 else 0)
        val ready = CompletableFuture<Targets>()
    }
    private val resizing = AtomicReference<Resize?>()
    private lateinit var targets: Targets
    private val wake = ArrayBlockingQueue<Unit>(1)
    private val submitted = ConcurrentHashMap<Long, FrameMetadata>()
    private val worker = thread(start = false, name = "PVS input") { receive() }
    private var timingDirectory: File? = null
    private var poseId = 0L
    private var lastPts = 0L
    private var ipd = 0f
    @Volatile private var fps = 0
    @Volatile private var sent = 0L
    @Volatile private var decoded = 0L
    @Volatile private var received = 0L
    @Volatile private var latestFrame = 0L
    @Volatile var hostStopped = false
        private set
    @Volatile var failure: Exception? = null
        private set
    val resumeId: ByteArray? get() = startup.resumeId
    val preview = AtomicReference<UUID?>()

    /** Called on the XR worker before creating an instance or requesting permissions. */
    fun negotiate(anchors: Boolean, resumable: Boolean, resumeId: ByteArray?, crown: Boolean,
                  liveAnchors: Boolean, face: Boolean): Stream.Offer {
        // Advertise dual HEVC only when a regular decoder exists. Actual instance
        // and resolution limits are checked when the two codecs are configured.
        val hevc = try {
            MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos.any { codec ->
                !codec.isEncoder && codec.supportedTypes.any { it.equals(MediaFormat.MIMETYPE_VIDEO_HEVC, true) }
            }
        } catch (error: RuntimeException) {
            Log.w(TAG, "Unable to query HEVC support, using AVC", error)
            false
        }
        offer = startup.negotiate(hevc, hands = true, controls = true, anchors = anchors,
            resumable = resumable, resumeId = resumeId, crown = crown, setup = crown,
            liveAnchors = liveAnchors, face = face, floor = true, telemetry = true, av1 = hevc && av1Decoder != null,
            tenBit = hevc && av1Ten != null && hevcTen != null,
            expandedPlanar = packedHevc != null && packedAv1 != null && packedAv1Ten != null)
        if (offer.version?.telemetry == true) timings = XrTimings()
        Log.i(TAG, "PVS9 " + offer.config + " " + offer.layout + " version=" + offer.version)
        return offer
    }

    fun awaitPermission(decision: CompletableFuture<Boolean>) = startup.awaitPermission(decision)

    fun enableTiming(filesDir: File) {
        val layout = requireNotNull(offer.layout)
        if (layout.narrowAtlas || layout.legend) timingDirectory = filesDir
    }

    fun start(target: Surface, right: Surface? = null) {
        if (stopped.get()) return
        check((right != null) == (offer.layout?.legend == true)) { "Unexpected decoder surface count" }
        val request = resizing.get()
        targets = Targets(target, right)
        if (request == null) {
            worker.start()
        } else {
            frames.discardPending()
            request.ready.complete(targets)
        }
    }

    // The XR thread polls between frames, never while a swapchain image is acquired.
    fun nextVideo(): IntArray? = resizing.get()?.takeUnless { it.ready.isDone }?.video

    private fun replaceTargets(config: Config, layout: VideoLayout): Targets {
        val request = Resize(config, layout)
        check(resizing.compareAndSet(null, request))
        if (stopped.get()) throw Stream.HostStopped()
        val replacement = request.ready.get(8, TimeUnit.SECONDS)
        resizing.compareAndSet(request, null)
        return replacement
    }
    fun decoding90Hz() = fps == 90 && !stopped.get() && received > decoded
    fun hasFutureFrame(currentFrame: Long) = fps == 90 && !stopped.get() && latestFrame > currentFrame

    fun onOptics(values: FloatArray, peripheralVrs: Boolean, handsReady: Boolean) {
        val sample = values.headsetOptics()
        ipd = sample.poseIpd
        optics.complete(Projection(sample, peripheralVrs, handsReady))
    }

    fun onPose(ns: Long, sensorNs: Long, values: FloatArray, sweep: ((Pose) -> Gaze?)?,
               left: Int, right: Int, hands: FloatArray?, face: Face?): Boolean {
        if (stopped.get()) return false
        val pose = Pose(++poseId, ns, values.transform(), ipd)
        val gaze = when {
            offer.layout?.eyeTracking != true -> null
            sweep != null -> sweep(pose)
            else -> Gaze.tracked(ns, sensorNs, values)
        }
        latestPose.set(Motion(pose, gaze, hands?.let { Hands.snapshot(left, right, it) }, face))
        wake.offer(Unit)
        return sweep == null && gaze != null // Only physical samples count towards gazeValid.
    }

    private fun writeProfile(command: AnchorWrite) {
        anchorStore?.write(command) {
            if (!stopped.get()) {
                acknowledgements.add(it)
                wake.offer(Unit)
            }
        }
    }

    private fun sendPoses(stream: Stream) {
        fun sendReports() {
            timings?.drain(stream::sendTiming)
            latestFloor.getAndSet(null)?.let { stream.sendFloor(it.generation, it.source, it.shiftY) }
            // On live enable, storage may be ready long after the first POS1.
            val store = anchorStore
            if (store != null && !stream.catalogSent && stream.activeAnchorEpoch != 0 && store.hasAccess()) {
                stream.sendCatalog(store.catalog)
                if (stream.catalogSent) Log.i(TAG, "XAL1 count=" + store.ids.size / 16)
            }
            if (offer.version?.crown == true) repeat(2) { crownReports.poll()?.let(stream::sendCrown) }
            if (!stream.catalogSent || (latestAnchor.get() == null && acknowledgements.isEmpty())) return
            if (store?.hasAccess() != true) return
            // A write already committed before the switch still needs an acknowledgement.
            while (true) stream.sendAck(acknowledgements.poll() ?: break)
            latestAnchor.getAndSet(null)?.let { stream.sendAnchor(it.report, it.epoch) }
        }
        while (!stopped.get()) {
            wake.take()
            // An invalidation must reach the host even if head tracking has
            // stopped. Never interleave a packet with the first POS1 + EYE1.
            if (sent != 0L) sendReports()
            val sample = latestPose.getAndSet(null) ?: continue
            stream.sendPose(sample.pose, sample.gaze, sample.hands, if (sent == 0L) handshake?.initial else null,
                sample.face)
            if (++sent == 1L) {
                sendReports()
                Log.i(TAG, "POS1 started id=" + sample.pose.id)
                stream.audio?.let { audio.start(connection.address.address, it) }
            }
        }
    }

    fun takeAnchorRequest() = anchorRequests.poll()?.bytes()

    // Plane classification stays local. No anchor catalog or Lighthouse is required.
    val canCheckFloor get() = offer.version?.floor == true && !stopped.get()

    fun onFloor(generation: Int, source: Int, shiftY: Float): Boolean {
        if (offer.version?.floor != true || stopped.get()) return false
        latestFloor.set(Floor(generation, source, shiftY))
        wake.offer(Unit)
        return true
    }

    fun onAnchor(epoch: Int, report: AnchorReport) {
        if (epoch == 0 || epoch != anchorEpoch) return
        val sample = Sample(epoch, report)
        observation = sample
        latestAnchor.set(sample)
        wake.offer(Unit)
    }

    private fun anchorSync(enabled: Boolean) {
        if (enabled) {
            if (anchorStore == null) onAnchorsNeeded?.invoke()
        } else {
            observation = null
            latestAnchor.set(null)
            anchorRequests.clear()
        }
        wake.offer(Unit)
    }

    private fun openCodec(config: Config, target: Surface, codec: VideoCodec, label: String): MediaCodec {
        val mime = when {
            codec == VideoCodec.AVC -> MediaFormat.MIMETYPE_VIDEO_AVC
            codec.av1 -> MediaFormat.MIMETYPE_VIDEO_AV1
            else -> MediaFormat.MIMETYPE_VIDEO_HEVC
        }
        val format = MediaFormat.createVideoFormat(mime, config.width, config.height).apply {
            setInteger(MediaFormat.KEY_FRAME_RATE, fps)
            setInteger(MediaFormat.KEY_OPERATING_RATE, fps)
            setInteger(MediaFormat.KEY_PRIORITY, 0)
            setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
            setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, MAX_VIDEO)
        }
        val active = when (codec) {
            VideoCodec.AV1 -> MediaCodec.createByCodecName(checkNotNull(av1Decoder))
            VideoCodec.AV1_TEN -> MediaCodec.createByCodecName(checkNotNull(av1Ten))
            VideoCodec.HEVC10, VideoCodec.HEVC444 -> MediaCodec.createByCodecName(checkNotNull(hevcTen))
            VideoCodec.HEVC444_8 -> MediaCodec.createByCodecName(checkNotNull(packedHevc))
            VideoCodec.AV1_444_8 -> MediaCodec.createByCodecName(checkNotNull(packedAv1))
            VideoCodec.AV1_444_10 -> MediaCodec.createByCodecName(checkNotNull(packedAv1Ten))
            VideoCodec.AVC, VideoCodec.HEVC -> MediaCodec.createDecoderByType(mime)
        }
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

    /** Own both drains and their PTS map as one decoder generation. */
    private inner class Decoders(config: Config, codec: VideoCodec, targets: Targets,
                                 private val timing: DecodeTiming?) : AutoCloseable {
        val stereo = if (targets.right != null) StereoOutputs(frames, timing) else null
        val retired = AtomicBoolean()
        val base = decoded
        private val label = if (stereo != null) "$codec left" else codec.name
        private val rightLabel = "$codec right"
        private val left = openCodec(config, targets.left, codec, label)
        private var right: MediaCodec? = null
        private var drain: Thread? = null
        private var rightDrain: Thread? = null

        init {
            try {
                right = targets.right?.let { openCodec(config, it, codec, rightLabel) }
                drain = thread(name = "PVS output") {
                    try { output(left, timing, this@Decoders, 0, label) } catch (error: Exception) { fail(error) }
                }
                right?.let { decoder ->
                    rightDrain = thread(name = "PVS output R") {
                        try { output(decoder, timing, this@Decoders, 1, rightLabel) } catch (error: Exception) { fail(error) }
                    }
                }
            } catch (error: Throwable) {
                close()
                throw error
            }
        }

        private var leftQueued = false

        fun queueLeft(frame: Frame) {
            val slot = prepare(left, frame.video, 0, frame.leftBytes, label)
            lastPts = maxOf(lastPts + 1, System.nanoTime() / 1_000)
            checkNotNull(stereo).beginLeft(lastPts, frame)
            leftQueued = true
            stereo.entering(0, lastPts)
            left.queueInputBuffer(slot, 0, frame.leftBytes, lastPts, 0)
        }

        fun queue(frame: Frame, applied: Optics, receivedNs: Long) {
            if (leftQueued) {
                val decoder = checkNotNull(right)
                val slot = prepare(decoder, frame.video, frame.leftBytes, frame.rightBytes, rightLabel)
                val row = timing?.input(frame, receivedNs, lastPts) ?: -1
                val metadata = FrameMetadata(frame, applied, row, receivedNs)
                val pts = checkNotNull(stereo).finishLeft(frame, metadata)
                stereo.entering(1, pts)
                decoder.queueInputBuffer(slot, 0, frame.rightBytes, pts, 0)
                leftQueued = false
                return
            }
            val slot = prepare(left, frame.video, 0, frame.leftBytes, label)
            val rightSlot = right?.let {
                prepare(it, frame.video, frame.leftBytes, frame.rightBytes, rightLabel)
            }
            val pts = maxOf(lastPts + 1, System.nanoTime() / 1_000)
            lastPts = pts
            val row = timing?.input(frame, receivedNs, pts) ?: -1
            val metadata = FrameMetadata(frame, applied, row, receivedNs)
            if (stereo != null) stereo.queue(pts, metadata) else {
                check(submitted.size < 64) { "HEVC output stalled" }
                submitted[pts] = metadata
            }
            if (receivedNs != 0L) stereo?.entering(0, pts)
            left.queueInputBuffer(slot, 0, frame.leftBytes, pts, 0)
            if (receivedNs != 0L) stereo?.entering(1, pts)
            right?.queueInputBuffer(checkNotNull(rightSlot), 0, frame.rightBytes, pts, 0)
        }

        override fun close() {
            if (!retired.compareAndSet(false, true)) return
            drain?.join()
            rightDrain?.join()
            releaseCodec(left)
            releaseCodec(right)
        }
    }

    private fun receive() {
        var writer: Thread? = null
        var codecs: Decoders? = null
        val timing = timingDirectory?.let { DecodeTiming(File(it, "decode.csv")) }
        try {
            // The PC is waiting for the real VIEW poses after negotiation.
            val request = optics.get(45, TimeUnit.SECONDS)
            val stream = startup.accept(request.optics, request.peripheralVrs, dynamic = true,
                handsReady = request.handsReady) {
                Log.w(TAG, "Projection interrupted (${it.javaClass.simpleName}), retrying ${offer.version}")
            }
            accepted = stream
            // Use the accepted policy even after a projection retry, wake or preview.
            // The live client checks both the current switch and consent on the UI thread.
            onAnchorsNeeded?.invoke()
            val socket = startup.socket
            val applied = requireNotNull(stream.optics)
            val config = stream.config
            fps = config.fps
            Log.i(TAG, "PVS9 XRF2 accepted " + config)
            writer = thread(name = "PVS pose") {
                try { sendPoses(stream) } catch (error: Exception) { fail(error) }
            }
            codecs = Decoders(config, requireNotNull(offer.layout).codec, targets, timing)
            val resize: (Config, VideoLayout) -> Unit = { video, layout ->
                Log.i(TAG, "CFG1 $video $layout")
                codecs?.close()
                latestFrame = 0
                val replacement = replaceTargets(video, layout)
                if (stopped.get()) throw Stream.HostStopped()
                codecs = Decoders(video, layout.codec, replacement, timing)
                Log.i(TAG, "VID4 decoders ready ${layout.renderWidth} ${layout.codec}")
            }

            val controls: (Controls) -> Unit = { change ->
                change.micMuted?.let { audio.setMuted(it) }
                change.volume?.let { audio.volume = it }
                mix.apply(change)
            }
            socket.soTimeout = 65_000 // First frame may require a SteamVR cold start.
            while (!stopped.get()) {
                val frame = stream.readLiveFrame(controls, {
                    if (anchorStore?.hasAccess() == true) anchorRequests.add(it)
                }, ::writeProfile, { word -> crownCommands.offer(word) }, onPreview = { id ->
                    if (resumeId != null && anchorStore?.hasAccess() == true &&
                        observation?.let { it.epoch == anchorEpoch && it.report.canPreview(id) } == true)
                        preview.compareAndSet(null, id)
                }, onAnchorSync = ::anchorSync, onLeft = { checkNotNull(codecs).queueLeft(it) }, resize = resize)
                if (offer.version?.crown == true) lastVideoMs = SystemClock.elapsedRealtime()
                val receivedNs = if (timing != null || timings != null) System.nanoTime() else 0L
                latestFrame = frame.id
                if (++received == 1L) {
                    socket.soTimeout = 8_000
                    Log.i(TAG, "FRM9 id=" + frame.id + " pose=" + frame.pose.id +
                        " uniform=" + frame.uniform + " videoBytes=" + frame.video.size)
                }
                checkNotNull(codecs).queue(frame, applied, receivedNs)
            }
        } catch (_: Stream.HostStopped) {
            hostStopped = true
            Log.i(TAG, "Session ended by PC")
        } catch (error: Exception) {
            fail(error)
        } finally {
            stop()
            writer?.interrupt()
            codecs?.close()
            timing?.close()
            writer?.join(500)
            submitted.clear()
            Log.i(TAG, "End poses=$sent received=$received decoded=$decoded" + (codecs?.stereo?.let { " " + it.stats() } ?: ""))
        }
    }

    private fun output(codec: MediaCodec, timing: DecodeTiming?, generation: Decoders, eye: Int, label: String) {
        val stereo = generation.stereo
        val info = MediaCodec.BufferInfo()
        while (!stopped.get() && !generation.retired.get()) {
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
                    decoded = generation.base + completed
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
        if (stop()) failure = error
    }

    fun stop(): Boolean {
        if (!stopped.compareAndSet(false, true)) return false
        resizing.get()?.ready?.cancel(false)
        audio.close()
        optics.cancel(false)
        startup.close()
        return true
    }

    override fun close() {
        try {
            stop()
            worker.join(1_500)
        } finally {
            handshake?.close()
        }
    }
}
