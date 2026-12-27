package dev.svr2k.psvrp.headset.protocol

import java.io.DataInputStream
import java.io.OutputStream
import java.util.zip.DataFormatException
import java.util.zip.Inflater

internal const val END1 = 0x454e4431
private const val PVS9 = 0x50565339
private const val FRM9 = 0x46524d39
private const val MAX_VIDEO = 8 * 1024 * 1024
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
            require(readInt() == PVS9) { "Expected PVS9" }
            val config = Config(
                readUnsignedShort(), readUnsignedShort(), readUnsignedShort(), readUnsignedShort(),
                readFloat(), readFloat(),
            )
            require(readInt() == 0) { "PVS9 requires a zero-sized depth grid" }
            config
        }
    }
}

internal data class Focus(val x: Int, val y: Int) {
    init {
        require(x in 0..2880 && y in 0..2664 && x % 36 == 0 && y % 36 == 0) { "Invalid focus" }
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
    val auxiliary: ByteArray, val video: ByteArray,
) {
    val liveDepth get() = flags and 1 != 0
    val uniform get() = flags and 2 != 0
    val showFocus get() = flags and 4 != 0
}

private fun readAuxiliary(input: DataInputStream, size: Int, data: ByteArray): ByteArray {
    require(data.size == AUX_SIZE)
    require(size in 1..MAX_COMPRESSED) { "Invalid zlib length" }
    val compressed = ByteArray(size).also(input::readFully)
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
        return data
    } catch (error: DataFormatException) {
        throw IllegalArgumentException("Invalid zlib stream", error)
    } finally {
        inflater.end()
    }
}

private fun DataInputStream.readFocus() = Focus(readInt(), readInt())
private fun DataInputStream.readDuration() = readInt().toLong() and 0xffffffffL

/**
 * One reader and one pose writer per TCP connection. Discard the session and
 * close the socket on any error. Sequence counters do not cross reconnects.
 */
internal class Stream private constructor(
    private val input: DataInputStream, private val output: OutputStream,
    val config: Config, val optics: Optics?, private val layout: VideoLayout?,
    val audio: AudioOffer?,
) {
    private var lastFrame = 0L
    private var lastPose = 0L

    class Offer(
        private val input: DataInputStream, private val output: OutputStream,
        val config: Config, val layout: VideoLayout?,
        val audio: AudioOffer? = null,
    ) {
        companion object {
            fun live(input: DataInputStream, output: OutputStream): Offer {
                val video = Config.read(input)
                require(video.stereo) { "A live stream requires XRF2" }
                return Offer(input, output, video, VideoLayout.read(input, video), AudioOffer.read(input))
            }
        }

        /** XR must provide real VIEW transforms. No tracking is sent until after the acknowledgement. */
        fun accept(local: Optics): Stream {
            val applied = if (config.stereo) {
                output.write(local.packet())
                output.flush()
                // A running driver can retain a different projection after reconnect.
                Optics.readAck(input)
            } else null
            return Stream(input, output, config, applied, layout, audio)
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

    fun sendPose(pose: Pose, gaze: Gaze? = null) {
        require(pose.id > lastPose) { "Non-increasing POS1 id" }
        output.write(pose.packet(layout?.eyeTracking == true, gaze))
        output.flush()
        lastPose = pose.id
    }

    class HostStopped : java.io.IOException("PC ended the session")

    /** A live receiver may reuse its plane after extracting per-frame metadata. */
    fun readFrame(auxiliaryBuffer: ByteArray = ByteArray(AUX_SIZE)): Frame = with(input) {
        val type = readInt()
        if (type == END1) throw HostStopped()
        require(type == FRM9) { "Expected FRM9" }
        val id = readLong()
        require(id > lastFrame) { "Non-increasing FRM9 id" }
        val poseId = readLong()
        val sampleNs = readLong()
        val length = readInt()
        require(length in 4..MAX_VIDEO) { "Invalid video length" }
        val pose = Pose(poseId, sampleNs, readTransform(), readFloat())
        val totalUs = readDuration()
        val encodeUs = readDuration()
        val eyeNs = readLong()
        val left = readFocus()
        val right = if (config.stereo) readFocus() else null
        val opacity = readInt()
        require(opacity in 0..256) { "Invalid opacity" }
        val plane = Plane.read(input)
        val flags = readInt()
        require(flags in 0..(if (config.stereo) 7 else 1)) { "Unnegotiated FRM9 controls" }
        require(eyeNs >= 0 && (flags and 2 == 0 || eyeNs == 0L)) { "Invalid gaze timestamp" }

        if (layout != null) {
            require((flags and 2 == 0) == layout.foveated) { "FRM9 differs from the negotiated layout" }
        }
        val auxiliary = readAuxiliary(input, readInt(), auxiliaryBuffer)
        val video = ByteArray(length).also(input::readFully)
        require(video[0] == 0.toByte() && video[1] == 0.toByte() &&
            (video[2] == 1.toByte() || (video[2] == 0.toByte() && video[3] == 1.toByte()))) {
            "Expected Annex B"
        }
        lastFrame = id
        Frame(id, pose, totalUs, encodeUs, eyeNs, left, right, opacity, plane, flags, auxiliary, video)
    }
}
