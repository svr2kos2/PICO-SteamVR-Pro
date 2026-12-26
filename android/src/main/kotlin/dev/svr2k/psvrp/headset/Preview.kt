package dev.svr2k.psvrp.headset

import android.media.MediaCodec
import android.media.MediaFormat
import android.os.Handler
import android.os.Looper
import android.view.Surface
import dev.svr2k.psvrp.headset.protocol.hevcPictureOffset
import java.nio.ByteBuffer
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/** Foreground diagnostic only. The activity releases the surface after this returns. */
internal fun renderSample(result: ProbeResult, surface: Surface) {
    val bytes = result.frame.video
    val picture = hevcPictureOffset(bytes)
    val format = MediaFormat.createVideoFormat(
        MediaFormat.MIMETYPE_VIDEO_HEVC, result.config.width, result.config.height,
    ).apply {
        setByteBuffer("csd-0", ByteBuffer.wrap(bytes, 0, picture).slice())
    }

    val codec = MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_VIDEO_HEVC)
    try {
        codec.configure(format, surface, null, 0)
        val displayed = CountDownLatch(1)
        codec.setOnFrameRenderedListener({ _, _, _ -> displayed.countDown() }, Handler(Looper.getMainLooper()))
        codec.start()
        val slot = codec.dequeueInputBuffer(1_000_000)
        check(slot >= 0)
        val length = bytes.size - picture
        checkNotNull(codec.getInputBuffer(slot)).put(bytes, picture, length)
        codec.queueInputBuffer(slot, 0, length, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM)

        val info = MediaCodec.BufferInfo()
        val deadline = System.nanoTime() + 3_000_000_000L
        while (System.nanoTime() < deadline && !Thread.currentThread().isInterrupted) {
            val index = codec.dequeueOutputBuffer(info, 50_000)
            if (index < 0) continue
            val render = info.size > 0 && info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG == 0
            codec.releaseOutputBuffer(index, render)
            if (render) {
                check(displayed.await(1, TimeUnit.SECONDS)) { "Render timed out" }
                return
            }
            check(info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM == 0) { "Empty output" }
        }
        error("Decoder timed out")
    } finally {
        codec.release()
    }
}
