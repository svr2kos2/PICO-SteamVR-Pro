package moe.svr.psvrp.headset

import java.nio.ByteBuffer
import java.util.concurrent.ArrayBlockingQueue

/** Single XR producer, single tracking writer. Never wait for space or use an
 * unbounded backlog. The sequence lets the PC discard incomplete intervals. */
internal class XrTimings {
    private val pending = ArrayBlockingQueue<ByteArray>(4)
    private var sequence = 0
    var latched: FrameMetadata? = null

    fun submitted(display: Long, wait: Long, picked: Long, arrival: Long, flags: Int) {
        val frame = latched ?: return
        val packet = ByteBuffer.allocate(84)
            .putInt(0x58544d31).putInt(flags)
            .putLong(frame.id).putLong(frame.pose.sampleNs)
            .putLong(display).putLong(wait).putLong(picked).putLong(arrival)
            .putLong(frame.receivedNs).putInt(frame.decodedLeftUs).putInt(frame.decodedRightUs)
            .putInt(frame.backlog).putInt(++sequence).putInt(frame.outputSkewUs).array()
        if (!pending.offer(packet)) {
            pending.poll()
            pending.offer(packet)
        }
    }

    fun drain(send: (ByteArray) -> Unit) {
        repeat(4) { send(pending.poll() ?: return) }
    }
}
