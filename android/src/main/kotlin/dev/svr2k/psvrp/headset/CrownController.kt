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
    private val heartbeat: CrownHeartbeat = CrownHeartbeat(
        post = { task, delay -> main.postDelayed(task, delay) },
        remove = { main.removeCallbacks(it) },
        refresh = { refresh() },
        release = { release(report = true) },
    )

    fun updateForeground() = heartbeat.update(foreground())

    private fun release(report: Boolean = false) {
        service?.capture(this, 0)
        navigation.update(false)
        lease = 0
        // Invalidate held keys and pending long presses on a temporary pause
        // without losing the pause latch, saved selection or this stream's ACK.
        val video = link
        if (report && video != null) {
            val reset = state.configure(false, false)
            if (reset && video === current() && video.crownLive) publish(reset = true)
        }
        service = null
        nextCheck = 0
    }

    fun stop() {
        heartbeat.close()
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
        val video = current()?.takeIf { it.crownLive }
        // The decoder can finish after the last timer was removed.
        if (video == null) {
            if (link != null) release()
            link = null
            return
        }
        if (!heartbeat.active) return
        if (video !== link) {
            release()
            // A save from the previous socket may still be completing during wake.
            // Load its final value, but never acknowledge it on the new socket.
            if (saving?.result?.isDone == false) return
            saving = null
            link = video
            state = video.handshake?.state ?: newState()
            nextReport = 0
        }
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
