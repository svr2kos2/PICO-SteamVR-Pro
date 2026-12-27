package dev.svr2k.psvrp.headset

import android.app.Activity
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
import java.util.concurrent.CompletableFuture
import kotlin.concurrent.thread

private const val EYE_PERMISSION = "com.picovr.permission.EYE_TRACKING"
private const val REQUEST_EYE = 1

/** Owns one OpenXR session. The launcher never acquires an XR instance. */
@Suppress("unused") // Private methods below are also called from the native OpenXR worker.
class StreamActivity : Activity() {
    private external fun render(predictionMs: Int, probe: Boolean, gaze: Boolean, width: Int, height: Int,
                                renderWidth: Int, renderHeight: Int, inner: Int, outer: Int)
    private val eyeDecision = CompletableFuture<Boolean>()
    private lateinit var connection: Connection
    @Volatile private var client: VideoClient? = null
    @Volatile private var closed = false
    @Volatile private var failure: Exception? = null
    private var target: Surface? = null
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
        thread(name = "PVS OpenXR") {
            try {
                val video = VideoClient(connection) { failure = it }
                client = video
                if (closed) return@thread
                val offer = video.negotiate()
                val layout = requireNotNull(offer.layout)
                val gaze = layout.eyeTracking && !forceCenter && allowEyeTracking(video)
                if (closed) return@thread
                if (layout.eyeTracking && probe && forceCenter) sweep = createFocusSweep()
                Log.i(TAG, "Eye input enabled=$gaze forceCenter=${forceCenter && sweep == null}")
                System.loadLibrary("psvrp_headset")
                deadline = System.nanoTime() + 100_000_000_000L
                render(prediction, probe, gaze, offer.config.width, offer.config.height,
                    layout.renderWidth, layout.renderHeight, layout.inner, layout.outer)
            } catch (_: Stream.HostStopped) {
                Log.i(TAG, "Session cancelled by PC")
            } catch (error: LinkageError) {
                failure = IllegalStateException("无法加载 OpenXR 组件", error)
            } catch (error: Exception) {
                failure = error
            } finally {
                eyeDecision.complete(false)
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

    private fun allowEyeTracking(video: VideoClient): Boolean {
        if (eyePermission()) return true
        runOnUiThread {
            if (closed || isFinishing || eyeDecision.isDone) {
                eyeDecision.complete(false)
            } else {
                try {
                    requestPermissions(arrayOf(EYE_PERMISSION), REQUEST_EYE)
                } catch (_: RuntimeException) {
                    eyeDecision.complete(false)
                }
            }
        }
        return video.awaitPermission(eyeDecision) && eyePermission()
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, results: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, results)
        if (requestCode == REQUEST_EYE) {
            eyeDecision.complete(!closed && permissions.firstOrNull() == EYE_PERMISSION &&
                results.firstOrNull() == PackageManager.PERMISSION_GRANTED)
        }
    }

    private fun openDecoder(surface: Surface) {
        target = surface
        if (!closed) checkNotNull(client).start(surface)
    }

    private fun optics(values: FloatArray) = checkNotNull(client).onOptics(values)
    private fun tracking(ns: Long, sensorNs: Long, values: FloatArray): Boolean =
        checkNotNull(client).onPose(ns, sensorNs, values, sweep)
    private fun decoding90Hz() = client?.decoding90Hz() == true

    private fun latch(ptsUs: Long, meta: FloatArray) {
        val selected = checkNotNull(client).frames.latch(ptsUs)
        selected.publish(meta)
        currentFrame = selected.id
        currentPose = selected.pose.id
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
        client?.close()
        client = null
        target?.release()
        target = null
    }

    override fun onDestroy() {
        closed = true
        eyeDecision.complete(false)
        client?.stop()
        super.onDestroy()
    }
}
