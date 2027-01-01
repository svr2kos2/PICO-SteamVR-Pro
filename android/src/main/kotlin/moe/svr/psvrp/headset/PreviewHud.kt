package moe.svr.psvrp.headset

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Typeface
import android.opengl.GLES30
import android.opengl.GLUtils
import android.text.TextPaint
import android.text.TextUtils

/** Upload only on a change of tracking/room visibility. The XR thread owns the bound texture. */
internal class PreviewHud(private val context: android.content.Context, anchor: PreviewAnchor, private val resume: Boolean) {
    private val name = anchor.name.ifBlank { context.getString(R.string.anchor_label) + " " + anchor.id.toString().take(8) }
    private val stations = when (val count = anchor.stations.size) {
        0 -> context.getString(R.string.stations_none)
        else -> context.getString(R.string.stations_saved, count)
    }

    fun upload(located: Boolean, passthrough: Boolean) {
        val bitmap = Bitmap.createBitmap(896, 152, Bitmap.Config.ARGB_8888)
        try {
            val canvas = Canvas(bitmap)
            val paint = TextPaint(Paint.ANTI_ALIAS_FLAG)
            paint.color = 0xef101621.toInt()
            canvas.drawRoundRect(0f, 0f, 896f, 152f, 32f, 32f, paint)
            val signal = if (located) 0xff71E0CA.toInt() else 0xffffcb80.toInt()
            val state = if (located) context.getString(R.string.located, stations) else context.getString(R.string.locating)
            paint.color = signal
            canvas.drawCircle(44f, 49f, 10f, paint)
            paint.typeface = Typeface.DEFAULT_BOLD
            paint.textSize = 28f
            val available = 860f - 70f - 28f - paint.measureText(state)
            paint.textSize = 34f
            paint.color = 0xfff6f9ff.toInt()
            val title = TextUtils.ellipsize(name, paint, available.coerceAtLeast(0f), TextUtils.TruncateAt.END)
            canvas.drawText(title.toString(), 70f, 60f, paint)
            paint.textSize = 28f
            paint.textAlign = Paint.Align.RIGHT
            paint.color = signal
            canvas.drawText(state, 860f, 59f, paint)
            paint.typeface = Typeface.DEFAULT
            paint.color = 0xffdbe7fb.toInt()
            val exit = context.getString(if (resume) R.string.resume_stream else R.string.back_list)
            val mode = context.getString(if (passthrough) R.string.pass_on else R.string.pass_off)
            val hint = context.getString(R.string.hud_exit, exit)
            paint.textScaleX = minOf(1f, (800f - paint.measureText(mode)) / paint.measureText(hint))
            canvas.drawText(hint, 860f, 113f, paint)
            paint.textScaleX = 1f
            paint.textAlign = Paint.Align.LEFT
            paint.color = if (passthrough) 0xffa4c9ff.toInt() else 0xffffcb80.toInt()
            canvas.drawText(mode, 34f, 113f, paint)
            GLUtils.texImage2D(GLES30.GL_TEXTURE_2D, 0, bitmap, 0)
        } finally {
            bitmap.recycle()
        }
    }
}
