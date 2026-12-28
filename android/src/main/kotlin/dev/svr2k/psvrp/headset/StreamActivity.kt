package dev.svr2k.psvrp.headset

import android.app.Activity
import android.Manifest
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.os.Bundle
import android.util.Log
import android.view.Gravity
import android.view.Surface
import android.view.WindowManager
import android.widget.TextView
import android.widget.Toast
import dev.svr2k.psvrp.headset.protocol.Gaze
import dev.svr2k.psvrp.headset.protocol.Pose
import dev.svr2k.psvrp.headset.protocol.Stream
import java.io.File
import java.util.concurrent.CompletableFuture
import kotlin.concurrent.thread

private const val EYE_PERMISSION = "com.picovr.permission.EYE_TRACKING"
private const val HAND_PERMISSION = "com.picovr.permission.HAND_TRACKING"
private const val REQUEST_EYE = 1
private const val REQUEST_MIC = 2
private const val REQUEST_HAND = 3

/** Owns one OpenXR session. The launcher never acquires an XR instance. */
@Suppress("unused") // Private methods below are also called from the native OpenXR worker.
class StreamActivity : Activity() {
    private external fun render(predictionMs: Int, probe: Boolean, gaze: Boolean, hands: Boolean, width: Int, height: Int,
                                renderWidth: Int, renderHeight: Int, inner: Int, outer: Int, narrowAtlas: Boolean, legend: Boolean,
                                fps: Int, timingPath: String?, comparePairs: Boolean, compareThreshold: Boolean,
                                compareLayers: Int, controls: Boolean)
    private val eyeDecision = CompletableFuture<Boolean>()
    private val handDecision = CompletableFuture<Boolean>()
    private val micDecision = CompletableFuture<Boolean>()
    private lateinit var connection: Connection
    @Volatile private var client: VideoClient? = null
    @Volatile private var closed = false
    @Volatile private var failure: Exception? = null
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
        val allowMic = MicConsent.consume(connection.address.address.hostAddress.orEmpty(),
            connection.address.port, intent.getStringExtra("micConsent")) && !probe && state == null
        val synthetic = if (probe) createMicProbe() else null
        // Install the listener before onResume. All socket I/O stays on the worker.
        val video = VideoClient(connection, synthetic) { failure = it }
        client = video
        thread(name = "PVS OpenXR") {
            try {
                if (closed) return@thread
                val offer = video.negotiate()
                val layout = requireNotNull(offer.layout)
                val gaze = layout.eyeTracking && !forceCenter &&
                    allow(video, EYE_PERMISSION, REQUEST_EYE, eyeDecision)
                val hands = offer.version?.hands == true && !skipHands &&
                    allow(video, HAND_PERMISSION, REQUEST_HAND, handDecision)
                val audio = requireNotNull(offer.audio)
                if (audio.microphone && allowMic &&
                    allow(video, Manifest.permission.RECORD_AUDIO, REQUEST_MIC, micDecision)) {
                    video.audio.permittedSource = audio.source
                }
                if (closed) return@thread
                if (layout.eyeTracking && probe && forceCenter) sweep = createFocusSweep()
                Log.i(TAG, "Eye input enabled=$gaze forceCenter=${forceCenter && sweep == null}")
                Log.i(TAG, "Hand input enabled=$hands")
                System.loadLibrary("psvrp_headset")
                // Only an explicitly armed, one-session debug comparison. No timing
                // collection or profile changes on ordinary launches or reconnect.
                val diagnostic = debug && (layout.narrowAtlas || layout.legend) && offer.config.fps == 90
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
            } catch (_: Stream.HostStopped) {
                Log.i(TAG, "Session cancelled by PC")
            } catch (error: LinkageError) {
                failure = IllegalStateException("无法加载 OpenXR 组件", error)
            } catch (error: Exception) {
                failure = error
            } finally {
                eyeDecision.complete(false)
                handDecision.complete(false)
                micDecision.complete(false)
                closeDecoder()
                val problem = failure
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

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        Log.w(TAG, "A stream is already active")
    }

    private fun eyePermission() = checkSelfPermission(EYE_PERMISSION) == PackageManager.PERMISSION_GRANTED
    private fun handPermission() = checkSelfPermission(HAND_PERMISSION) == PackageManager.PERMISSION_GRANTED

    private fun allow(video: VideoClient, permission: String, code: Int, decision: CompletableFuture<Boolean>): Boolean {
        if (checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED) return true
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
        } else if (requestCode == REQUEST_MIC) {
            micDecision.complete(!closed && permissions.firstOrNull() == Manifest.permission.RECORD_AUDIO &&
                results.firstOrNull() == PackageManager.PERMISSION_GRANTED)
        }
    }

    override fun onResume() {
        super.onResume()
        client?.audio?.setResumed(true)
    }

    override fun onPause() {
        client?.audio?.setResumed(false)
        super.onPause()
    }

    private fun xrFocus(focused: Boolean) {
        client?.audio?.setFocused(focused)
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
        deadline = if (seconds > 0) System.nanoTime() + seconds * 1_000_000_000L else 0L
        Log.i(TAG, "FIRST id=$currentFrame pose=$currentPose renderer=Vulkan")
    }

    private fun stopping(): Boolean {
        if (closed || failure != null || client?.hostStopped == true) return true
        if (deadline == 0L || System.nanoTime() < deadline) return false
        if (currentFrame == 0L) failure = IllegalStateException("等待首帧超时")
        return true
    }

    private fun closeDecoder() {
        try {
            client?.close()
        } finally {
            client = null
            target?.release()
            target = null
            rightTarget?.release()
            rightTarget = null
        }
    }

    override fun onDestroy() {
        closed = true
        eyeDecision.complete(false)
        handDecision.complete(false)
        micDecision.complete(false)
        client?.stop()
        super.onDestroy()
    }
}
