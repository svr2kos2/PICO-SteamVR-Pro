package dev.svr2k.psvrp.headset

import android.app.Activity
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import java.util.concurrent.Executors
import java.util.concurrent.Future

/** Lives for one user-launched stream, including automatic recovery after screen-off. */
internal class CrownController(
    private val activity: Activity,
    private val current: () -> VideoClient?,
    private val foreground: () -> Boolean,
) {
    companion object {
        private const val PREFS = "headset_controls"
        private const val SETTINGS = "selection"
    }

    private val prefs = activity.getSharedPreferences(PREFS, Activity.MODE_PRIVATE)
    private val navigation = CrownNavigation(activity)
    private val main = Handler(Looper.getMainLooper())
    private val writer = Executors.newSingleThreadExecutor()
    private class Save(val word: Int, val result: Future<Boolean>)
    private var saving: Save? = null
    @Volatile private var state = CrownState()
    private var link: VideoClient? = null
    private var setup = SetupSnapshot(null, null, 0)
    private var service: CrownService? = null
    private var nextCheck = 0L
    private var nextReport = 0L
    private var lease = 0L
    private var closed = false
    private val heartbeat = object : Runnable {
        override fun run() {
            if (closed) return
            refresh()
            main.postDelayed(this, 50)
        }
    }

    fun start() { main.post(heartbeat) }

    private fun release() {
        service?.capture(this, 0)
        navigation.update(false)
        service = null
        lease = 0
    }

    fun stop() {
        closed = true
        main.removeCallbacks(heartbeat)
        release()
        link = null
        writer.shutdown()
    }

    private fun newState() = CrownState(prefs.getInt(SETTINGS, 0), state.paused)

    /** Before streaming, on the XR worker. The marker is never written by a frame callback. */
    fun prepare(): CrownHandshake {
        val directory = try { activity.getExternalFilesDir(null) } catch (_: RuntimeException) { null }
        val snapshot = HeadsetSetup.read(activity, true)
        return CrownHandshake(newState(), SessionMarker.create(directory), snapshot)
    }

    private fun focused(video: VideoClient) =
        video === current() && video.crownReady() && foreground() && activity.hasWindowFocus() &&
            !activity.isFinishing && !activity.isDestroyed

    private fun processCommand(video: VideoClient) {
        saving?.let { pending ->
            if (!pending.result.isDone) return
            saving = null
            if (runCatching { pending.result.get() }.getOrDefault(false)) {
                state.accept(pending.word)
            }
            nextReport = 0
        }
        val word = video.crownCommands.poll() ?: return
        nextReport = 0 // Also repeat the ACK for a duplicate command.
        if (!state.accepts(word, setup.authorized)) return
        val action = word and 63
        val updated = state.updated(action)
        if (updated == state.selection) {
            state.accept(word)
        } else {
            // Do not block the video, pose or accessibility threads on storage.
            val previous = state.selection
            saving = Save(word, writer.submit<Boolean> {
                val ok = prefs.edit().putInt(SETTINGS, updated).commit()
                if (!ok) prefs.edit().putInt(SETTINGS, previous).apply()
                ok
            })
        }
    }

    fun refresh(blur: Boolean = false) {
        if (closed) return
        val video = current()?.takeIf { it.crownLive }
        if (video !== link) {
            release()
            // A save from the previous socket may still be completing during wake.
            // Load its final value, but never acknowledge it on the new socket.
            if (saving?.result?.isDone == false) return
            saving = null
            link = video
            state = video?.handshake?.state ?: newState()
            nextCheck = 0
            nextReport = 0
        }
        if (video == null) return
        val now = SystemClock.elapsedRealtime()
        val candidate = CrownService.bound
        if (now >= nextCheck || service !== candidate) {
            val latest = HeadsetSetup.read(activity, video.handshake != null)
            if (setup != latest || service !== candidate) nextReport = 0
            setup = latest
            service = candidate
            nextCheck = now + 1_000
        }
        if (state.escape(now)) nextReport = 0
        processCommand(video)
        val focused = !blur && !state.paused && (lease == 0L || now < lease) && focused(video)
        val selected = state.requested(focused && setup.authorized && setup.bound == true,
            video.handshake != null && navigation.available)
        val armed = service?.capture(this, selected) == true
        navigation.update(armed && CrownState.navigation(selected))
        val reset = state.configure(focused, armed, navigation.active)
        lease = if (armed) now + CrownState.LEASE_MS else 0
        if (reset || now >= nextReport) publish(reset)
    }

    private fun publish(reset: Boolean = false) {
        val video = link ?: return
        val current = if (service === CrownService.bound) setup else setup.copy(bound = false)
        val shown = video.passthroughShown?.withFocus(video.crownFocused)
        val packet = video.handshake?.packet(current, navigation.active, shown)
            ?: state.packet(current.authorized, current.bound == true, false)
        video.reportCrown(packet, reset)
        nextReport = SystemClock.elapsedRealtime() + if (state.active) 50 else 250
    }

    fun pause() {
        state.paused = true
        nextReport = 0
        refresh()
    }

    private fun ready(now: Long): Boolean {
        val video = link ?: return false
        if (now < lease && setup.authorized && service != null && service === CrownService.bound &&
            focused(video) && !state.escape(now)) return true
        refresh()
        return false
    }

    fun turn(delta: Long) {
        if (ready(SystemClock.elapsedRealtime()) && state.turn(delta)) publish()
    }

    fun key(scan: Int, down: Boolean, repeat: Boolean): Boolean {
        val now = SystemClock.elapsedRealtime()
        if (!ready(now) || !state.key(scan, down, repeat, now)) return false
        if (!repeat && !(scan == 172 && state.privateGuard)) publish()
        return true
    }
}
