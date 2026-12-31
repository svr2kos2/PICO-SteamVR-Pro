package moe.svr.psvrp.headset

import moe.svr.psvrp.headset.protocol.Eye
import moe.svr.psvrp.headset.protocol.Frame
import moe.svr.psvrp.headset.protocol.Optics
import moe.svr.psvrp.headset.protocol.Transform
import java.util.TreeMap

internal fun FloatArray.transform(at: Int = 0) = Transform(
    this[at], this[at + 1], this[at + 2], this[at + 3], this[at + 4], this[at + 5], this[at + 6],
)

internal fun FloatArray.headsetOptics(): Optics {
    require(size == 22)
    fun eye(i: Int) = Eye(this[i], this[i + 1], this[i + 2], this[i + 3], transform(i + 4))
    return Optics(eye(0), eye(11))
}

private fun Transform.write(dest: FloatArray, at: Int) {
    dest[at] = x
    dest[at + 1] = y
    dest[at + 2] = z
    dest[at + 3] = qx
    dest[at + 4] = qy
    dest[at + 5] = qz
    dest[at + 6] = qw
}

private fun Eye.write(dest: FloatArray, at: Int) {
    dest[at] = left
    dest[at + 1] = right
    dest[at + 2] = up
    dest[at + 3] = down
    eyeToHead.write(dest, at + 4)
}

/** Retain only metadata and any non-opaque R8 mask after queueInputBuffer. */
internal class FrameMetadata(frame: Frame, private val optics: Optics, val timingRow: Int = -1,
                             val receivedNs: Long = 0L) {
    // Published before releaseOutputBuffer on the second drain. The XR thread
    // reads these only after both images with this PTS have been acquired.
    @Volatile var decodedLeftUs = 0
    @Volatile var decodedRightUs = 0
    @Volatile var outputSkewUs = 0
    @Volatile var backlog = 0
    val id = frame.id
    val pose = frame.pose
    val mask = frame.mask
    private val left = frame.left
    private val right = requireNotNull(frame.right)
    private val uniform = frame.uniform
    private val openXrRotation = frame.openXrRotation
    private val opacity = frame.opacity / 256f
    private val peripheralVrs = frame.peripheralVrs
    private val opaqueRequested = frame.opaqueRequested

    /** Mirrors cpp/geometry.hpp. Use the returned FRM9 pose and applied XRF2 calibration. */
    fun publish(dest: FloatArray) {
        require(dest.size == 38)
        pose.transform.write(dest, 0)
        optics.left.write(dest, 7)
        optics.right.write(dest, 18)
        dest[29] = left.x.toFloat()
        dest[30] = left.y.toFloat()
        dest[31] = right.x.toFloat()
        dest[32] = right.y.toFloat()
        dest[33] = if (uniform) 1f else 0f
        dest[34] = if (openXrRotation) 1f else 0f
        dest[35] = opacity
        dest[36] = if (peripheralVrs) 1f else 0f
        dest[37] = if (opaqueRequested) 1f else 0f
    }
}

/**
 * AImageReader can drop stale pictures. Select metadata by the actual acquired
 * timestamp, never by the most recent network packet or a presumed FIFO.
 */
internal class SurfaceFrames {
    private val frames = TreeMap<Long, FrameMetadata>()
    private var last = Long.MIN_VALUE

    @Synchronized fun pendingCount(): Int = frames.size

    // Called on the XR thread only after the old drains and readers are gone.
    // PTS remains monotonic across decoder generations.
    @Synchronized fun discardPending() = frames.clear()

    @Synchronized fun submit(pts: Long, frame: FrameMetadata) {
        check(pts > last && !frames.containsKey(pts)) { "Duplicate decoder timestamp" }
        check(frames.size < 32) { "Decoder surface stalled" }
        frames[pts] = frame
    }

    @Synchronized fun latch(pts: Long): FrameMetadata {
        val selected = checkNotNull(frames.remove(pts)) { "Unmatched decoder timestamp $pts" }
        frames.headMap(pts).clear()
        last = pts
        return selected
    }
}
