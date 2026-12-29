package dev.svr2k.psvrp.headset

import android.app.Activity
import android.Manifest
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.os.Bundle
import android.os.PowerManager
import android.util.Log
import android.view.Gravity
import android.view.Surface
import android.view.WindowManager
import android.widget.TextView
import android.widget.Toast
import dev.svr2k.psvrp.headset.protocol.Gaze
import dev.svr2k.psvrp.headset.protocol.AnchorReport
import dev.svr2k.psvrp.headset.protocol.VisibleAnchor
import dev.svr2k.psvrp.headset.protocol.Pose
import dev.svr2k.psvrp.headset.protocol.Stream
import dev.svr2k.psvrp.headset.protocol.MicSource
import java.io.File
import java.io.IOException
import java.util.concurrent.CompletableFuture
import kotlin.concurrent.thread

private const val EYE_PERMISSION = "com.picovr.permission.EYE_TRACKING"
private const val HAND_PERMISSION = "com.picovr.permission.HAND_TRACKING"
private const val SPATIAL_PERMISSION = "com.picovr.permission.SPATIAL_DATA"
private const val REQUEST_EYE = 1
private const val REQUEST_MIC = 2
private const val REQUEST_HAND = 3
private const val REQUEST_SPATIAL = 4

/** One foreground activity owns a series of non-overlapping OpenXR sessions. The launcher never acquires an XR instance. */
@Suppress("unused") // Private methods below are also called from the native OpenXR worker.
class StreamActivity : Activity() {
    private external fun render(predictionMs: Int, probe: Boolean, gaze: Boolean, hands: Boolean, width: Int, height: Int,
                                renderWidth: Int, renderHeight: Int, inner: Int, outer: Int, narrowAtlas: Boolean, legend: Boolean,
                                fps: Int, timingPath: String?, comparePairs: Boolean, compareThreshold: Boolean,
                                compareLayers: Int, controls: Boolean)
    private val eyeDecision = CompletableFuture<Boolean>()
    private val handDecision = CompletableFuture<Boolean>()
    private val spatialDecision = CompletableFuture<Boolean>()
    private lateinit var anchorStore: AnchorStore
    private var anchorMode = 0
    private var lastAnchorStatus: String? = null
    private val micDecision = CompletableFuture<Boolean>()
    private lateinit var connection: Connection
    @Volatile private var client: VideoClient? = null
    private var crown: CrownController? = null
    @Volatile private var closed = false
    private val wake = WakeGate()
    private val power by lazy { getSystemService(PowerManager::class.java) }
    private var screenRegistered = false
    @Volatile private var generation = 0L
    private var projected = false
    private var timeout = false
    private var resuming = false
    private val screen = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            wake.display(intent.action == Intent.ACTION_SCREEN_ON)
            updateForeground()
        }
    }
    private var target: Surface? = null
    private var rightTarget: Surface? = null
    private var deadline = 0L
    private var seconds = 0
    private var currentFrame = 0L
    private var currentPose = 0L
    private var sweep: ((Pose) -> Gaze?)? = null

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        setContentView(TextView(this).apply {
            text = getString(R.string.xr_start)
            gravity = Gravity.CENTER
            textSize = 23f
        })
        try {
            connection = Connection(
                intent.getStringExtra("host").orEmpty(),
                intent.getIntExtra("port", STREAM_PORT),
            )
        } catch (_: IllegalArgumentException) {
            Toast.makeText(this, R.string.bad_connection, Toast.LENGTH_LONG).show()
            finish()
            return
        }
        seconds = intent.getIntExtra("seconds", 0).coerceIn(0, 3600)
        val prediction = intent.getIntExtra("predictionMs", 50).coerceIn(0, 100)
        val debug = applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0
        val probe = debug && intent.getBooleanExtra("probe", false)
        val forceCenter = debug && intent.getBooleanExtra("noEyePrompt", false)
        val skipHands = debug && intent.getBooleanExtra("noHandPrompt", false)
        val granted = AnchorConsent.consume(connection.address.address.hostAddress.orEmpty(),
            connection.address.port, intent.getStringExtra("anchorConsent"))
        val anchors = state == null && (granted || (debug && intent.getBooleanExtra("anchors", false)))
        val allowMic = MicConsent.consume(connection.address.address.hostAddress.orEmpty(),
            connection.address.port, intent.getStringExtra("micConsent")) && !probe && state == null
        val allowCrown = CrownConsent.consume(connection.address.address.hostAddress.orEmpty(),
            connection.address.port, intent.getStringExtra("crownConsent")) && !probe && state == null
        if (allowCrown) {
            crown = CrownController(this, { client }, { wake.active() && generation == wake.generation })
            crown?.start()
        }
        val synthetic = if (probe) createMicProbe() else null
        val resumable = !probe && state == null
        if (resumable) {
            registerReceiver(screen, IntentFilter().apply {
                addAction(Intent.ACTION_SCREEN_OFF)
                addAction(Intent.ACTION_SCREEN_ON)
            }, Context.RECEIVER_NOT_EXPORTED)
            screenRegistered = true
            wake.display(power.isInteractive)
        }
        var micSource: MicSource? = null
        thread(name = "PVS OpenXR") {
            var problem: Exception? = null
            try {
                streamUntilExit(synthetic, resumable) attempt@{ video, resumeId ->
                    val offer = video.negotiate(anchors, resumable, resumeId, allowCrown)
                    val layout = requireNotNull(offer.layout)
                    val gaze = layout.eyeTracking && !forceCenter &&
                        allow(video, EYE_PERMISSION, REQUEST_EYE, eyeDecision)
                    val hands = offer.version?.hands == true && !skipHands &&
                        allow(video, HAND_PERMISSION, REQUEST_HAND, handDecision)
                    if (anchors && offer.anchors &&
                        allow(video, SPATIAL_PERMISSION, REQUEST_SPATIAL, spatialDecision)) {
                        try {
                            anchorStore = AnchorStore.open(this) { !closed && anchorAllowed() }
                            video.anchorStore = anchorStore
                            anchorMode = 1
                        } catch (_: Exception) {
                            Log.w(TAG, "Anchor catalog unavailable; continuing without spatial data")
                        }
                    }
                    val audio = requireNotNull(offer.audio)
                    if (audio.microphone && allowMic && (!resuming || audio.source == micSource) &&
                        allow(video, Manifest.permission.RECORD_AUDIO, REQUEST_MIC, micDecision)) {
                        micSource = audio.source
                        video.audio.permittedSource = audio.source
                    }
                    if (closed || isFinishing || (resuming && generation != wake.generation)) return@attempt
                    if (layout.eyeTracking && probe && forceCenter) sweep = createFocusSweep()
                    Log.i(TAG, "Eye input enabled=$gaze forceCenter=${forceCenter && sweep == null}")
                    Log.i(TAG, "Hand input enabled=$hands")
                    System.loadLibrary("psvrp_headset")
                    if (offer.version?.setup == true) video.handshake = checkNotNull(crown).prepare()
                    // Only an explicitly armed, one-session debug comparison. No timing
                    // collection or profile changes on ordinary launches or reconnect.
                    val diagnostic = !resuming && debug && (layout.narrowAtlas || layout.legend) && offer.config.fps == 90
                    val layers = if (diagnostic && !probe) intent.getIntExtra("compareLayers", 0)
                        .takeIf { it in 1..2 } ?: 0 else 0
                    val pairTest = diagnostic && layout.narrowAtlas && layers == 0
                    val threshold = pairTest && intent.getBooleanExtra("comparePairWindow", false)
                    val pairs = pairTest && !threshold && File(filesDir, "xr-pairs.once").delete()
                    val timing = if (diagnostic && (layers != 0 || threshold || pairs || File(filesDir, "xr-timing.once").delete())) {
                        video.enableTiming(filesDir)
                        File(filesDir, "pick.csv").absolutePath
                    } else null
                    deadline = System.nanoTime() + 100_000_000_000L
                    render(prediction, probe, gaze, hands, offer.config.width, offer.config.height,
                        layout.renderWidth, layout.renderHeight, layout.inner, layout.outer, layout.narrowAtlas, layout.legend,
                        offer.config.fps, timing, pairs, threshold, layers, offer.version?.controls == true)
                }
            } catch (_: Stream.HostStopped) {
                Log.i(TAG, "Session cancelled by PC")
            } catch (error: LinkageError) {
                problem = IllegalStateException("无法加载 OpenXR 组件", error)
            } catch (error: Exception) {
                problem = error
            } finally {
                eyeDecision.complete(false)
                handDecision.complete(false)
                spatialDecision.complete(false)
                micDecision.complete(false)
                if (problem != null) Log.e(TAG, "XR session failed", problem)
                runOnUiThread {
                    if (!isDestroyed) {
                        if (problem != null && !closed) {
                            Toast.makeText(this, getString(R.string.xr_failed,
                                problem.message ?: problem.javaClass.simpleName), Toast.LENGTH_LONG).show()
                        }
                        finish()
                    }
                }
            }
        }
    }

    /** Keep the same foreground activity, never reuse old XR, audio or decoder objects. */
    private fun streamUntilExit(synthetic: (() -> ByteArray)?, resumable: Boolean,
                                attempt: (VideoClient, ByteArray?) -> Unit) {
        var session: ByteArray? = null
        var muted = false
        var volume = 1f
        val backoff = longArrayOf(0, 300, 750, 1_500, 3_000, 5_000)
        var retry = 0
        while (!closed && !isFinishing) {
            resuming = session != null
            generation = if (resuming) {
                val ready = wake.awaitForeground(backoff[retry]) ?: return
                if (closed || isFinishing) return
                Log.i(TAG, "Wake reconnect attempt=${retry + 1}")
                ready
            } else wake.generation
            projected = false
            timeout = false
            deadline = 0
            currentFrame = 0
            currentPose = 0
            anchorMode = 0
            lastAnchorStatus = null
            val video = VideoClient(connection, synthetic)
            // Preserve the user's audio choices before any new audio handshake.
            // A new audio object still requires fresh foreground and XR focus.
            video.audio.setMuted(muted)
            video.audio.volume = volume
            client = video
            runOnUiThread { updateForeground() }
            var problem: Exception? = null
            try {
                if (!closed) attempt(video, session)
            } catch (end: Stream.HostStopped) {
                throw end
            } catch (error: Exception) {
                problem = error
            } finally {
                closeDecoder()
            }
            if (closed || isFinishing || video.hostStopped) return
            problem = problem ?: video.failure
            if (timeout && !projected) throw IllegalStateException("等待首帧超时")
            // Pre-projection recovery may have obtained a replacement ID.
            // Never auto-start a fresh PC session or replay the original intent.
            if (projected) {
                session = video.resumeId
                muted = video.audio.muted
                volume = video.audio.volume
            }
            if (resumable && !timeout && session != null) {
                if (!power.isInteractive) wake.display(false)
                if (wake.slept(generation, 500)) {
                    Log.i(TAG, "Stream suspended, waiting for headset wake")
                    retry = 0
                    continue
                }
                if (resuming && !projected && problem is IOException && retry < backoff.lastIndex) {
                    retry++
                    continue
                }
            }
            if (problem != null) throw problem
            return
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        Log.w(TAG, "A stream is already active")
    }

    private fun eyePermission() = checkSelfPermission(EYE_PERMISSION) == PackageManager.PERMISSION_GRANTED
    private fun handPermission() = checkSelfPermission(HAND_PERMISSION) == PackageManager.PERMISSION_GRANTED
    private fun anchorMode() = anchorMode
    private fun anchorAllowed() = checkSelfPermission(SPATIAL_PERMISSION) == PackageManager.PERMISSION_GRANTED
    private fun anchorRequest() = client?.takeAnchorRequest()
    private fun anchorIds() = anchorStore.ids
    private fun anchorSaved(uuid: ByteArray) = anchorStore.updateKey(uuid.anchorId(), add = true)
    private fun anchorRemoved(uuid: ByteArray) = anchorStore.updateKey(uuid.anchorId(), add = false)
    private fun anchorKeyResult() = anchorStore.keyResult()
    private fun anchorReport(state: Int, generation: Int, request: Int, result: Int,
                             ids: ByteArray, poses: FloatArray) {
        // Slot zero is reserved for the most recently persisted UUID.
        val visible = List(poses.size / 7) { i ->
            VisibleAnchor(ids.anchorId(16 * (i + 1)), poses.copyOfRange(7 * i, 7 * i + 7).transform())
        }
        val report = AnchorReport(state, generation, anchorStore.installation, visible, request, result,
            if (result == 2) ids.anchorId() else null)
        val status = "XRA3 state=$state generation=$generation count=${visible.size} request=$request result=$result"
        if (status != lastAnchorStatus) {
            Log.i(TAG, status)
            lastAnchorStatus = status
        }
        client?.onAnchor(report)
    }

    private fun allow(video: VideoClient, permission: String, code: Int, decision: CompletableFuture<Boolean>): Boolean {
        if (checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED) return true
        if (resuming) return false
        runOnUiThread {
            if (closed || isFinishing || decision.isDone) {
                decision.complete(false)
            } else {
                try {
                    requestPermissions(arrayOf(permission), code)
                } catch (_: RuntimeException) {
                    decision.complete(false)
                }
            }
        }
        return video.awaitPermission(decision) && checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, results: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, results)
        if (requestCode == REQUEST_EYE) {
            eyeDecision.complete(!closed && permissions.firstOrNull() == EYE_PERMISSION &&
                results.firstOrNull() == PackageManager.PERMISSION_GRANTED)
        } else if (requestCode == REQUEST_HAND) {
            handDecision.complete(!closed && permissions.firstOrNull() == HAND_PERMISSION &&
                results.firstOrNull() == PackageManager.PERMISSION_GRANTED)
        } else if (requestCode == REQUEST_SPATIAL) {
            spatialDecision.complete(!closed && permissions.firstOrNull() == SPATIAL_PERMISSION &&
                results.firstOrNull() == PackageManager.PERMISSION_GRANTED)
        } else if (requestCode == REQUEST_MIC) {
            micDecision.complete(!closed && permissions.firstOrNull() == Manifest.permission.RECORD_AUDIO &&
                results.firstOrNull() == PackageManager.PERMISSION_GRANTED)
        }
    }

    override fun onResume() {
        super.onResume()
        wake.display(power.isInteractive)
        wake.foreground(true)
        updateForeground()
    }

    override fun onPause() {
        wake.foreground(false)
        updateForeground()
        super.onPause()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        crown?.refresh(blur = !hasFocus)
    }

    private fun updateForeground() {
        client?.audio?.setResumed(wake.active() && generation == wake.generation)
        crown?.refresh()
    }

    private fun xrFocus(focused: Boolean) {
        client?.let {
            it.crownFocused = focused
            runOnUiThread { if (it === client) crown?.refresh(blur = !focused) }
            it.audio.setFocused(focused)
        }
    }

    private fun openDecoder(surface: Surface) {
        target = surface
        if (!closed) checkNotNull(client).start(surface)
    }

    private fun onStereoSurfaces(left: Surface, right: Surface) {
        target?.release()
        rightTarget?.release()
        target = left
        rightTarget = right
        if (!closed) checkNotNull(client).start(left, right)
    }

    private fun nextVideo(): IntArray? = client?.nextVideo()
    private fun nextMix(): FloatArray? = client?.mix?.take()

    private fun supportArmPassthrough() = client?.handshake != null

    private fun passthroughShown(shown: Boolean, armsActive: Boolean, armsUnavailable: Boolean) {
        client?.passthroughShown = PassthroughReport(shown, armsActive, armsUnavailable)
    }

    private fun optics(values: FloatArray, peripheralVrs: Boolean, handsReady: Boolean) =
        checkNotNull(client).onOptics(values, peripheralVrs, handsReady)
    private fun tracking(ns: Long, sensorNs: Long, values: FloatArray, left: Int, right: Int, hands: FloatArray?): Boolean =
        checkNotNull(client).onPose(ns, sensorNs, values, sweep, left, right, hands)
    private fun decoding90Hz() = client?.decoding90Hz() == true
    private fun futureFrame() = client?.hasFutureFrame(currentFrame) == true
    private fun pendingImages() = client?.frames?.pendingCount() ?: 0

    private fun latch(ptsUs: Long, meta: FloatArray): ByteArray? {
        val selected = checkNotNull(client).frames.latch(ptsUs)
        selected.publish(meta)
        currentFrame = selected.id
        currentPose = selected.pose.id
        return selected.mask
    }

    private fun firstFrame() {
        projected = true
        deadline = if (seconds > 0) System.nanoTime() + seconds * 1_000_000_000L else 0L
        Log.i(TAG, "FIRST id=$currentFrame pose=$currentPose renderer=Vulkan")
    }

    private fun stopping(): Boolean {
        if (closed || isFinishing || client?.failure != null || client?.hostStopped == true) return true
        if ((projected || resuming) && wake.generation != generation) return true
        if (deadline == 0L || System.nanoTime() < deadline) return false
        timeout = true
        return true
    }

    private fun closeDecoder() {
        try {
            client?.close()
        } finally {
            client = null
            runOnUiThread { crown?.refresh() }
            target?.release()
            target = null
            rightTarget?.release()
            rightTarget = null
        }
    }

    override fun onDestroy() {
        closed = true
        crown?.stop()
        wake.close()
        if (screenRegistered) unregisterReceiver(screen)
        eyeDecision.complete(false)
        handDecision.complete(false)
        spatialDecision.complete(false)
        micDecision.complete(false)
        client?.stop()
        super.onDestroy()
    }
}
