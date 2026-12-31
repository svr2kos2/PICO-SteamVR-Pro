package moe.svr.psvrp.headset

import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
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

private const val LOCAL_SPATIAL_PERMISSION = "com.picovr.permission.SPATIAL_DATA"
private const val REQUEST_LOCAL_SPATIAL = 1

class MainActivity : Activity() {
    private val worker = Executors.newFixedThreadPool(2)
    private lateinit var offline: Button
    private lateinit var find: Button
    private lateinit var connect: Button
    private lateinit var peers: LinearLayout
    private lateinit var anchorRows: LinearLayout
    private lateinit var anchorStatus: TextView
    private lateinit var allowSpatial: Button
    private lateinit var empty: TextView
    private lateinit var previewPanel: View
    private lateinit var report: TextView
    private lateinit var host: EditText
    private lateinit var port: EditText
    private lateinit var status: TextView
    private lateinit var preview: TextureView
    private var scan: Future<*>? = null
    private var scanId = 0
    private var anchorLoad: Future<*>? = null
    private var anchorLoadId = 0
    private val anchorActions = mutableListOf<(PreviewSessions.Session?) -> Unit>()
    private val previewChanged: () -> Unit = {
        runOnUiThread {
            val session = anchorPreviews.current
            anchorActions.forEach { it(session) }
        }
    }
    private var decoding: Future<*>? = null
    private var previewId = 0
    private var canLaunch = false
    private var resumed = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.main)
        val locales = requireNotNull(getSystemService(android.app.LocaleManager::class.java))
        val tags = listOf("", "zh-Hans", "en", "ja", "ko")
        val names = arrayOf(getString(R.string.automatic), "简体中文", "English", "日本語", "한국어")
        requireViewById<Button>(R.id.language).apply {
            val selected = tags.indexOf(locales.applicationLocales.toLanguageTags()).coerceAtLeast(0)
            text = getString(R.string.language) + " · " + names[selected]
            setOnClickListener {
                android.app.AlertDialog.Builder(this@MainActivity)
                    .setTitle(R.string.language)
                    .setSingleChoiceItems(names, selected) { dialog, index ->
                        dialog.dismiss()
                        if (index != selected) locales.applicationLocales = android.os.LocaleList.forLanguageTags(tags[index])
                    }.show()
            }
        }
        requireViewById<Button>(R.id.privacy).setOnClickListener {
            android.app.AlertDialog.Builder(this)
                .setTitle(R.string.privacy)
                .setMessage(R.string.data_note)
                .setPositiveButton(android.R.string.ok, null)
                .show()
        }
        requireViewById<Button>(R.id.manual_toggle).setOnClickListener {
            val expanding = requireViewById<View>(R.id.manual_fields).visibility != View.VISIBLE
            showManual(expanding)
            if (expanding) {
                host.requestFocus()
                revealManualInput()
            } else it.requestFocus()
        }
        showManual(savedInstanceState?.getBoolean("manual") == true)
        offline = requireViewById(R.id.offline)
        connect = requireViewById(R.id.connect)
        peers = requireViewById(R.id.peers)
        anchorRows = requireViewById(R.id.anchor_rows)
        anchorStatus = requireViewById(R.id.anchor_status)
        allowSpatial = requireViewById(R.id.allow_spatial)
        allowSpatial.setOnClickListener {
            requestPermissions(arrayOf(LOCAL_SPATIAL_PERMISSION), REQUEST_LOCAL_SPATIAL)
        }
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
            val side = maxOf(24 * dp, (view.width - 640 * dp) / 2).roundToInt()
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

    // Peer rows arrive above the form. Keep the active field in view without
    // stealing focus from a newly selected PC or reopening the keyboard.
    private fun revealManualInput() {
        val fields = requireViewById<View>(R.id.manual_fields)
        fields.post {
            if (fields.hasFocus() && fields.isShown) {
                fields.requestRectangleOnScreen(android.graphics.Rect(0, 0, fields.width, fields.height))
            }
        }
    }

    private fun showManual(expanded: Boolean) {
        requireViewById<View>(R.id.manual_fields).visibility = if (expanded) View.VISIBLE else View.GONE
        requireViewById<Button>(R.id.manual_toggle).setText(if (expanded) R.string.hide_manual else R.string.manual)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        outState.putBoolean("manual", requireViewById<View>(R.id.manual_fields).visibility == View.VISIBLE)
        super.onSaveInstanceState(outState)
    }

    override fun onStart() {
        super.onStart()
        anchorPreviews.changed = previewChanged
        previewChanged()
    }

    override fun onResume() {
        super.onResume()
        resumed = true
        resumeLauncher()
    }

    // On PICO the launcher can stay resumed behind an immersive activity.
    // A failed attempt must re-enable it even without another onResume.
    internal fun resumeLauncher() {
        if (!resumed || isFinishing || isDestroyed || launcherHandoff.pending(this)) return
        canLaunch = true
        search(port.text.toString().toIntOrNull()?.takeIf { it in 1..65535 } ?: STREAM_PORT)
        if (anchorPreviews.current == null || anchorActions.isEmpty() || !spatialAllowed()) loadAnchors()
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, results: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, results)
        if (requestCode == REQUEST_LOCAL_SPATIAL && canLaunch) loadAnchors()
    }

    private fun spatialAllowed() = checkSelfPermission(LOCAL_SPATIAL_PERMISSION) == PackageManager.PERMISSION_GRANTED

    private fun clearAnchors() {
        anchorLoadId++
        anchorLoad?.cancel(true)
        anchorLoad = null
        anchorActions.clear()
        anchorRows.removeAllViews()
    }

    private fun loadAnchors() {
        clearAnchors()
        if (!spatialAllowed()) {
            allowSpatial.visibility = View.VISIBLE
            anchorStatus.setText(R.string.anchors_permission)
            return
        }
        allowSpatial.visibility = View.GONE
        anchorStatus.setText(R.string.anchors_loading)
        val token = anchorLoadId
        anchorLoad = worker.submit {
            val rows = try {
                val catalog = AnchorStore.readLocal(this)
                catalog?.profiles?.keys?.map { id ->
                    if (Thread.currentThread().isInterrupted) return@submit
                    id to catalog.previewAnchor(id)
                }.orEmpty()
            } catch (_: Exception) {
                null
            }
            runOnUiThread {
                if (token != anchorLoadId || !canLaunch) return@runOnUiThread
                if (!spatialAllowed()) return@runOnUiThread loadAnchors()
                anchorStatus.setText(when {
                    rows == null -> R.string.anchors_error
                    rows.isEmpty() -> R.string.anchors_empty
                    else -> R.string.anchors_help
                })
                rows?.forEach { (id, anchor) -> showAnchor(id, anchor) }
            }
        }
    }

    private fun showAnchor(id: UUID, anchor: PreviewAnchor?) {
        val row = layoutInflater.inflate(R.layout.anchor_row, anchorRows, false)
        val key = id.toString().let { it.take(8) + "…" + it.takeLast(4) }
        val title = anchor?.name?.ifBlank { getString(R.string.anchor_no_name) } ?: getString(R.string.anchor_invalid)
        row.requireViewById<TextView>(R.id.anchor_name).text = title
        row.requireViewById<TextView>(R.id.anchor_detail).text = when {
            anchor == null -> key
            anchor.stations.isEmpty() -> getString(R.string.anchor_no_stations, key)
            else -> getString(R.string.anchor_with_stations, key, anchor.stations.size)
        }
        val button = row.requireViewById<Button>(R.id.preview_anchor)
        val update: (PreviewSessions.Session?) -> Unit = { session ->
            button.setText(if (session == null) R.string.preview_anchor else R.string.exit_anchor_preview)
            button.contentDescription = if (session == null) getString(R.string.preview_anchor_named, title, key)
                else getString(R.string.exit_anchor_preview)
            button.isEnabled = if (session == null) anchor != null else !session.exiting
            button.alpha = if (button.isEnabled) 1f else .45f
            button.setOnClickListener {
                if (session != null) anchorPreviews.exit(session)
                else if (anchor != null) openAnchor(id)
            }
        }
        anchorActions.add(update)
        update(anchorPreviews.current)
        anchorRows.addView(row)
    }

    private fun openAnchor(id: UUID) {
        if (!canLaunch) return
        if (!spatialAllowed()) return loadAnchors()
        val session = anchorPreviews.reserve(id) ?: return
        closePreview()
        try {
            startActivity(Intent(this, StreamActivity::class.java).putExtra("previewAnchor", id.toString()))
        } catch (_: RuntimeException) {
            anchorPreviews.finish(session)
            anchorStatus.setText(R.string.anchor_preview_failed)
        }
    }

    private fun readPort(): Int? {
        val number = port.text.toString().toIntOrNull()
        if (number != null && number in 1..65535) return number
        showManual(true)
        port.requestFocus()
        port.error = getString(R.string.bad_address)
        return null
    }

    private fun launchStream(ip: String, number: Int) {
        if (!canLaunch || anchorPreviews.current != null) return
        try {
            lanAddress(ip, number)
        } catch (_: IllegalArgumentException) {
            showManual(true)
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
        val ticket = launcherHandoff.begin(this)
        val stream = Intent(this, StreamActivity::class.java)
            .putExtra(LAUNCHER_TICKET, ticket)
            .putExtra("host", ip).putExtra("port", number)
            .putExtra("faceConsent", FaceConsent.grant(ip, number))
            .putExtra("anchorConsent", AnchorConsent.grant(ip, number))
            .putExtra("crownConsent", CrownConsent.grant(ip, number))
            .putExtra("micConsent", MicConsent.grant(ip, number))
        try {
            startActivity(stream)
        } catch (error: RuntimeException) {
            launcherHandoff.take(ticket)
            resumeLauncher()
            android.util.Log.e("PSVRP", "Cannot open stream activity", error)
            status.text = getString(R.string.xr_failed, getString(R.string.retry_app))
        }
    }

    private fun cancelSearch() {
        scanId++
        scan?.cancel(true)
        scan = null
    }

    private fun search(number: Int) {
        if (!canLaunch || scan != null) return
        val token = ++scanId
        // Disabling the focused refresh button sends D-pad focus to the top.
        find.isClickable = false
        find.alpha = .55f
        status.setText(R.string.searching)
        if (peers.hasFocus()) find.requestFocus()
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
                find.isClickable = true
                find.alpha = 1f
                revealManualInput()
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
        revealManualInput()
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
        resumed = false
        canLaunch = false
        cancelSearch()
        closePreview()
        super.onPause()
    }

    override fun onStop() {
        if (anchorPreviews.changed === previewChanged) anchorPreviews.changed = null
        clearAnchors()
        super.onStop()
    }

    override fun onDestroy() {
        worker.shutdownNow()
        super.onDestroy()
    }
}

internal val MicConsent = SessionConsent()
internal val FaceConsent = SessionConsent()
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
