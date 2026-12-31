package moe.svr.psvrp.headset

import moe.svr.psvrp.headset.protocol.Frame
import java.util.TreeMap
import kotlin.math.abs

/**
 * One input thread, one drain per eye. Publish metadata on the first
 * dequeue or, if the left eye beats the network, once its tail is verified.
 * The right input always waits for the complete pair. Only native acquisition
 * of matching image timestamps can latch it. No codec calls under this lock.
 */
internal class StereoOutputs(private val frames: SurfaceFrames, private val timing: DecodeTiming?) {
    private class Pending(var frame: FrameMetadata?) {
        val input = LongArray(2)
        val output = LongArray(2)
        var before = 0L
        var after = 0L
        var released = 0
    }
    private val pending = TreeMap<Long, Pending>()
    private val last = LongArray(2)
    private val counts = LongArray(2)
    private var queued = 0L
    private var pairs = 0L
    private var firstNs = 0L
    private var lastNs = 0L
    private var maxGapUs = 0L
    private var maxSkewUs = 0L
    private var maxDecodeUs = 0L

    private var early: Frame? = null

    @Synchronized fun queue(pts: Long, frame: FrameMetadata) {
        check(early == null)
        register(pts, frame)
    }

    @Synchronized fun beginLeft(pts: Long, frame: Frame) {
        check(early == null)
        register(pts, null)
        early = frame
    }

    /** Complete exactly the provisional input. A short read never gets this far. */
    @Synchronized fun finishLeft(frame: Frame, metadata: FrameMetadata): Long {
        check(early === frame && metadata.id == frame.id)
        val item = checkNotNull(pending[queued])
        check(item.frame == null && item.output[1] == 0L)
        item.frame = metadata
        early = null
        if (item.output[0] != 0L) frames.submit(queued, metadata)
        return queued
    }

    private fun register(pts: Long, frame: FrameMetadata?) {
        check(pts > queued) { "Non-increasing stereo PTS" }
        check(pending.size < 64) { "Stereo output stalled" }
        queued = pts
        pending[pts] = Pending(frame)
    }

    // A common PTS pairs the images but may precede receipt of the right
    // access unit. Observe each queueInputBuffer call using the monotonic clock.
    @Synchronized fun entering(eye: Int, pts: Long, nowNs: Long = System.nanoTime()) {
        checkNotNull(pending[pts]).input[eye] = nowNs
    }

    @Synchronized fun dequeued(eye: Int, pts: Long, nowNs: Long) {
        check(pts > last[eye]) { "Non-increasing stereo output PTS eye=$eye" }
        val item = checkNotNull(pending[pts]) { "Unknown stereo PTS eye=$eye pts=$pts" }
        val frame = item.frame
        check(eye == 0 || frame != null)
        if (frame != null && item.output[1 - eye] == 0L) frames.submit(pts, frame)
        item.output[eye] = nowNs
        if (frame != null && frame.receivedNs > 0L && item.output[1 - eye] != 0L) {
            fun us(ns: Long) = (ns / 1_000).coerceIn(0, Int.MAX_VALUE.toLong()).toInt()
            frame.decodedLeftUs = us(item.output[0] - item.input[0])
            frame.decodedRightUs = us(item.output[1] - item.input[1])
            frame.outputSkewUs = us(abs(item.output[0] - item.output[1]))
            val later = maxOf(item.output[0], item.output[1])
            // Count only newer complete pairs entered by the time the late
            // eye dequeued. Either drain can wait for this lock after dequeue.
            frame.backlog = if (queued == pts) 0 else pending.tailMap(pts, false).values.count {
                it.input[0] in 1..later && it.input[1] in 1..later
            }
        }
        last[eye] = pts
        counts[eye]++
        // Both drains have moved past these PTSs. One codec skipped an input.
        pending.headMap(minOf(last[0], last[1])).clear()
    }

    /** Returns the new count after both releases, or zero for the first eye. */
    @Synchronized fun released(eye: Int, pts: Long, beforeNs: Long, afterNs: Long): Long {
        val item = checkNotNull(pending[pts])
        val bit = 1 shl eye
        check(item.output[eye] != 0L && item.released and bit == 0)
        item.released = item.released or bit
        item.before = maxOf(item.before, beforeNs)
        item.after = maxOf(item.after, afterNs)
        if (item.released != 3) return 0
        pending.remove(pts)
        val outputNs = maxOf(item.output[0], item.output[1])
        // The two drain threads publish only one complete timing row per PTS.
        timing?.released(checkNotNull(item.frame).timingRow, outputNs, item.before, item.after)
        if (pairs == 0L) firstNs = outputNs
        else maxGapUs = maxOf(maxGapUs, (outputNs - lastNs) / 1_000)
        lastNs = outputNs
        maxSkewUs = maxOf(maxSkewUs, abs(item.output[1] - item.output[0]) / 1_000)
        maxDecodeUs = maxOf(maxDecodeUs, outputNs / 1_000 - pts)
        return ++pairs
    }

    @Synchronized fun stats(): String {
        val gapUs = if (pairs > 1) (lastNs - firstNs) / (pairs - 1) / 1_000 else 0L
        return "decodedLeft=${counts[0]} decodedRight=${counts[1]} paired=$pairs " +
            "meanPairIntervalUs=$gapUs maxPairIntervalUs=$maxGapUs maxOutputSkewUs=$maxSkewUs " +
            "maxQueueToPairUs=$maxDecodeUs"
    }
}
