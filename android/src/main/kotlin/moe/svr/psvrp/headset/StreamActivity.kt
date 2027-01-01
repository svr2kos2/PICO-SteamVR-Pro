package moe.svr.psvrp.headset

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
import android.view.KeyEvent
import android.view.Surface
import android.view.View
import android.view.WindowManager
import android.widget.TextView
import android.widget.Toast
import moe.svr.psvrp.headset.protocol.Gaze
import moe.svr.psvrp.headset.protocol.Face
import moe.svr.psvrp.headset.protocol.AnchorReport
import moe.svr.psvrp.headset.protocol.VisibleAnchor
import moe.svr.psvrp.headset.protocol.Pose
import moe.svr.psvrp.headset.protocol.Stream
import moe.svr.psvrp.headset.protocol.MicSource
import java.io.File
import java.io.IOException
import java.nio.ByteBuffer
import java.util.UUID
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

private const val EYE_PERMISSION = "com.picovr.permission.EYE_TRACKING"
private const val HAND_PERMISSION = "com.picovr.permission.HAND_TRACKING"
private const val FACE_PERMISSION = "com.picovr.permission.FACE_TRACKING"
private const val SPATIAL_PERMISSION = "com.picovr.permission.SPATIAL_DATA"
private const val REQUEST_EYE = 1
private const val REQUEST_MIC = 2
private const val REQUEST_HAND = 3
private const val REQUEST_SPATIAL = 4
private const val REQUEST_FACE = 5

private class SessionProblem(val reason: Int) : IllegalStateException("Headset error $reason")

/** One foreground activity owns a series of non-overlapping OpenXR sessions. The launcher never acquires an XR instance. */
@Suppress("unused") // Private methods below are also called from the native OpenXR worker.
class StreamActivity : Activity() {
    private external fun render(predictionMs: Int, probe: Boolean, gaze: Boolean, hands: Boolean, width: Int, height: Int,
                                renderWidth: Int, renderHeight: Int, inner: Int, outer: Int, narrowAtlas: Boolean, legend: Boolean, tenBit: Boolean,
                                fps: Int, timingPath: String?, comparePairs: Boolean, compareThreshold: Boolean,
                                compareLayers: Int, controls: Boolean, face: Boolean)
    private external fun renderAnchor(id: ByteArray, stations: FloatArray, serials: Array<String>)
    @Volatile private var previewSession: PreviewSessions.Session? = null
    @Volatile private var previewHud: PreviewHud? = null
    @Volatile private var hidden = false
    private val eyeDecision = CompletableFuture<Boolean>()
    private val handDecision = CompletableFuture<Boolean>()
    private val spatial = AnchorPermission { requestPermissions(arrayOf(SPATIAL_PERMISSION), REQUEST_SPATIAL) }
    private var anchorMode = 0
    private var lastAnchorStatus: String? = null
    private val micDecision = CompletableFuture<Boolean>()
    private val faceDecision = CompletableFuture<Boolean>()
    private lateinit var connection: Connection
    @Volatile private var client: VideoClient? = null
    private var crown: CrownController? = null
    @Volatile private var closed = false
    private val wake = WakeGate()
    private val power by lazy { getSystemService(PowerManager::class.java) }
    private var screenRegistered = false
    @Volatile private var generation = 0L
    private var projected = false
    // UI thread only. Keep this across wake reconnects and anchor previews.
    private var launcherTicket: String? = null
    private var launcherClosed = false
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
        setContentView(R.layout.startup)
        val progress = requireViewById<TextView>(R.id.progress_text)
        progress.setText(if (intent.hasExtra("previewAnchor")) R.string.anchor_preview_start else R.string.xr_start)
        intent.getStringExtra("previewAnchor")?.let { id ->
            requireViewById<View>(R.id.progress_bar).visibility = View.GONE
            // A local preview never constructs a network connection or consumes stream consent.
            val target = runCatching { UUID.fromString(id) }.getOrNull()
            if (target == null || state != null) {
                target?.let(anchorPreviews::reject)
                finish()
                return
            }
            val session = anchorPreviews.enter(target, wake::close)
            if (session == null) {
                finish()
                return
            }
            thread(name = "PVS anchor preview") {
                try {
                    if (wake.awaitForeground(0) != null) preview(session, resume = false)
                } finally {
                    runOnUiThread {
                        if (!isDestroyed) finish()
                        anchorPreviews.finish(session)
                    }
                }
            }
            return
        }
        launcherTicket = intent.getStringExtra(LAUNCHER_TICKET)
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
        val allowFace = FaceConsent.consume(connection.address.address.hostAddress.orEmpty(),
            connection.address.port, intent.getStringExtra("faceConsent")) && !probe && state == null
        val allowCrown = CrownConsent.consume(connection.address.address.hostAddress.orEmpty(),
            connection.address.port, intent.getStringExtra("crownConsent")) && !probe && state == null
        if (allowCrown) {
            crown = CrownController(this, { client }, { wake.active() && generation == wake.generation })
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
                    if (resuming) runOnUiThread {
                        progress.setText(R.string.reconnecting)
                        requireViewById<View>(R.id.progress_bar).visibility = View.VISIBLE
                    }
                    val offer = video.negotiate(anchors, resumable, resumeId, allowCrown,
                        liveAnchors = granted, face = allowFace)
                    runOnUiThread { progress.setText(R.string.starting_video) }
                    val layout = requireNotNull(offer.layout)
                    val gaze = layout.eyeTracking && !forceCenter &&
                        allow(video, EYE_PERMISSION, REQUEST_EYE, eyeDecision)
                    val hands = offer.version?.hands == true && !skipHands &&
                        allow(video, HAND_PERMISSION, REQUEST_HAND, handDecision)
                    if (anchors && offer.switchableAnchors) {
                        // Instance extensions must be selected before the first frame.
                        // Permission, storage and the XR provider can wait until requested.
                        anchorMode = 1
                        video.onAnchorsNeeded = LiveAnchorAccess(
                            ui = mainExecutor,
                            wanted = { !closed && !isFinishing && client === video && video.wantsAnchors &&
                                video.anchorStore == null },
                            allowed = ::anchorAllowed,
                            permission = spatial,
                            open = { openAnchors(video) },
                            attach = { video.anchorStore = it },
                            failed = { Log.w(TAG, "Anchor catalog unavailable; continuing without spatial data") },
                        )
                    } else if (anchors && offer.anchors &&
                        allow(video, SPATIAL_PERMISSION, REQUEST_SPATIAL, spatial.decision)) {
                        try {
                            video.anchorStore = openAnchors(video).get(5, TimeUnit.SECONDS)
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
                    // BD requires the OS recording permission even in DEFAULT mode.
                    // No microphone source is authorized by this branch.
                    val face = allowFace && offer.version?.face == true
                    if (face && allow(video, FACE_PERMISSION, REQUEST_FACE, faceDecision))
                        allow(video, Manifest.permission.RECORD_AUDIO, REQUEST_MIC, micDecision)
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
                    runOnUiThread { progress.setText(R.string.waiting_video) }
                    render(prediction, probe, gaze, hands, offer.config.width, offer.config.height,
                        layout.renderWidth, layout.renderHeight, layout.inner, layout.outer, layout.narrowAtlas, layout.legend, layout.codec.tenBit,
                        offer.config.fps, timing, pairs, threshold, layers, offer.version?.controls == true, face)
                }
            } catch (_: Stream.HostStopped) {
                Log.i(TAG, "Session cancelled by PC")
            } catch (error: LinkageError) {
                problem = IllegalStateException(getString(R.string.xr_missing), error)
            } catch (error: Exception) {
                problem = error
            } finally {
                eyeDecision.complete(false)
                handDecision.complete(false)
                spatial.decision.complete(false)
                micDecision.complete(false)
                faceDecision.complete(false)
                if (problem != null) Log.e(TAG, "XR session failed", problem)
                runOnUiThread {
                    if (!isDestroyed) {
                        val message = problem?.takeUnless { closed }?.let {
                            val endpoint = connection.address.let { addr -> "${addr.hostString}:${addr.port}" }
                            when (it) {
                                is java.net.ConnectException -> getString(R.string.connection_refused, endpoint)
                                is java.net.SocketTimeoutException, is java.net.NoRouteToHostException ->
                                    getString(R.string.no_response, endpoint)
                                is SettingsChanged -> getString(R.string.changed)
                                is SessionProblem -> getString(it.reason)
                                is IOException -> getString(R.string.no_response, endpoint)
                                else -> getString(R.string.xr_failed,
                                    getString(if (it.cause is LinkageError) R.string.xr_missing else R.string.retry_app))
                            }
                        }
                        if (!releaseLauncher(message) && message != null) {
                            Toast.makeText(this, message, Toast.LENGTH_LONG).show()
                        }
                        if (launcherClosed && !closed && !isFinishing && wake.active()) {
                            // Only return after the entire stream ends in the foreground.
                            // Never reopen the page during sleep, retry or a preview.
                            try {
                                startActivity(Intent.makeMainActivity(
                                    android.content.ComponentName(this, MainActivity::class.java)
                                ).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                            } catch (error: RuntimeException) {
                                Log.w(TAG, "Cannot return to launcher", error)
                            }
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
                video.preview.get()?.let(anchorPreviews::reject)
                throw end
            } catch (error: Exception) {
                problem = error
            } finally {
                closeDecoder()
            }
            problem = problem ?: video.failure
            val target = video.preview.get()
            if (target != null && (closed || isFinishing || video.hostStopped || problem != null ||
                    timeout || !resumable || video.resumeId == null)) anchorPreviews.reject(target)
            if (closed || isFinishing || video.hostStopped) return
            if (timeout && !projected) throw SessionProblem(R.string.timeout)
            // Pre-projection recovery may have obtained a replacement ID.
            // Never auto-start a fresh PC session or replay the original intent.
            if (projected || target != null) {
                session = video.resumeId
                muted = video.audio.muted
                volume = video.audio.volume
            }
            if (resumable && !timeout && session != null) {
                if (!power.isInteractive) wake.display(false)
                if (target != null && problem == null) {
                    // The decoder, network and old XR instance must all be gone
                    // before switching graphics bindings. Resume only via RSM1.
                    anchorPreviews.enter(target)?.let { request ->
                        try {
                            if (!hidden && wake.generation == generation && power.isInteractive)
                                preview(request, resume = true)
                        } finally {
                            anchorPreviews.finish(request)
                        }
                    }
                    retry = 0
                    continue
                }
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
        val id = intent.getStringExtra("previewAnchor")?.let { runCatching { UUID.fromString(it) }.getOrNull() }
        if (id != null) {
            val video = client
            if (video?.resumeId != null && anchorAllowed() && video.preview.compareAndSet(null, id) &&
                client === video) return
            anchorPreviews.reject(id)
            return
        }
        launcherHandoff.take(intent.getStringExtra(LAUNCHER_TICKET))?.resumeLauncher(getString(R.string.busy_stream))
        Log.w(TAG, "A stream is already active")
    }

    private fun preview(session: PreviewSessions.Session, resume: Boolean) {
        val id = session.id
        try {
            if (session.exiting) return
            if (!anchorAllowed()) throw SessionProblem(R.string.spatial_required)
            val anchor = AnchorStore.readLocal(this)?.previewAnchor(id) ?: throw SessionProblem(R.string.missing_anchor)
            if (!anchorAllowed()) throw SessionProblem(R.string.spatial_required)
            if (closed || isFinishing || session.exiting) return
            System.loadLibrary("psvrp_headset")
            val poses = FloatArray(7 * anchor.stations.size)
            anchor.stations.forEachIndexed { i, station -> station.pose.copyInto(poses, 7 * i) }
            previewSession = session
            previewHud = PreviewHud(this, anchor, resume)
            val bytes = ByteBuffer.allocate(16).putLong(id.mostSignificantBits).putLong(id.leastSignificantBits)
            renderAnchor(bytes.array(), poses, anchor.stations.map { it.serial }.toTypedArray())
        } catch (error: LinkageError) {
            previewFailure(error)
        } catch (error: Exception) {
            previewFailure(error)
        } finally {
            previewHud = null
            previewSession = null
        }
    }

    private fun previewFailure(error: Throwable) {
        Log.e(TAG, "Anchor preview failed", error)
        runOnUiThread {
            val reason = (error as? SessionProblem)?.reason ?: R.string.anchor_preview_failed
            if (!closed) Toast.makeText(this, reason, Toast.LENGTH_LONG).show()
        }
    }

    // The 2D window can take focus while the XR activity is still visible.
    // Also allow the transient pause between display wake and the first frame.
    private fun previewStopping(shown: Boolean) =
        closed || isFinishing || previewSession?.exiting != false ||
            (shown && (hidden || (screenRegistered && wake.generation != generation)))
    private fun previewLabel(located: Boolean, passthrough: Boolean) =
        checkNotNull(previewHud).upload(located, passthrough)

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (previewHud != null && (event.keyCode == KeyEvent.KEYCODE_BACK || event.keyCode == KeyEvent.KEYCODE_BUTTON_B)) {
            if (event.action == KeyEvent.ACTION_UP) previewSession?.let(anchorPreviews::exit)
            return true
        }
        return super.dispatchKeyEvent(event)
    }

    private fun eyePermission() = checkSelfPermission(EYE_PERMISSION) == PackageManager.PERMISSION_GRANTED
    private fun handPermission() = checkSelfPermission(HAND_PERMISSION) == PackageManager.PERMISSION_GRANTED
    private fun faceEpoch() = client?.faceEpoch ?: 0
    private fun faceStatus() = try {
        when {
            !wake.active() || wake.generation != generation || closed -> Face.PAUSED
            checkSelfPermission(FACE_PERMISSION) != PackageManager.PERMISSION_GRANTED ||
                checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED -> Face.DENIED
            else -> 0
        }
    } catch (_: SecurityException) {
        Face.DENIED
    }
    private fun anchorMode() = anchorMode
    private fun floorPlanesAllowed() = client?.canCheckFloor == true && anchorAllowed()
    private fun anchorAllowed() = try {
        checkSelfPermission(SPATIAL_PERMISSION) == PackageManager.PERMISSION_GRANTED
    } catch (_: SecurityException) {
        false
    }
    private fun anchorEpoch() = client?.anchorEpoch ?: 0
    private fun openAnchors(video: VideoClient) =
        AnchorStore.openAsync(this) { !closed && client === video && anchorAllowed() }

    private fun anchorRequest() = client?.takeAnchorRequest()
    private fun anchorIds() = checkNotNull(client?.anchorStore).ids
    private fun anchorSaved(uuid: ByteArray) = checkNotNull(client?.anchorStore).updateKey(uuid.anchorId(), add = true)
    private fun anchorRemoved(uuid: ByteArray) = checkNotNull(client?.anchorStore).updateKey(uuid.anchorId(), add = false)
    private fun anchorKeyResult() = checkNotNull(client?.anchorStore).keyResult()
    private fun anchorReport(epoch: Int, state: Int, generation: Int, request: Int, result: Int,
                             ids: ByteArray, poses: FloatArray) {
        val video = client ?: return
        if (epoch == 0 || epoch != video.anchorEpoch) return
        val anchorStore = video.anchorStore ?: return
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
        video.onAnchor(epoch, report)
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
        } else if (requestCode == REQUEST_FACE) {
            faceDecision.complete(!closed && permissions.firstOrNull() == FACE_PERMISSION &&
                results.firstOrNull() == PackageManager.PERMISSION_GRANTED)
        } else if (requestCode == REQUEST_SPATIAL) {
            spatial.decision.complete(!closed && permissions.firstOrNull() == SPATIAL_PERMISSION &&
                results.firstOrNull() == PackageManager.PERMISSION_GRANTED)
        } else if (requestCode == REQUEST_MIC) {
            micDecision.complete(!closed && permissions.firstOrNull() == Manifest.permission.RECORD_AUDIO &&
                results.firstOrNull() == PackageManager.PERMISSION_GRANTED)
        }
    }

    override fun onResume() {
        super.onResume()
        hidden = false
        wake.display(power.isInteractive)
        wake.foreground(true)
        updateForeground()
    }

    override fun onPause() {
        wake.foreground(false)
        updateForeground()
        super.onPause()
    }

    override fun onStop() {
        hidden = true
        super.onStop()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        crown?.refresh(blur = !hasFocus)
    }

    private fun streamForeground() = !closed && wake.active() && generation == wake.generation

    private fun updateForeground() {
        client?.audio?.setResumed(streamForeground())
        crown?.updateForeground()
    }

    private fun xrFocus(focused: Boolean, visible: Boolean) {
        client?.let {
            val state = when {
                focused -> XrPresentation.FOCUSED
                visible -> XrPresentation.VISIBLE
                else -> XrPresentation.HIDDEN
            }
            it.xrPresentation = state
            it.audio.setPresentation(state)
            runOnUiThread { if (it === client) crown?.refresh(blur = !focused) }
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
    private fun floorUpdate(generation: Int, source: Int, shiftY: Float) {
        if (client?.onFloor(generation, source, shiftY) == true && source == 0) runOnUiThread {
            if (!closed) Toast.makeText(this, R.string.floor_unavailable, Toast.LENGTH_LONG).show()
        }
    }
    private fun nextMix(): FloatArray? = client?.mix?.take()

    private fun supportArmPassthrough() = client?.handshake != null

    private fun passthroughShown(shown: Boolean, armsActive: Boolean, armsUnavailable: Boolean, samplingEyes: Boolean) {
        client?.passthroughShown = PassthroughReport(shown, armsActive, armsUnavailable, samplingEyes)
    }

    private fun optics(values: FloatArray, peripheralVrs: Boolean, handsReady: Boolean) =
        checkNotNull(client).onOptics(values, peripheralVrs, handsReady)
    private fun tracking(ns: Long, sensorNs: Long, values: FloatArray, left: Int, right: Int, hands: FloatArray?,
                         epoch: Int, flags: Int, face: FloatArray?): Boolean =
        checkNotNull(client).onPose(ns, sensorNs, values, sweep, left, right, hands, Face.snapshot(epoch, flags, face))
    private fun decoding90Hz() = client?.decoding90Hz() == true
    private fun futureFrame() = client?.hasFutureFrame(currentFrame) == true
    private fun pendingImages() = client?.frames?.pendingCount() ?: 0

    private fun xrTiming(display: Long, wait: Long, picked: Long, arrival: Long, flags: Int) {
        client?.timings?.submitted(display, wait, picked, arrival, flags)
    }

    private fun latch(ptsUs: Long, meta: FloatArray): ByteArray? {
        val selected = checkNotNull(client).frames.latch(ptsUs)
        client?.timings?.latched = selected
        selected.publish(meta)
        currentFrame = selected.id
        currentPose = selected.pose.id
        return selected.mask
    }

    private fun firstFrame() {
        projected = true
        deadline = if (seconds > 0) System.nanoTime() + seconds * 1_000_000_000L else 0L
        Log.i(TAG, "FIRST id=$currentFrame pose=$currentPose renderer=Vulkan")
        runOnUiThread {
            if (closed || isFinishing || isDestroyed) return@runOnUiThread
            requireViewById<View>(R.id.progress_bar).visibility = View.GONE
            val launcher = launcherHandoff.take(launcherTicket) ?: return@runOnUiThread
            launcherTicket = null
            if (!launcher.isFinishing && !launcher.isDestroyed && launcher.taskId != taskId) {
                Log.i(TAG, "First XR video submitted, closing launcher task=${launcher.taskId} stream=$taskId")
                launcher.finishAndRemoveTask()
                launcherClosed = true
            }
        }
    }

    private fun releaseLauncher(error: String? = null): Boolean {
        val launcher = launcherHandoff.take(launcherTicket)
        launcherTicket = null
        launcher?.resumeLauncher(error)
        return launcher != null
    }

    private fun stopping(): Boolean {
        if (closed || isFinishing || client?.failure != null || client?.hostStopped == true) return true
        if (client?.preview?.get() != null) return true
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
        releaseLauncher()
        crown?.stop()
        wake.close()
        if (screenRegistered) unregisterReceiver(screen)
        eyeDecision.complete(false)
        handDecision.complete(false)
        spatial.decision.complete(false)
        micDecision.complete(false)
        faceDecision.complete(false)
        client?.stop()
        super.onDestroy()
    }
}
