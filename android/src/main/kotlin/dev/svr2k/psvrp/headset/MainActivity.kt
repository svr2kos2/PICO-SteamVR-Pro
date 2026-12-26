package dev.svr2k.psvrp.headset

import android.app.Activity
import android.os.Bundle
import android.view.Surface
import android.view.TextureView
import android.view.View
import android.view.WindowInsets
import android.widget.Button
import android.widget.EditText
import android.widget.TextView
import java.io.IOException
import java.net.InetSocketAddress
import java.net.Socket
import java.net.SocketTimeoutException
import java.util.concurrent.Executors
import java.util.concurrent.Future
import kotlin.math.roundToInt

class MainActivity : Activity() {
    private val worker = Executors.newSingleThreadExecutor()
    private lateinit var offline: Button
    private lateinit var connect: Button
    private lateinit var host: EditText
    private lateinit var port: EditText
    private lateinit var status: TextView
    private lateinit var preview: TextureView
    private var pending: Future<*>? = null
    private var connection: Socket? = null
    private var generation = 0

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.main)
        offline = requireViewById(R.id.offline)
        connect = requireViewById(R.id.connect)
        host = requireViewById(R.id.host)
        port = requireViewById(R.id.port)
        status = requireViewById(R.id.status)
        preview = requireViewById(R.id.preview)
        requireViewById<View>(R.id.page).setOnApplyWindowInsetsListener { view, insets ->
            val safe = insets.getInsets(WindowInsets.Type.systemBars() or
                WindowInsets.Type.displayCutout() or WindowInsets.Type.ime())
            view.setPadding(safe.left, safe.top, safe.right, safe.bottom)
            insets
        }
        val dp = resources.displayMetrics.density
        requireViewById<View>(R.id.body).addOnLayoutChangeListener { view, _, _, _, _, _, _, _, _ ->
            val side = maxOf(24 * dp, (view.width - 560 * dp) / 2).roundToInt()
            if (view.paddingLeft != side) view.setPadding(side, view.paddingTop, side, view.paddingBottom)
        }
        preview.addOnLayoutChangeListener { view, _, _, _, _, _, _, _, _ ->
            val targetHeight = (view.width * 1776f / 3840f).roundToInt()
            if (view.height != targetHeight) view.layoutParams = view.layoutParams.apply { height = targetHeight }
        }
        offline.setOnClickListener { start(null) }
        connect.setOnClickListener {
            if (pending != null) {
                cancel()
                return@setOnClickListener
            }
            val address = try {
                Probe.address(host.text.toString().trim(), port.text.toString().toInt())
            } catch (_: IllegalArgumentException) {
                status.setText(R.string.bad_address)
                return@setOnClickListener
            }
            start(address)
        }
    }

    private fun busy(active: Boolean) {
        host.isEnabled = !active
        port.isEnabled = !active
        offline.isEnabled = !active
        offline.alpha = if (active) .55f else 1f
        connect.setText(if (active) R.string.cancel else R.string.connect)
    }

    private fun start(address: InetSocketAddress?) {
        val token = ++generation
        busy(true)
        preview.alpha = 0f
        status.setText(if (address == null) R.string.offline_active else R.string.connecting)
        val socket = address?.let { Socket() }
        connection = socket
        val texture = preview.surfaceTexture
        pending = worker.submit {
            var rendered = false
            val message = try {
                val local = Probe.offline { name -> assets.open(name).bufferedReader().use { it.readText() } }
                val result = if (address != null && socket != null) {
                    val remote = socket.use { Probe.connect(it, address) }
                    // The test transport has no pairing. Only decode the known reference frame.
                    require(remote.config == local.config && remote.frame.video.contentEquals(local.frame.video)
                        && remote.frame.auxiliary.contentEquals(local.frame.auxiliary))
                    remote
                } else local
                if (Thread.currentThread().isInterrupted) return@submit
                try {
                    val surface = Surface(checkNotNull(texture))
                    try {
                        renderSample(result, surface)
                        rendered = true
                    } finally {
                        surface.release()
                    }
                    val label = if (address == null) R.string.local_ok else R.string.remote_ok
                    getString(R.string.report, getString(label), result.config.width,
                        result.config.height, result.frame.video.size)
                } catch (_: Exception) {
                    getString(R.string.no_decoder)
                }
            } catch (_: SecurityException) {
                getString(R.string.network_error)
            } catch (_: SocketTimeoutException) {
                getString(R.string.timeout)
            } catch (_: IOException) {
                getString(if (address == null) R.string.invalid else R.string.network_error)
            } catch (_: IllegalArgumentException) {
                getString(R.string.invalid)
            } finally {
                socket?.close()
            }
            runOnUiThread {
                if (token != generation) return@runOnUiThread
                pending = null
                connection = null
                busy(false)
                preview.alpha = if (rendered) 1f else 0f
                status.text = message
            }
        }
    }

    private fun cancel() {
        generation++
        pending?.cancel(true)
        pending = null
        connection?.close()
        connection = null
        busy(false)
        status.setText(R.string.ready)
        preview.alpha = 0f
    }

    override fun onStop() {
        cancel()
        super.onStop()
    }

    override fun onDestroy() {
        worker.shutdownNow()
        super.onDestroy()
    }
}
