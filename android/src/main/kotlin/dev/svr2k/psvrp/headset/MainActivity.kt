package dev.svr2k.psvrp.headset

import android.app.Activity
import android.content.Intent
import android.graphics.SurfaceTexture
import android.os.Bundle
import android.view.Surface
import android.view.TextureView
import android.view.View
import android.view.WindowInsets
import android.widget.Button
import android.widget.LinearLayout
import android.view.inputmethod.EditorInfo
import android.widget.EditText
import android.widget.TextView
import java.net.DatagramSocket
import java.util.UUID
import java.util.concurrent.Executors
import java.util.concurrent.Future
import kotlin.math.roundToInt

class MainActivity : Activity() {
    private val worker = Executors.newFixedThreadPool(2)
    private lateinit var offline: Button
    private lateinit var find: Button
    private lateinit var connect: Button
    private lateinit var peers: LinearLayout
    private lateinit var empty: TextView
    private lateinit var previewPanel: View
    private lateinit var report: TextView
    private lateinit var host: EditText
    private lateinit var port: EditText
    private lateinit var status: TextView
    private lateinit var preview: TextureView
    private var scan: Future<*>? = null
    private var scanId = 0
    private var decoding: Future<*>? = null
    private var previewId = 0
    private var canLaunch = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.main)
        offline = requireViewById(R.id.offline)
        connect = requireViewById(R.id.connect)
        peers = requireViewById(R.id.peers)
        empty = requireViewById(R.id.empty)
        previewPanel = requireViewById(R.id.preview_panel)
        report = requireViewById(R.id.preview_report)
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
        preview.surfaceTextureListener = object : TextureView.SurfaceTextureListener {
            override fun onSurfaceTextureAvailable(texture: SurfaceTexture, width: Int, height: Int) {
                if (previewPanel.visibility == View.VISIBLE) localPreview(texture)
            }
            override fun onSurfaceTextureDestroyed(texture: SurfaceTexture): Boolean {
                cancelPreview()
                return true
            }
            override fun onSurfaceTextureSizeChanged(texture: SurfaceTexture, width: Int, height: Int) {}
            override fun onSurfaceTextureUpdated(texture: SurfaceTexture) {}
        }
        offline.setOnClickListener {
            if (previewPanel.visibility == View.VISIBLE) closePreview() else {
                offline.setText(R.string.close_preview)
                report.setText(R.string.offline_active)
                previewPanel.visibility = View.VISIBLE
                preview.surfaceTexture?.let { localPreview(it) }
                previewPanel.post { previewPanel.requestRectangleOnScreen(
                    android.graphics.Rect(0, 0, previewPanel.width, previewPanel.height)) }
            }
        }
        find.setOnClickListener { readPort()?.let { search(it) } }
        connect.setOnClickListener {
            readPort()?.let { launchStream(host.text.toString().trim(), it) }
        }
        port.setOnEditorActionListener { _, action, _ ->
            action == EditorInfo.IME_ACTION_DONE && connect.performClick()
        }
    }

    override fun onResume() {
        super.onResume()
        canLaunch = true
        search(port.text.toString().toIntOrNull()?.takeIf { it in 1..65535 } ?: STREAM_PORT)
    }

    private fun readPort(): Int? {
        val number = port.text.toString().toIntOrNull()
        if (number != null && number in 1..65535) return number
        port.requestFocus()
        port.error = getString(R.string.bad_address)
        return null
    }

    private fun launchStream(ip: String, number: Int) {
        if (!canLaunch) return
        try {
            lanAddress(ip, number)
        } catch (_: IllegalArgumentException) {
            host.requestFocus()
            host.error = getString(R.string.bad_connection)
            return
        }
        // Only an explicit tap on a validated endpoint issues one-session tokens.
        // Ignore subsequent taps until returning from the streaming activity.
        canLaunch = false
        cancelSearch()
        closePreview()
        status.setText(R.string.xr_start)
        startActivity(Intent(this, StreamActivity::class.java)
            .putExtra("host", ip).putExtra("port", number)
            .putExtra("anchorConsent", AnchorConsent.grant(ip, number))
            .putExtra("crownConsent", CrownConsent.grant(ip, number))
            .putExtra("micConsent", MicConsent.grant(ip, number)))
    }

    private fun cancelSearch() {
        scanId++
        scan?.cancel(true)
        scan = null
    }

    private fun search(number: Int) {
        if (!canLaunch || scan != null) return
        val token = ++scanId
        find.isEnabled = false
        find.alpha = .55f
        status.setText(R.string.searching)
        peers.removeAllViews()
        empty.setText(R.string.waiting)
        empty.visibility = View.VISIBLE
        scan = worker.submit {
            val result = runCatching {
                DatagramSocket().use { socket ->
                    discover(socket, number) { ip ->
                        runOnUiThread {
                            if (token == scanId) showPeer(ip, number, token)
                        }
                    }
                }
            }
            runOnUiThread {
                if (token != scanId) return@runOnUiThread
                scan = null
                find.isEnabled = true
                find.alpha = 1f
                if (peers.childCount == 0) {
                    status.setText(R.string.no_pc)
                    empty.setText(if (result.isFailure) R.string.off_network else R.string.no_pc_help)
                } else {
                    status.text = getString(R.string.found, peers.childCount)
                }
            }
        }
    }

    private fun showPeer(ip: String, number: Int, token: Int) {
        empty.visibility = View.GONE
        val row = layoutInflater.inflate(R.layout.computer, peers, false)
        val address = if (number == STREAM_PORT) ip else "$ip:$number"
        row.requireViewById<TextView>(R.id.address).text = address
        row.contentDescription = getString(R.string.connect_to, address)
        row.setOnClickListener {
            if (token == scanId) launchStream(ip, number)
        }
        peers.addView(row)
    }

    private fun localPreview(texture: SurfaceTexture) {
        if (decoding != null) return
        val token = ++previewId
        preview.alpha = 0f
        decoding = worker.submit {
            var rendered = false
            val message = try {
                val local = Probe.offline { name -> assets.open(name).bufferedReader().use { it.readText() } }
                if (Thread.currentThread().isInterrupted) return@submit
                val surface = Surface(texture)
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
                if (token != previewId) return@runOnUiThread
                decoding = null
                preview.alpha = if (rendered) 1f else 0f
                report.text = message
            }
        }
    }

    private fun cancelPreview() {
        previewId++
        decoding?.cancel(true)
        decoding = null
        preview.alpha = 0f
    }

    private fun closePreview() {
        cancelPreview()
        previewPanel.visibility = View.GONE
        offline.setText(R.string.offline)
    }

    override fun onPause() {
        canLaunch = false
        cancelSearch()
        closePreview()
        super.onPause()
    }

    override fun onDestroy() {
        worker.shutdownNow()
        super.onDestroy()
    }
}

internal val MicConsent = SessionConsent()
internal val AnchorConsent = SessionConsent()
internal val CrownConsent = SessionConsent()

/** A direct launch or a restored intent cannot reuse the previous session's permission. */
internal class SessionConsent {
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
