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
internal class PreviewHud(anchor: PreviewAnchor, private val resume: Boolean) {
    private val name = anchor.name.ifBlank { "锚点 " + anchor.id.toString().take(8) }
    private val stations = when (val count = anchor.stations.size) {
        0 -> "未绑定基站"
        else -> "已保存 $count 台基站"
    }

    fun upload(located: Boolean, passthrough: Boolean) {
        val bitmap = Bitmap.createBitmap(896, 152, Bitmap.Config.ARGB_8888)
        try {
            val canvas = Canvas(bitmap)
            val paint = TextPaint(Paint.ANTI_ALIAS_FLAG)
            paint.color = 0xef101621.toInt()
            canvas.drawRoundRect(0f, 0f, 896f, 152f, 32f, 32f, paint)
            val signal = if (located) 0xff71E0CA.toInt() else 0xffffcb80.toInt()
            val state = if (located) "已定位 · $stations" else "定位中 · 请环顾房间"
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
            val exit = if (resume) "恢复串流" else "返回列表"
            canvas.drawText("按返回键或低头看向地面 1.5 秒可$exit", 860f, 113f, paint)
            paint.textAlign = Paint.Align.LEFT
            paint.color = if (passthrough) 0xffa4c9ff.toInt() else 0xffffcb80.toInt()
            canvas.drawText(if (passthrough) "透视预览" else "透视不可用", 34f, 113f, paint)
            GLUtils.texImage2D(GLES30.GL_TEXTURE_2D, 0, bitmap, 0)
        } finally {
            bitmap.recycle()
        }
    }
}
