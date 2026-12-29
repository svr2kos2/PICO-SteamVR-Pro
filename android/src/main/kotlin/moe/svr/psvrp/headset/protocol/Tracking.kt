package moe.svr.psvrp.headset.protocol

import java.io.DataInputStream
import java.nio.ByteBuffer

internal const val XRF2 = 0x58524632
private const val XRV1 = 0x58525631
private const val XRD0 = 0x58524430
private const val XRD1 = 0x58524431
private const val XRH0 = 0x58524830
private const val XRH1 = 0x58524831
private const val HND1 = 0x484e4431
private const val XFC2 = 0x58464332
private const val POS1 = 0x504f5331
private const val MIN_POSE_IPD = .045f
private const val MAX_POSE_IPD = .085f
private const val MAX_GAZE_SKEW_NS = 150_000_000L

/** Coordinates in metres, followed by a unit quaternion (x, y, z, w). */
internal data class Transform(
    val x: Float, val y: Float, val z: Float,
    val qx: Float, val qy: Float, val qz: Float, val qw: Float,
) {
    init {
        require(x.isFinite() && y.isFinite() && z.isFinite()) { "Non-finite translation" }
        require(qx * qx + qy * qy + qz * qz + qw * qw in .99f..1.01f) { "Invalid rotation" }
    }

    fun put(buffer: ByteBuffer) {
        buffer.putFloat(x).putFloat(y).putFloat(z)
            .putFloat(qx).putFloat(qy).putFloat(qz).putFloat(qw)
    }
}

internal fun DataInputStream.readTransform() = Transform(
    readFloat(), readFloat(), readFloat(), readFloat(), readFloat(), readFloat(), readFloat(),
)

internal data class Eye(
    val left: Float, val right: Float, val up: Float, val down: Float,
    val eyeToHead: Transform,
) {
    init {
        require(-left in .05f..5f && right in .05f..5f && up in .05f..5f && -down in .05f..5f) {
            "Invalid signed projection tangents"
        }
        with(eyeToHead) {
            require(x in -0.2f..0.2f && y in -0.2f..0.2f && z in -0.2f..0.2f) { "Invalid eye offset" }
        }
    }

    fun put(buffer: ByteBuffer) {
        buffer.putFloat(left).putFloat(right).putFloat(up).putFloat(down)
        eyeToHead.put(buffer)
    }
}

private fun DataInputStream.readEye() = Eye(readFloat(), readFloat(), readFloat(), readFloat(), readTransform())

/** XRD0/1 advertise live resizing without/with VRS. XRH0/1 add hand input. All use the same XRF2 reply. */
internal data class Optics(val left: Eye, val right: Eye) {
    init {
        val separation = right.eyeToHead.x.toDouble() - left.eyeToHead.x
        require(separation in (.04 - 1e-8)..(.09 + 1e-8)) { "Invalid eye separation" }
    }

    // XRF2 preserves physical eye offsets (40–90 mm), while POS1 has narrower limits.
    val poseIpd: Float
        get() = (right.eyeToHead.x - left.eyeToHead.x).coerceIn(MIN_POSE_IPD, MAX_POSE_IPD)

    fun packet(peripheralVrs: Boolean = false, dynamic: Boolean = false, hands: Boolean = false): ByteArray {
        val type = when {
            hands -> if (peripheralVrs) XRH1 else XRH0
            dynamic -> if (peripheralVrs) XRD1 else XRD0
            peripheralVrs -> XRV1
            else -> XRF2
        }
        val buffer = ByteBuffer.allocate(92).putInt(type)
        left.put(buffer)
        right.put(buffer)
        return buffer.array()
    }

    companion object {
        fun readAck(input: DataInputStream): Optics {
            val type = input.readInt()
            if (type == END1) throw Stream.HostStopped()
            require(type == XRF2) { "Expected XRF2 acknowledgement" }
            return Optics(input.readEye(), input.readEye())
        }
    }
}

/** Orientation relative to the exact same world space as POS1. Missing samples are explicit. */
internal class Gaze private constructor(
    private val ns: Long, private val x: Float, private val y: Float,
    private val z: Float, private val w: Float,
) {
    companion object {
        fun sample(ns: Long, x: Float, y: Float, z: Float, w: Float): Gaze? {
            if (ns <= 0L || x*x + y*y + z*z + w*w !in .999f..1.001f) return null
            return Gaze(ns, x, y, z, w)
        }

        /** Both times use CLOCK_MONOTONIC. Zero means the runtime omitted the sensor time. */
        fun tracked(poseNs: Long, sensorNs: Long, values: FloatArray): Gaze? {
            if (poseNs <= 0L || sensorNs < 0L || values.size != 11) return null
            val ns = if (sensorNs == 0L) poseNs else sensorNs
            // The same inclusive 150 ms window is enforced by the desktop.
            if (kotlin.math.abs(ns - poseNs) > MAX_GAZE_SKEW_NS) return null
            return sample(ns, values[7], values[8], values[9], values[10])
        }

        fun append(buffer: ByteBuffer, gaze: Gaze?) {
            buffer.putInt(0x45594531).putLong(gaze?.ns ?: 0L)
                .putFloat(gaze?.x ?: 0f).putFloat(gaze?.y ?: 0f)
                .putFloat(gaze?.z ?: 0f).putFloat(gaze?.w ?: 1f)
        }
    }
}

/** Left then right, each with pinch strength followed by 26 OpenXR xyz/xyzw joints.
 * JNI reuses its buffer. Snapshot the active data before the next xrWaitFrame. */
internal class Hands private constructor(
    private val left: Int, private val right: Int, private val data: FloatArray?,
) {
    val active get() = data != null

    fun append(buffer: ByteBuffer, pose: Pose) {
        buffer.putInt(HND1).putLong(pose.id).putLong(pose.sampleNs)
        for (side in 0..1) {
            val mask = if (side == 0) left else right
            buffer.putInt(mask)
            if (mask == 0) {
                buffer.put(emptyHand)
            } else {
                val values = checkNotNull(data)
                val start = side * FLOATS
                for (i in start until start + FLOATS) buffer.putFloat(values[i])
            }
        }
    }

    companion object {
        private const val FLOATS = 1 + 26 * 7
        const val BYTES = 20 + 2 * (4 + FLOATS * 4)
        private val emptyHand = ByteArray(FLOATS * 4)
        private val inactive = Hands(0, 0, null)

        fun snapshot(left: Int, right: Int, values: FloatArray): Hands =
            if (left == 0 && right == 0) inactive else Hands(left, right, values.copyOf())
    }
}

/** The optional face sample shares its POS1 timestamp. Epoch is local, never on the wire. */
internal class Face private constructor(val epoch: Int, private val flags: Int, private val values: FloatArray?) {
    fun append(buffer: ByteBuffer, pose: Pose) {
        buffer.putInt(XFC2).putInt(flags).putLong(pose.sampleNs)
        if (values == null) buffer.put(neutral)
        else for (value in values) buffer.putFloat(value)
    }

    companion object {
        private const val COUNT = 2 + 52 // VIEW pitch, yaw in degrees, then XrFaceExpressionBD
        const val BYTES = 16 + COUNT * 4
        const val DENIED = 16
        const val PAUSED = 64
        private val neutral = ByteArray(COUNT * 4)

        // JNI reuses one array. Never retain stale weights on errors or disabled tracking.
        fun snapshot(epoch: Int, flags: Int, values: FloatArray?): Face? {
            if (epoch == 0) return null
            if (epoch and 1 == 0) return Face(epoch, 0, null)
            val status = flags and (DENIED or 32 or PAUSED)
            if (status != 0 || flags and 7 == 0 || values?.size != COUNT) return Face(epoch, 8 or status, null)
            return Face(epoch, 8 or (flags and 7), values.copyOf())
        }
    }
}

internal data class Pose(
    val id: Long, val sampleNs: Long, val transform: Transform, val ipd: Float,
) {
    init {
        // An unbound FRM9 may have no matching sample.
        require(id >= 0 && sampleNs >= 0 && ipd in MIN_POSE_IPD..MAX_POSE_IPD) { "Invalid pose" }
    }

    fun packet(includeGaze: Boolean = false, gaze: Gaze? = null, hands: Hands? = null,
               face: Face? = null): ByteArray {
        require(id > 0 && sampleNs > 0) { "Missing POS1 sample" }
        val size = (if (includeGaze) 80 else 52) + (if (hands != null) Hands.BYTES else 0) +
            (if (face != null) Face.BYTES else 0)
        val buffer = ByteBuffer.allocate(size).putInt(POS1).putLong(id).putLong(sampleNs)
        transform.put(buffer)
        buffer.putFloat(ipd)
        if (includeGaze) Gaze.append(buffer, gaze)
        hands?.append(buffer, this)
        face?.append(buffer, this)
        return buffer.array()
    }
}
