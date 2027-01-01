package moe.svr.psvrp.headset.protocol

import java.io.DataInputStream
import java.io.OutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.UUID
import java.util.zip.DataFormatException
import java.util.zip.Inflater

internal const val END1 = 0x454e4431
private const val PVS9 = 0x50565339
private const val XSP1 = 0x58535031
private const val FRM9 = 0x46524d39
private const val XLB1 = 0x584c4231
private const val CFG1 = 0x43464731
private const val CTL1 = 0x43544c31
private const val XHC1 = 0x58484331
private const val XHC2 = 0x58484332
private const val XAS1 = 0x58415331
private const val XAT1 = 0x58415431
private const val XFS1 = 0x58465331
private const val XFL1 = 0x58464c31
private const val XAC1 = 0x58414331
private const val XAD1 = 0x58414431
private const val XAW1 = 0x58415731
private const val XAP1 = 0x58415031
private const val RDY1 = 0x52445931
internal const val MAX_VIDEO = 8 * 1024 * 1024
private const val MAX_COMPRESSED = 4 * 1024 * 1024
internal const val AUX_SIZE = 1920 * 888 * 2

internal data class Config(
    val width: Int, val height: Int, val fps: Int, val buffer: Int,
    val tanHalfFov: Float, val ipd: Float,
) {
    val stereo: Boolean get() = tanHalfFov.toRawBits() == 0

    init {
        require(width in 720..7680 && width % 16 == 0 && height in 336..3552 && height % 8 == 0 &&
            fps in setOf(45, 90) && buffer in 0..2) {
            "Unsupported PVS9 format"
        }
        require((stereo || tanHalfFov in .1f..4f) && ipd in 0.04f..0.09f) { "Invalid PVS9 optics" }
    }

    companion object {
        fun read(input: DataInputStream): Config = with(input) {
            val type = readInt()
            if (type == END1) throw Stream.HostStopped()
            require(type == PVS9) { "Expected PVS9" }
            val config = Config(
                readUnsignedShort(), readUnsignedShort(), readUnsignedShort(), readUnsignedShort(),
                readFloat(), readFloat(),
            )
            require(readInt() == 0) { "PVS9 requires a zero-sized depth grid" }
            config
        }
    }
}

internal data class Focus(val x: Int, val y: Int, private val aadt: AadtProfile? = null) {
    init {
        if (aadt != null) {
            require(aadt.validFocus(x) && aadt.validFocus(y)) { "Invalid VID4 focus" }
        } else {
            require(x in 0..2880 && y in 0..2664 && x % 36 == 0 && y % 36 == 0) { "Invalid focus" }
        }
    }
}

internal data class Plane(val x: Float, val y: Float, val z: Float, val offset: Float) {
    companion object {
        fun read(input: DataInputStream): Plane? = with(input) {
            val x = readFloat()
            val y = readFloat()
            val z = readFloat()
            val d = readFloat()
            if (x == 0f && y == 0f && z == 0f && d == 0f) return null
            require(x * x + y * y + z * z in .999f..1.001f && kotlin.math.abs(d) < 1000f) {
                "Invalid plane"
            }
            Plane(x, y, z, d)
        }
    }
}

internal class Frame(
    val id: Long, val pose: Pose, val totalUs: Long, val encodeUs: Long, val eyeNs: Long,
    val left: Focus, val right: Focus?, val opacity: Int, val plane: Plane?, val flags: Int,
    val auxiliary: ByteArray, val video: ByteArray, val leftBytes: Int = video.size,
    val mask: ByteArray? = null,
    val opaqueRequested: Boolean = false,
) {
    // VID4 shares one backing array. The final four bytes are never sent to a codec.
    val rightBytes get() = if (leftBytes == video.size) 0 else video.size - leftBytes - 4
    val liveDepth get() = flags and 1 != 0
    val uniform get() = flags and 2 != 0
    val showFocus get() = flags and 4 != 0
    val openXrRotation get() = flags and 8 != 0
    val peripheralVrs get() = flags and 16 != 0
}

private fun inflateAuxiliary(compressed: ByteArray, data: ByteArray) {
    require(data.size == AUX_SIZE)
    val inflater = Inflater()
    try {
        inflater.setInput(compressed)
        var offset = 0
        while (offset < data.size && !inflater.finished()) {
            val produced = inflater.inflate(data, offset, data.size - offset)
            require(produced > 0) { "Incomplete auxiliary plane" }
            offset += produced
        }
        // Some streams place the checksum in a separate final block.
        if (!inflater.finished()) require(inflater.inflate(ByteArray(1)) == 0) { "Auxiliary overflow" }
        require(offset == AUX_SIZE && inflater.finished() && inflater.remaining == 0) {
            "Invalid PVS9 auxiliary plane"
        }
    } catch (error: DataFormatException) {
        throw IllegalArgumentException("Invalid zlib stream", error)
    } finally {
        inflater.end()
    }
}

/**
 * The live reader owns its RG8 scratch buffer. Reuse a result only for an exact
 * match of the previously validated zlib bytes. Raw packet readers with caller
 * buffers always inflate afresh. The R8 snapshot follows the image PTS through
 * the decoder queues, so it must not alias scratch or be rewritten later.
 */
private class LivePlane {
    val scratch = ByteArray(AUX_SIZE)
    private var previous: ByteArray? = null
    var mask: ByteArray? = null
        private set

    fun read(compressed: ByteArray, aadt: Boolean) {
        if (compressed.contentEquals(previous)) return
        inflateAuxiliary(compressed, scratch)
        previous = compressed
        if (aadt) {
            var i = 0
            while (i < scratch.size && scratch[i] == (-1).toByte()) i += 2
            mask = if (i == scratch.size) null else ByteArray(AUX_SIZE / 2) { scratch[2 * it] }
        }
    }
}

/** Validate both access units, matching pc/protocol/legend.rs. */
internal fun stereoSplit(video: ByteArray, codec: VideoCodec, requireIdr: Boolean = false): Int {
    require(video.size in 14..MAX_VIDEO) { "Invalid VID4 payload length" }
    val end = video.size - 4
    val split = ByteBuffer.wrap(video).order(ByteOrder.LITTLE_ENDIAN).getInt(end)
    require(split in 5..(end - 5)) { "Invalid VID4 left length" }
    checkUnit(video, codec, 0, split, requireIdr)
    checkUnit(video, codec, split, end, requireIdr)
    return split
}

// The low-overhead NVENC stream has one visible frame per eye and no OBU extensions.
// Use the eye boundary even on the early-left path, before the right eye has arrived.
private fun checkAv1(video: ByteArray, start: Int, limit: Int, requireKey: Boolean) {
    var at = start
    var sequence = false
    var frame = false
    var tiles = false
    while (at < limit) {
        val header = video[at++].toInt() and 255
        require(header and 0x87 == 2) { "Invalid AV1 OBU header" }
        var size = 0L
        var shift = 0
        while (true) {
            require(at < limit && shift < 56) { "Invalid AV1 OBU size" }
            val part = video[at++].toInt()
            size = size or ((part and 127).toLong() shl shift)
            if (part and 128 == 0) break
            shift += 7
        }
        require(size <= limit - at) { "Truncated AV1 OBU" }
        when (val kind = header shr 3) {
            1 -> {
                require(!frame && size >= 4 && video[at].toInt() and 0xf8 == 0)
                sequence = true
            }
            2 -> require(!frame && size == 0L)
            3, 6 -> {
                require(!frame && size >= 2)
                val flags = (video[at].toInt() and 255) shr 4
                require(flags == 1 || flags == 3) { "Expected visible AV1 key or inter frame" }
                require(!requireKey || (sequence && flags == 1)) { "Expected AV1 sequence and key frame" }
                frame = true
                tiles = kind == 6
            }
            4 -> {
                require(frame && size > 0)
                tiles = true
            }
            5, 15 -> Unit
            else -> throw IllegalArgumentException("Unsupported AV1 OBU")
        }
        at += size.toInt()
    }
    require(frame && tiles) { "Missing AV1 frame data" }
}

private fun checkUnit(video: ByteArray, codec: VideoCodec, start: Int, limit: Int, requireIdr: Boolean) {
    if (codec.av1) return checkAv1(video, start, limit, requireIdr)
    val hevc = codec != VideoCodec.AVC
    val header = if (hevc) 2 else 1
    var prefix = start
    var sets = 0
    while (prefix + 4 + header <= limit) {
        val one = prefix + if (video[prefix + 2].toInt() == 0) 3 else 2
        val body = one + 1 + header
        require(video[prefix].toInt() == 0 && video[prefix + 1].toInt() == 0 &&
            video[one].toInt() == 1 && body < limit) { "Expected VID4 $codec Annex B" }
        val nal = video[one + 1].toInt()
        require(nal >= 0) { "Invalid VID4 $codec NAL header" }
        if (hevc) {
            // Single layer, nonzero nuh_temporal_id_plus1.
            require(nal and 1 == 0 && video[one + 2].toInt() in 1..7) { "Invalid VID4 HEVC header" }
            when (val kind = nal shr 1) {
                in 0..31 -> {
                    require(!requireIdr || (kind in 19..20 && sets == 7)) {
                        "Expected VID4 HEVC VPS, SPS, PPS and IDR"
                    }
                    return
                }
                in 32..34 -> sets = sets or (1 shl (kind - 32))
                35, 38, 39, 40 -> Unit // AUD, filler, prefix or suffix SEI.
                else -> throw IllegalArgumentException("Unsupported VID4 HEVC NAL type")
            }
        } else when (nal and 31) {
            5 -> {
                require(!requireIdr || sets == 3) { "Expected VID4 SPS and PPS after CFG1" }
                return
            }
            1 -> {
                require(!requireIdr) { "Expected a VID4 IDR pair after CFG1" }
                return
            }
            7 -> sets = sets or 1
            8 -> sets = sets or 2
            6, 9, 12 -> Unit // SEI, AUD or filler before the picture.
            else -> throw IllegalArgumentException("Unsupported VID4 AVC NAL type")
        }
        prefix = body
        while (prefix + 3 <= limit && !(video[prefix].toInt() == 0 &&
                video[prefix + 1].toInt() == 0 && video[prefix + 2].toInt() == 1)) prefix++
        require(prefix > body) { "Empty VID4 $codec NAL" }
    }
    throw IllegalArgumentException("Missing VID4 $codec slice")
}

private fun DataInputStream.readFocus(aadt: AadtProfile?) = Focus(readInt(), readInt(), aadt)
private fun DataInputStream.readDuration() = readInt().toLong() and 0xffffffffL

/**
 * One reader and one pose writer per TCP connection. RDY1 shares the POS1
 * output lock, but never holds it while waiting for decoders. Discard the session and
 * close the socket on any error. Sequence counters do not cross reconnects.
 */
internal class Stream private constructor(
    private val input: DataInputStream, private val output: OutputStream,
    config: Config, val optics: Optics?, layout: VideoLayout?,
    val audio: AudioOffer?, private val version: Version?, anchors: Boolean, private val switchableAnchors: Boolean,
    private val vrsSupported: Boolean, private val dynamic: Boolean, private val handsEnabled: Boolean,
    faceEnabled: Boolean,
) {
    var config = config
        private set
    private var layout = layout
    private val eyeTracking = layout?.eyeTracking == true
    private val anchorRequests = mutableSetOf<Int>()
    private val anchorWrites = mutableSetOf<Int>()
    @Volatile var catalogSent = false
        private set
    // Odd epochs are active. An XR sample taken before a rapid off/on pair
    // must not be sent as a fresh observation after the second XAT1.
    @Volatile private var anchorEpoch = if (anchors) 1 else 0
    val activeAnchorEpoch: Int get() = anchorEpoch.let { if (it and 1 != 0) it else 0 }
    // Zero is an older protocol. Even epochs acknowledge a stopped tracker once.
    @Volatile var faceEpoch = if (version?.face != true) 0 else if (faceEnabled) 3 else 2
        private set
    private var reportedFaceEpoch = 0
    private var lastFrame = 0L
    private var opaqueRequested = false
    private var lastPose = 0L
    private val livePlane by lazy(LazyThreadSafetyMode.NONE) { LivePlane() }

    enum class Version(val dualHevc: Boolean = false, val hands: Boolean = false,
                       val controls: Boolean = false, val spatialOptions: Boolean = false,
                       val crown: Boolean = false, val setup: Boolean = false, val preview: Boolean = false,
                       val liveAnchors: Boolean = false, val face: Boolean = false, val floor: Boolean = false,
                       val telemetry: Boolean = false, val dualAv1: Boolean = false,
                       val tenBit: Boolean = false, val expandedPlanar: Boolean = false) {
        PSP3, PSP4, PSP5(dualHevc = true), PSP6(hands = true), PSP7(dualHevc = true, hands = true),
        PSP8(hands = true, controls = true), PSP9(dualHevc = true, hands = true, controls = true),
        PSPG(hands = true, controls = true, spatialOptions = true),
        PSPH(dualHevc = true, hands = true, controls = true, spatialOptions = true),
        PSPI(hands = true, controls = true, spatialOptions = true, crown = true),
        PSPJ(dualHevc = true, hands = true, controls = true, spatialOptions = true, crown = true),
        PSPK(hands = true, controls = true, spatialOptions = true, crown = true, setup = true),
        PSPL(dualHevc = true, hands = true, controls = true, spatialOptions = true, crown = true, setup = true),
        PSPM(hands = true, controls = true, spatialOptions = true, preview = true),
        PSPN(dualHevc = true, hands = true, controls = true, spatialOptions = true, preview = true),
        PSPO(hands = true, controls = true, spatialOptions = true, crown = true, setup = true, preview = true),
        PSPP(dualHevc = true, hands = true, controls = true, spatialOptions = true, crown = true, setup = true, preview = true),
        PSPQ(hands = true, controls = true, spatialOptions = true, preview = true, liveAnchors = true),
        PSPR(dualHevc = true, hands = true, controls = true, spatialOptions = true, preview = true, liveAnchors = true),
        PSPS(hands = true, controls = true, spatialOptions = true, crown = true, setup = true, preview = true, liveAnchors = true),
        PSPT(dualHevc = true, hands = true, controls = true, spatialOptions = true, crown = true, setup = true, preview = true, liveAnchors = true),
        PSPU(hands = true, controls = true, spatialOptions = true, crown = true, setup = true, preview = true, liveAnchors = true, face = true),
        PSPV(dualHevc = true, hands = true, controls = true, spatialOptions = true, crown = true, setup = true, preview = true, liveAnchors = true, face = true),
        PSPW(hands = true, controls = true, spatialOptions = true, crown = true, setup = true, preview = true, liveAnchors = true, face = true, floor = true),
        PSPX(dualHevc = true, hands = true, controls = true, spatialOptions = true, crown = true, setup = true, preview = true, liveAnchors = true, face = true, floor = true),
        PSPY(hands = true, controls = true, spatialOptions = true, crown = true, setup = true, preview = true, liveAnchors = true, face = true, floor = true, telemetry = true),
        PSPZ(dualHevc = true, hands = true, controls = true, spatialOptions = true, crown = true, setup = true, preview = true, liveAnchors = true, face = true, floor = true, telemetry = true),
        PSQ9(dualAv1 = true, dualHevc = true, hands = true, controls = true, telemetry = true),
        PSQ1(dualAv1 = true, dualHevc = true, hands = true, controls = true, spatialOptions = true, crown = true, setup = true, preview = true, liveAnchors = true, face = true, floor = true, telemetry = true),
        PSR9(tenBit = true, dualAv1 = true, dualHevc = true, hands = true, controls = true, telemetry = true),
        PSR1(tenBit = true, dualAv1 = true, dualHevc = true, hands = true, controls = true, spatialOptions = true, crown = true, setup = true, preview = true, liveAnchors = true, face = true, floor = true, telemetry = true),
        PSS9(expandedPlanar = true, tenBit = true, dualAv1 = true, dualHevc = true, hands = true, controls = true, telemetry = true),
        PSS1(expandedPlanar = true, tenBit = true, dualAv1 = true, dualHevc = true, hands = true, controls = true, spatialOptions = true, crown = true, setup = true, preview = true, liveAnchors = true, face = true, floor = true, telemetry = true);

        val requiresVid4 get() = dualHevc || hands
    }

    class Offer(
        private val input: DataInputStream, private val output: OutputStream,
        val config: Config, val layout: VideoLayout?,
        val audio: AudioOffer? = null, val version: Version? = null, val anchors: Boolean = false,
        val switchableAnchors: Boolean = false, private val faceEnabled: Boolean = false,
    ) {
        companion object {
            fun live(input: DataInputStream, output: OutputStream, version: Version): Offer {
                val video = Config.read(input)
                require(video.stereo) { "A live stream requires XRF2" }
                val layout = VideoLayout.read(input, video, version)
                val audio = AudioOffer.read(input)
                val policy = if (version.spatialOptions) {
                    require(input.readInt() == XAS1) { "Expected XAS1" }
                    input.readInt().also {
                        require(it in 0..1 || (version.liveAnchors && it == 2)) { "Invalid XAS1" }
                    }
                } else 0
                val face = if (version.face) {
                    require(input.readInt() == XFS1) { "Expected XFS1" }
                    input.readInt().also { require(it in 0..1) { "Invalid XFS1" } } == 1
                } else false
                return Offer(input, output, video, layout, audio, version, policy == 1, version.liveAnchors && policy != 0, face)
            }
        }

        /** XR must provide real VIEW transforms. No tracking is sent until after the acknowledgement. */
        fun accept(local: Optics, peripheralVrs: Boolean = false, dynamic: Boolean = false,
                   handsReady: Boolean = false): Stream {
            val vid4 = layout?.legend == true && version != null && version != Version.PSP3
            val advertiseVrs = peripheralVrs && vid4
            val advertiseDynamic = (dynamic || version?.requiresVid4 == true) && vid4
            val advertiseHands = handsReady && version?.hands == true && advertiseDynamic
            val applied = if (config.stereo) {
                output.write(local.packet(advertiseVrs, advertiseDynamic, advertiseHands))
                output.flush()
                // A running driver can retain a different projection after reconnect.
                Optics.readAck(input)
            } else null
            return Stream(input, output, config, applied, layout, audio, version, anchors, switchableAnchors,
                advertiseVrs, advertiseDynamic, advertiseHands, faceEnabled)
        }
    }

    companion object {
        /** The offline fixture and JVM probe use PVS9 alone, with no desktop negotiation. */
        fun open(input: DataInputStream, output: OutputStream, local: Optics): Stream {
            val config = Config.read(input)
            require(config.width == 3840 && config.height == 1776)
            return Offer(input, output, config, null).accept(local)
        }
    }

    private var lastHandsActive: Boolean? = null

    @Synchronized fun sendTiming(packet: ByteArray) {
        check(version?.telemetry == true && lastPose != 0L)
        require(packet.size == 84 && ByteBuffer.wrap(packet).int == 0x58544d31)
        output.write(packet)
        output.flush()
    }

    @Synchronized fun sendFloor(generation: Int, source: Int, shiftY: Float) {
        check(version?.floor == true && lastPose != 0L)
        require(generation > 0 && source in 0..2 && shiftY in -100f..100f)
        output.write(ByteBuffer.allocate(16).putInt(XFL1).putInt(generation).putInt(source).putFloat(shiftY).array())
        output.flush()
    }

    @Synchronized fun sendCrown(snapshot: ByteArray) {
        check(version?.crown == true && lastPose != 0L)
        if (version.setup) require(snapshot.size == 72 && ByteBuffer.wrap(snapshot).int == 0x58484932)
        else require(snapshot.size == 52 && ByteBuffer.wrap(snapshot).int == 0x58484931)
        output.write(snapshot)
        output.flush()
    }

    @Synchronized private fun switchAnchors(value: Int) {
        require(switchableAnchors && value in 0..1 && lastPose != 0L) { "Unnegotiated or invalid XAS1" }
        // The output lock puts the acknowledgement after all old reports and
        // before any new ones, without waiting for permissions or disk access.
        if (anchorEpoch and 1 != value) anchorEpoch++
        output.write(ByteBuffer.allocate(8).putInt(XAT1).putInt(value).array())
        output.flush()
    }

    @Synchronized fun sendCatalog(catalog: ByteArray) {
        check(lastPose != 0L && !catalogSent)
        if (activeAnchorEpoch == 0 && switchableAnchors) return
        check(activeAnchorEpoch != 0)
        output.write(catalog)
        output.flush()
        catalogSent = true
    }

    @Synchronized fun sendAck(ack: AnchorAck) {
        check(catalogSent)
        output.write(ack.bytes())
        output.flush()
    }

    @Synchronized fun sendAnchor(report: AnchorReport, epoch: Int = activeAnchorEpoch) {
        check(catalogSent)
        if (epoch == 0 || epoch != activeAnchorEpoch) return
        output.write(report.bytes())
        output.flush()
    }

    @Synchronized fun sendPose(pose: Pose, gaze: Gaze? = null, hands: Hands? = null,
                               initial: ByteArray? = null, face: Face? = null) {
        require(pose.id > lastPose) { "Non-increasing POS1 id" }
        require((initial != null) == (lastPose == 0L && version?.setup == true)) { "Unexpected or missing initial XHI2" }
        if (initial != null) require(initial.size == 72 && ByteBuffer.wrap(initial).int == 0x58484932)
        // Preserve the exact first POS1+EYE1 handshake. Decide whether to send a release
        // here, after dropping superseded XR samples, and never interleave RDY1.
        val sample = hands?.takeIf { lastPose != 0L && handsEnabled &&
            (it.active || lastHandsActive != false) }
        val expression = face?.takeIf { lastPose != 0L && version?.face == true && it.epoch == faceEpoch &&
            (it.epoch and 1 != 0 || reportedFaceEpoch != it.epoch) }
        output.write(pose.packet(eyeTracking, gaze, sample, expression))
        if (initial != null) output.write(initial)
        output.flush()
        if (sample != null) lastHandsActive = sample.active
        if (expression != null) reportedFaceEpoch = expression.epoch
        lastPose = pose.id
    }

    class HostStopped : java.io.IOException("PC ended the session")

    fun readFrame(auxiliaryBuffer: ByteArray = ByteArray(AUX_SIZE)): Frame =
        readFrame(auxiliaryBuffer, null)

    /** The live client reads only mask, never the reusable auxiliary bytes. */
    fun readLiveFrame(controls: ((Controls) -> Unit)? = null, onAnchorRequest: ((AnchorRequest) -> Unit)? = null,
                      onAnchorWrite: ((AnchorWrite) -> Unit)? = null,
                      onCrown: ((Int) -> Unit)? = null,
                      onPreview: ((UUID) -> Unit)? = null,
                      onAnchorSync: ((Boolean) -> Unit)? = null,
                      onLeft: ((Frame) -> Unit)? = null,
                      resize: ((Config, VideoLayout) -> Unit)? = null): Frame =
        readFrame(livePlane.scratch, livePlane, resize, controls, onAnchorRequest, onAnchorWrite, onCrown, onPreview, onAnchorSync, onLeft)

    private fun resize(update: ((Config, VideoLayout) -> Unit)?) {
        require(dynamic && update != null && layout?.legend == true) { "Unnegotiated CFG1" }
        val video = Config.read(input)
        val next = VideoLayout.read(input, video, checkNotNull(version))
        require(next.legend && next != layout &&
            video == config.copy(width = video.width, height = video.height) &&
            (video.width == video.height) == (config.width == config.height)) {
            "CFG1 must change the VID4 resolution or codec"
        }
        update(video, next)
        config = video
        layout = next
        synchronized(this) {
            output.write(ByteBuffer.allocate(8).putInt(RDY1).putInt(next.renderWidth).array())
            output.flush()
        }
    }

    private fun readFrame(auxiliary: ByteArray, live: LivePlane?,
                          update: ((Config, VideoLayout) -> Unit)? = null,
                          controls: ((Controls) -> Unit)? = null,
                          onAnchorRequest: ((AnchorRequest) -> Unit)? = null,
                          onAnchorWrite: ((AnchorWrite) -> Unit)? = null,
                          onCrown: ((Int) -> Unit)? = null,
                          onPreview: ((UUID) -> Unit)? = null,
                          onAnchorSync: ((Boolean) -> Unit)? = null,
                          onLeft: ((Frame) -> Unit)? = null): Frame = with(input) {
        var type = readInt()
        var resized = false
        while (type == XLB1 || type == CFG1 || type == CTL1 || type == XHC1 || type == XHC2 ||
            type == XAS1 || type == XAC1 || type == XAD1 || type == XAW1 || type == XAP1 || type == XFS1) {
            if (type == XLB1) {
                val value = readInt()
                // sendPose publishes lastPose after flushing the first pose packet.
                synchronized(this@Stream) {
                    require(version?.telemetry == true && value in 0..1 && lastPose != 0L) { "Unnegotiated or invalid XLB1" }
                    opaqueRequested = value == 1
                }
            } else if (type == XFS1) {
                val value = readInt()
                synchronized(this@Stream) {
                    require(version?.face == true && value in 0..1 && lastPose != 0L) { "Unnegotiated or invalid XFS1" }
                    if (faceEpoch and 1 != value) faceEpoch++
                }
            } else if (type == XAS1) {
                require(switchableAnchors && onAnchorSync != null) { "Unnegotiated XAS1" }
                val value = readInt()
                switchAnchors(value)
                onAnchorSync(value == 1)
            } else if (type == XAP1) {
                require(version?.preview == true && activeAnchorEpoch != 0 && catalogSent && onPreview != null) { "Unnegotiated anchor preview" }
                val target = UUID(readLong(), readLong())
                require(target != UUID(0, 0)) { "Invalid preview UUID" }
                onPreview(target)
            } else if (type == XHC1 || type == XHC2) {
                require(version?.crown == true && version.setup == (type == XHC2) && onCrown != null) {
                    "Unnegotiated headset command"
                }
                val command = readInt()
                val last = if (type == XHC2) 35 else 33
                require(command ushr 6 in 1..65535 && command and 63 <= last) { "Invalid headset command" }
                onCrown(command)
            } else if (type == XAW1) {
                require(activeAnchorEpoch != 0 && catalogSent && onAnchorWrite != null) { "Unnegotiated anchor write" }
                val command = AnchorWrite.read(input)
                if (anchorWrites.add(command.request)) {
                    require(anchorWrites.size <= 1024) { "Too many anchor writes" }
                    onAnchorWrite(command)
                }
            } else if (type == XAC1 || type == XAD1) {
                require(activeAnchorEpoch != 0 && (!switchableAnchors || catalogSent) && onAnchorRequest != null) { "Unnegotiated anchor request" }
                val id = readInt()
                val command = AnchorRequest(id, if (type == XAD1) UUID(readLong(), readLong()) else null)
                // Always consume the full command, including a retransmitted delete's UUID.
                if (anchorRequests.add(id)) {
                    require(anchorRequests.size <= 1024) { "Too many anchor requests" }
                    onAnchorRequest(command)
                }
            } else if (type == CTL1) {
                require(version?.controls == true && controls != null) { "Unnegotiated CTL1" }
                controls(Controls.read(input, version.setup))
            } else {
                resize(update)
                resized = true
            }
            type = readInt()
        }
        val layout = this@Stream.layout
        if (type == END1) throw HostStopped()
        val hintedLeft = if (type == XSP1) {
            require(version?.telemetry == true && layout?.legend == true) { "Unnegotiated XSP1" }
            readInt().also { type = readInt() }
        } else null
        require(type == FRM9) { "Expected FRM9" }
        val id = readLong()
        require(id > lastFrame) { "Non-increasing FRM9 id" }
        val poseId = readLong()
        val sampleNs = readLong()
        val length = readInt()
        require(length in 4..MAX_VIDEO) { "Invalid video length" }
        require(hintedLeft == null || hintedLeft in 5..(length - 9)) { "Invalid XSP1 split" }
        val pose = Pose(poseId, sampleNs, readTransform(), readFloat())
        val totalUs = readDuration()
        val encodeUs = readDuration()
        val eyeNs = readLong()
        val aadt = layout?.aadt
        val legend = aadt != null
        val left = readFocus(aadt)
        val right = if (config.stereo) readFocus(aadt) else null
        val opacity = readInt()
        require(opacity in 0..256) { "Invalid opacity" }
        val plane = Plane.read(input)
        val flags = readInt()
        val validFlags = when {
            legend -> flags == 8 || (vrsSupported && flags == 24)
            !config.stereo -> flags in 0..1
            version == Version.PSP4 || version == Version.PSP5 -> flags in 0..15
            else -> flags in 0..7
        }
        require(validFlags) { "Unnegotiated FRM9 controls" }
        require(eyeNs >= 0 && (flags and 2 == 0 || eyeNs == 0L)) { "Invalid gaze timestamp" }

        if (layout != null) {
            require((flags and 2 == 0) == layout.foveated) { "FRM9 differs from the negotiated layout" }
        }
        val size = readInt()
        require(size in 1..MAX_COMPRESSED) { "Invalid zlib length" }
        val compressed = ByteArray(size).also(input::readFully)
        if (live == null) inflateAuxiliary(compressed, auxiliary) else live.read(compressed, legend)
        val requireIdr = resized || (version?.requiresVid4 == true && lastFrame == 0L)
        val video = ByteArray(length)
        fun frame(split: Int) = Frame(id, pose, totalUs, encodeUs, eyeNs, left, right, opacity,
            plane, flags, auxiliary, video, split, live?.mask, opaqueRequested)
        // Never feed partial startup/reconfiguration pairs. A bad tail or EOF after
        // early enqueue terminates the generation without queuing a matching right.
        if (hintedLeft != null && !requireIdr && onLeft != null) {
            val codec = checkNotNull(layout).codec
            input.readFully(video, 0, hintedLeft)
            checkUnit(video, codec, 0, hintedLeft, false)
            val pair = frame(hintedLeft)
            onLeft(pair)
            input.readFully(video, hintedLeft, length - hintedLeft)
            val end = length - 4
            require(ByteBuffer.wrap(video).order(ByteOrder.LITTLE_ENDIAN).getInt(end) == hintedLeft) {
                "XSP1 split differs from VID4"
            }
            checkUnit(video, codec, hintedLeft, end, false)
            lastFrame = id
            return@with pair
        }
        input.readFully(video)
        val leftBytes = if (legend) {
            stereoSplit(video, layout.codec, requireIdr).also {
                require(hintedLeft == null || it == hintedLeft) { "XSP1 split differs from VID4" }
            }
        } else {
            require(video[0] == 0.toByte() && video[1] == 0.toByte() &&
                (video[2] == 1.toByte() || (video[2] == 0.toByte() && video[3] == 1.toByte()))) {
                "Expected Annex B"
            }
            video.size
        }
        lastFrame = id
        frame(leftBytes)
    }
}
