package dev.svr2k.psvrp.headset

import android.util.Log
import dev.svr2k.psvrp.headset.protocol.Frame
import java.io.File
import java.io.IOException
import kotlin.concurrent.thread

/** Opt-in timing only. No file operations or locks on the input and decoder threads. */
internal class DecodeTiming(file: File) : AutoCloseable {
    private companion object {
        const val LIMIT = 15_000
        const val COLUMNS = 10
        const val DURATION_NS = 150_000_000_000L
    }

    private val rows = LongArray(LIMIT * COLUMNS)
    private val ready = IntArray(LIMIT)
    private var firstNs = 0L
    private var used = 0
    @Volatile private var published = 0
    @Volatile private var closing = false

    // The input thread passes the row offset through the existing codec PTS map.
    fun input(frame: Frame, receivedNs: Long, ptsUs: Long): Int {
        if (used == 0) firstNs = receivedNs
        if (used == LIMIT || receivedNs - firstNs >= DURATION_NS) return -1
        val i = used++ * COLUMNS
        rows[i] = frame.id
        rows[i + 1] = frame.pose.sampleNs
        rows[i + 2] = frame.totalUs
        rows[i + 3] = frame.encodeUs
        rows[i + 4] = frame.video.size.toLong()
        rows[i + 5] = receivedNs
        rows[i + 6] = ptsUs
        return i
    }

    // Single output thread. The volatile count publishes only complete rows,
    // even when MediaCodec skips an input or returns it out of order.
    fun released(i: Int, outputNs: Long, beforeNs: Long, afterNs: Long) {
        if (i < 0) return
        rows[i + 7] = outputNs
        rows[i + 8] = beforeNs
        rows[i + 9] = afterNs
        ready[published] = i
        published++
    }

    private val writer = thread(name = "PVS decode timing", isDaemon = true) {
        try {
            file.bufferedWriter().use { out ->
                out.write("id,pose,pcUs,encodeUs,bytes,received,pts,output,before,after\n")
                var written = 0
                val batch = StringBuilder(8192)
                while (true) {
                    val done = closing
                    val count = published
                    batch.setLength(0)
                    while (written < count) {
                        val i = ready[written++]
                        batch.append(rows[i])
                        for (j in 1 until COLUMNS) batch.append(',').append(rows[i + j])
                        batch.append('\n')
                    }
                    out.append(batch)
                    out.flush()
                    if (done || written == LIMIT) break
                    Thread.sleep(250)
                }
            }
        } catch (e: IOException) {
            Log.w(TAG, "Cannot write decode timing", e)
        }
    }

    override fun close() {
        closing = true
        writer.join(1_000)
    }
}
