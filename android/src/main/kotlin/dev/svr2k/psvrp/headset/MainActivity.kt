package dev.svr2k.psvrp.headset

import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.os.Bundle
import android.view.Surface
import android.view.TextureView
import android.view.View
import android.view.WindowInsets
import android.widget.Button
import android.widget.CheckBox
import android.widget.EditText
import android.widget.TextView
import java.net.DatagramSocket
import java.util.UUID
import java.util.concurrent.Executors
import java.util.concurrent.Future
import kotlin.math.roundToInt

class MainActivity : Activity() {
    private val worker = Executors.newSingleThreadExecutor()
    private lateinit var offline: Button
    private lateinit var find: Button
    private lateinit var connect: Button
    private lateinit var microphone: CheckBox
    private lateinit var host: EditText
    private lateinit var port: EditText
    private lateinit var status: TextView
    private lateinit var preview: TextureView
    private var pending: Future<*>? = null
    private var generation = 0

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.main)
        offline = requireViewById(R.id.offline)
        connect = requireViewById(R.id.connect)
        microphone = requireViewById(R.id.microphone)
        find = requireViewById(R.id.discover)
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
        offline.setOnClickListener { localPreview() }
        find.setOnClickListener { search() }
        connect.setOnClickListener {
            if (pending != null) cancel() else launchStream()
        }
    }

    private fun launchStream() {
        val ip = host.text.toString().trim()
        val number = port.text.toString().toIntOrNull() ?: 0
        try {
            Connection(ip, number)
        } catch (_: IllegalArgumentException) {
            status.setText(R.string.bad_connection)
            return
        }
        val launch = Intent(this, StreamActivity::class.java)
            .putExtra("host", ip).putExtra("port", number)
        if (microphone.isChecked) {
            launch.putExtra("micConsent", MicConsent.grant(ip, number))
            microphone.isChecked = false
        }
        startActivity(launch)
    }

    private fun busy(active: Boolean) {
        for (view in listOf(host, port, find, offline, microphone)) view.isEnabled = !active
        connect.setText(if (active) R.string.cancel else R.string.connect)
    }

    private fun search() {
        val number = port.text.toString().toIntOrNull() ?: 0
        if (number !in 1..65535) {
            status.setText(R.string.bad_address)
            return
        }
        val token = ++generation
        busy(true)
        status.setText(R.string.searching)
        pending = worker.submit {
            val peers = runCatching { DatagramSocket().use { discover(it, number) } }.getOrDefault(emptyList())
            runOnUiThread {
                if (token != generation) return@runOnUiThread
                pending = null
                busy(false)
                status.setText(if (peers.isEmpty()) R.string.no_pc else R.string.ready)
                if (peers.size == 1) host.setText(peers.single())
                if (peers.size > 1) {
                    AlertDialog.Builder(this).setTitle(R.string.choose_pc)
                        .setItems(peers.toTypedArray()) { _, i -> host.setText(peers[i]) }.show()
                }
            }
        }
    }

    private fun localPreview() {
        val token = ++generation
        busy(true)
        preview.alpha = 0f
        status.setText(R.string.offline_active)
        val texture = preview.surfaceTexture
        pending = worker.submit {
            var rendered = false
            val message = try {
                val local = Probe.offline { name -> assets.open(name).bufferedReader().use { it.readText() } }
                if (Thread.currentThread().isInterrupted) return@submit
                val surface = Surface(checkNotNull(texture))
                try {
                    renderSample(local, surface)
                    rendered = true
                } finally {
                    surface.release()
                }
                getString(R.string.report, getString(R.string.local_ok), local.config.width,
                    local.config.height, local.frame.video.size)
            } catch (_: IllegalArgumentException) {
                getString(R.string.invalid)
            } catch (_: Exception) {
                getString(R.string.no_decoder)
            }
            runOnUiThread {
                if (token != generation) return@runOnUiThread
                pending = null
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
        busy(false)
        status.setText(R.string.ready)
        preview.alpha = 0f
    }

    override fun onStop() {
        microphone.isChecked = false
        cancel()
        super.onStop()
    }

    override fun onDestroy() {
        worker.shutdownNow()
        super.onDestroy()
    }
}

/** A direct launch or a restored intent cannot reuse the previous session's permission. */
internal object MicConsent {
    private var pending: Triple<String, Int, String>? = null

    @Synchronized fun grant(ip: String, port: Int): String = UUID.randomUUID().toString().also {
        pending = Triple(ip, port, it)
    }

    @Synchronized fun consume(ip: String, port: Int, id: String?): Boolean {
        val previous = pending
        pending = null
        return id != null && previous == Triple(ip, port, id)
    }
}
