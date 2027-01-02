package moe.svr.psvrp.headset

import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.graphics.PathMeasure
import android.graphics.PorterDuff
import android.view.Surface

/** Headset outline on the XR worker's borrowed Surface. Codes match PassthroughNotice. */
internal class PassthroughHud {
    // Start at the top. Removing equal lengths from both ends leaves the last
    // white segment centred on the nose bridge, like the system dial.
    private val visor = Path().apply {
        moveTo(192f, 70f)
        cubicTo(260f, 70f, 309f, 100f, 309f, 151f)
        cubicTo(309f, 190f, 280f, 218f, 245f, 218f)
        cubicTo(222f, 218f, 205f, 202f, 192f, 202f)
        cubicTo(179f, 202f, 162f, 218f, 139f, 218f)
        cubicTo(104f, 218f, 75f, 190f, 75f, 151f)
        cubicTo(75f, 100f, 124f, 70f, 192f, 70f)
        close()
    }
    private val perimeter = PathMeasure(visor, true)
    private val segment = Path()
    private val palm = Path().apply {
        moveTo(168f, 151f)
        lineTo(158f, 139f)
        cubicTo(151f, 131f, 142f, 140f, 148f, 149f)
        lineTo(166f, 172f)
        cubicTo(181f, 191f, 222f, 184f, 222f, 152f)
        lineTo(222f, 128f)
        cubicTo(222f, 119f, 209f, 119f, 209f, 128f)
        lineTo(209f, 139f)
        lineTo(209f, 115f)
        cubicTo(209f, 105f, 195f, 105f, 195f, 115f)
        lineTo(195f, 137f)
        lineTo(195f, 108f)
        cubicTo(195f, 98f, 181f, 98f, 181f, 108f)
        lineTo(181f, 137f)
        lineTo(181f, 116f)
        cubicTo(181f, 106f, 168f, 106f, 168f, 116f)
        close()
    }
    private val windows = Path().apply {
        addRoundRect(154f, 131f, 213f, 173f, 7f, 7f, Path.Direction.CW)
        moveTo(171f, 115f)
        lineTo(222f, 115f)
        quadTo(230f, 115f, 230f, 123f)
        lineTo(230f, 157f)
    }
    private val stroke = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
        strokeWidth = 20f
        color = Color.WHITE
    }
    private val track = Paint(stroke).apply {
        color = 0x68ffffff
        setShadowLayer(14f, 0f, 2f, 0x66000000)
    }
    private val icon = Paint(stroke).apply {
        strokeWidth = 9f
        setShadowLayer(6f, 0f, 1f, 0x99000000.toInt())
    }

    fun draw(surface: Surface, level: Int) {
        val canvas = surface.lockCanvas(null)
        val saved = canvas.save()
        try {
            canvas.drawColor(Color.TRANSPARENT, PorterDuff.Mode.CLEAR)
            // The PICO Android Surface swapchain presents row zero at the bottom.
            canvas.translate(0f, canvas.height.toFloat())
            canvas.scale(canvas.width / 384f, -canvas.height / 288f)
            canvas.drawPath(visor, track)
            when (level) {
                0, 101 -> {
                    canvas.drawPath(visor, stroke)
                    if (level == 101) canvas.drawPath(palm, icon)
                }
                in 1..99 -> {
                    val trim = perimeter.length * level / 200f
                    segment.rewind()
                    perimeter.getSegment(trim, perimeter.length - trim, segment, true)
                    canvas.drawPath(segment, stroke)
                }
                100 -> canvas.drawPath(windows, icon)
                102 -> Unit // Pure passthrough leaves only the dim outline.
                103 -> canvas.drawLine(127f, 87f, 257f, 201f, icon)
            }
        } finally {
            canvas.restoreToCount(saved)
            surface.unlockCanvasAndPost(canvas)
        }
    }
}
