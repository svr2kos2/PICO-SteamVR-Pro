package dev.svr2k.psvrp.headset.protocol

import java.io.DataInputStream
import java.nio.ByteBuffer

internal const val XRF2 = 0x58524632
private const val POS1 = 0x504f5331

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

/** XRF2 opts in to stereo focus controls only. */
internal data class Optics(val left: Eye, val right: Eye) {
    init {
        val separation = right.eyeToHead.x.toDouble() - left.eyeToHead.x
        require(separation in (.04 - 1e-8)..(.09 + 1e-8)) { "Invalid eye separation" }
    }

    fun packet(): ByteArray {
        val buffer = ByteBuffer.allocate(92).putInt(XRF2)
        left.put(buffer)
        right.put(buffer)
        return buffer.array()
    }

    companion object {
        fun readAck(input: DataInputStream): Optics {
            require(input.readInt() == XRF2) { "Expected XRF2 acknowledgement" }
            return Optics(input.readEye(), input.readEye())
        }
    }
}

internal data class Pose(
    val id: Long, val sampleNs: Long, val transform: Transform, val ipd: Float,
) {
    init {
        // An unbound FRM9 may have no matching sample.
        require(id >= 0 && sampleNs >= 0 && ipd in 0.04f..0.09f) { "Invalid pose" }
    }

    fun packet(): ByteArray {
        require(id > 0 && sampleNs > 0) { "Missing POS1 sample" }
        val buffer = ByteBuffer.allocate(52).putInt(POS1).putLong(id).putLong(sampleNs)
        transform.put(buffer)
        return buffer.putFloat(ipd).array()
    }
}
