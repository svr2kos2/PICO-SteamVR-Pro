package moe.svr.psvrp.headset

import android.graphics.SurfaceTexture
import android.view.Surface
import android.view.TextureView
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runInterruptible

/** The diagnostic alone needs a native video surface. Keep the decoder scoped to its lifetime. */
@Composable
internal fun Sample(window: MainActivity) {
    var texture by remember { mutableStateOf<SurfaceTexture?>(null) }
    var report by remember { mutableStateOf(window.getString(R.string.offline_active)) }
    var rendered by remember { mutableStateOf(false) }
    // TextureView may publish the surface before the first effect runs. Only use the
    // snapshot that keyed this effect so the initial null key cannot start a decoder.
    val target = texture
    val active = window.active
    LaunchedEffect(target, active) {
        if (target == null || !active) return@LaunchedEffect
        rendered = false
        report = window.getString(R.string.offline_active)
        report = try {
            val config = runInterruptible(Dispatchers.IO) {
                val local = Probe.offline { name -> window.assets.open(name).bufferedReader().use { it.readText() } }
                val surface = Surface(target)
                try { renderSample(local, surface) } finally { surface.release() }
                local.config
            }
            rendered = true
            window.getString(R.string.report, window.getString(R.string.local_ok), config.width, config.height)
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: IllegalArgumentException) {
            window.getString(R.string.invalid)
        } catch (_: Exception) {
            window.getString(R.string.no_decoder)
        }
    }
    Label(report, size = 20)
    AndroidView(
        modifier = Modifier.widthIn(max = 512.dp).fillMaxWidth().aspectRatio(3840f / 1776f)
            .alpha(if (rendered) 1f else 0f),
        factory = { context ->
            TextureView(context).apply {
                surfaceTextureListener = object : TextureView.SurfaceTextureListener {
                    override fun onSurfaceTextureAvailable(value: SurfaceTexture, w: Int, h: Int) { texture = value }
                    override fun onSurfaceTextureDestroyed(value: SurfaceTexture): Boolean {
                        texture = null
                        return true
                    }
                    override fun onSurfaceTextureSizeChanged(value: SurfaceTexture, w: Int, h: Int) {}
                    override fun onSurfaceTextureUpdated(value: SurfaceTexture) {}
                }
            }
        },
    )
    Note(stringResource(R.string.expected))
}
