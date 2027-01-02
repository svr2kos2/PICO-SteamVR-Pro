package moe.svr.psvrp.headset

import android.app.Application
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Bundle
import android.os.PatternMatcher
import androidx.activity.compose.LocalActivity
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.*
import com.pico.spatial.ui.design.PicoTheme
import com.pico.spatial.ui.foundation.dsl.DefaultWindowContainer
import com.pico.spatial.ui.foundation.dsl.launch
import com.pico.spatial.ui.platform.stub.SpatialLaunchActivity
import moe.svr.psvrp.input.InputProtocol
import java.util.UUID

class HeadsetApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        launch {
            DefaultWindowContainer {
                val window = LocalActivity.current as MainActivity
                PicoTheme { Launcher(window) }
            }
        }
    }
}

internal enum class Page(val title: Int) {
    HOME(R.string.app_name), LANGUAGE(R.string.language), MANUAL(R.string.manual), ANCHORS(R.string.spatial_anchors),
    ACCESS(R.string.privacy),
}

class MainActivity : SpatialLaunchActivity() {
    internal var page by mutableStateOf(Page.HOME)
        private set
    internal var active by mutableStateOf(false)
        private set
    internal var accessRevision by mutableIntStateOf(0)
        private set
    private val inputChanges = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            if (intent.action == Intent.ACTION_PACKAGE_REMOVED && intent.getBooleanExtra(Intent.EXTRA_REPLACING, false)) return
            refreshAccess()
        }
    }
    internal var destination by mutableStateOf<String?>(null)
        private set
    internal var failure by mutableStateOf<String?>(null)
    internal var spatialAllowed by mutableStateOf(false)
        private set
    internal var preview by mutableStateOf<PreviewSessions.Session?>(null)
        private set
    internal var exiting by mutableStateOf(false)
        private set
    private var requesting by mutableStateOf<Access?>(null)
    internal val canRequest get() = active && requesting == null
    private val permission = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        val item = requesting
        requesting = null
        if (item != null && !granted && !shouldShowRequestPermissionRationale(item.permission)) {
            getPreferences(MODE_PRIVATE).edit().putBoolean(item.permission, true).apply()
        }
        refreshAccess()
    }
    private val previewChanged: () -> Unit = {
        runOnUiThread {
            preview = anchorPreviews.current
            exiting = preview?.exiting == true
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val savedPage = savedInstanceState?.getString("page")
        page = Page.entries.firstOrNull { it.name == savedPage } ?: Page.HOME
    }

    override fun onSaveInstanceState(outState: Bundle) {
        outState.putString("page", page.name)
        super.onSaveInstanceState(outState)
    }

    internal fun goBack() {
        if (page == Page.ANCHORS) anchorPreviews.current?.let {
            anchorPreviews.exit(it)
            return
        }
        navigate(Page.HOME)
    }

    internal fun navigate(next: Page) {
        if (launcherHandoff.pending(this)) return
        failure = null
        page = next
    }

    override fun onStart() {
        super.onStart()
        // PICO can leave the launcher resumed while the installer finishes in a separate window.
        registerReceiver(inputChanges, IntentFilter().apply {
            addAction(Intent.ACTION_PACKAGE_ADDED)
            addAction(Intent.ACTION_PACKAGE_REMOVED)
            addAction(Intent.ACTION_PACKAGE_REPLACED)
            addAction(Intent.ACTION_PACKAGE_CHANGED)
            addDataScheme("package")
            addDataSchemeSpecificPart(InputProtocol.PACKAGE, PatternMatcher.PATTERN_LITERAL)
        }, RECEIVER_NOT_EXPORTED)
        anchorPreviews.changed = previewChanged
        previewChanged()
    }

    override fun onResume() {
        super.onResume()
        active = true
        refreshAccess()
        resumeLauncher()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus && active && (page == Page.ACCESS || page == Page.ANCHORS)) {
            refreshAccess()
        }
    }

    // On PICO the launcher can stay resumed behind an immersive activity.
    internal fun resumeLauncher(error: String? = null) {
        if (isFinishing || isDestroyed || launcherHandoff.pending(this)) return
        destination = null
        if (error != null) failure = error
    }

    override fun onPause() {
        active = false
        super.onPause()
    }

    override fun onStop() {
        unregisterReceiver(inputChanges)
        if (anchorPreviews.changed === previewChanged) anchorPreviews.changed = null
        super.onStop()
    }

    private fun refreshAccess() {
        accessRevision++
        spatialAllowed = Access.SPACE.granted(this)
    }

    internal fun manage(item: Access) {
        if (!canRequest) return
        failure = null
        if (item.granted(this) || needsSettings(item)) {
            openAccessSettings()
            return
        }
        requesting = item
        try {
            permission.launch(item.permission)
        } catch (_: RuntimeException) {
            requesting = null
            openAccessSettings()
        }
    }

    internal fun needsSettings(item: Access) =
        getPreferences(MODE_PRIVATE).getBoolean(item.permission, false) &&
            !shouldShowRequestPermissionRationale(item.permission)

    internal fun openAnchor(id: UUID) {
        if (!active || page != Page.ANCHORS) return
        spatialAllowed = Access.SPACE.granted(this)
        if (!spatialAllowed) return
        val session = anchorPreviews.reserve(id) ?: return
        try {
            startActivity(Intent(this, StreamActivity::class.java).putExtra("previewAnchor", id.toString()))
        } catch (_: RuntimeException) {
            anchorPreviews.finish(session)
            failure = getString(R.string.anchor_preview_failed)
        }
    }

    internal fun launchStream(ip: String, number: Int) {
        if (!active || destination != null || anchorPreviews.current != null) return
        if (page != Page.HOME && page != Page.MANUAL) return
        try {
            lanAddress(ip, number)
        } catch (_: IllegalArgumentException) {
            failure = getString(R.string.bad_connection)
            return
        }
        // Only an explicit tap on a validated endpoint issues one-session tokens.
        failure = null
        val ticket = launcherHandoff.begin(this)
        destination = getString(R.string.connecting_to, if (number == STREAM_PORT) ip else "$ip:$number")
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
            android.util.Log.e("PSVRP", "Cannot open stream activity", error)
            resumeLauncher(getString(R.string.xr_failed, getString(R.string.retry_app)))
        }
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
