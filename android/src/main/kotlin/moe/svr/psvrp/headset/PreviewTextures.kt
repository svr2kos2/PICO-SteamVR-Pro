package moe.svr.psvrp.headset

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Typeface
import android.opengl.GLES30
import android.opengl.GLUtils
import java.io.FileNotFoundException

/** Called once per object with a bound texture on the preview GL thread. */
internal object PreviewTextures {
    private fun upload(bitmap: Bitmap) {
        try {
            GLUtils.texImage2D(GLES30.GL_TEXTURE_2D, 0, bitmap, 0)
        } finally {
            bitmap.recycle()
        }
    }

    @JvmStatic fun station(context: Context): ByteArray? {
        val mesh = try {
            context.assets.open("preview/station.mesh").use { it.readBytes() }
        } catch (_: FileNotFoundException) {
            return null
        }
        val bitmap = context.assets.open("preview/station.png").use { BitmapFactory.decodeStream(it) }
        upload(requireNotNull(bitmap))
        return mesh
    }

    @JvmStatic fun label(context: Context, index: Int, serial: String) {
        val bitmap = Bitmap.createBitmap(384, 80, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bitmap)
        val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.CENTER }
        val left = if (index == 0) 74f else 2f
        paint.color = 0xff0b1930.toInt()
        canvas.drawRoundRect(left, 2f, 384f - left, 78f, 24f, 24f, paint)
        paint.color = if (index == 0) 0xffffcb70.toInt() else 0xff62e3ff.toInt()
        paint.style = Paint.Style.STROKE
        paint.strokeWidth = 3f
        canvas.drawRoundRect(left, 2f, 384f - left, 78f, 24f, 24f, paint)
        paint.style = Paint.Style.FILL
        if (index == 0) {
            paint.textSize = 43f
            paint.typeface = Typeface.DEFAULT_BOLD
            canvas.drawText(context.getString(R.string.anchor_label), 192f, 55f, paint)
        } else {
            canvas.drawRoundRect(12f, 12f, 84f, 68f, 15f, 15f, paint)
            paint.color = 0xff0b1930.toInt()
            paint.typeface = Typeface.DEFAULT_BOLD
            paint.textSize = if (index < 100) 39f else 33f
            canvas.drawText(index.toString().padStart(2, '0'), 48f, 54f, paint)
            paint.color = 0xfff6faff.toInt()
            paint.typeface = Typeface.create(Typeface.MONOSPACE, Typeface.BOLD)
            paint.textSize = 37f
            canvas.drawText(serial, 231f, 53f, paint)
        }
        upload(bitmap)
    }
}
