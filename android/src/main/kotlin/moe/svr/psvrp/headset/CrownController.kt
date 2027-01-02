package moe.svr.psvrp.headset

import android.app.Activity
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import moe.svr.psvrp.input.InputProtocol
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
    private val input = CrownLink(activity, this)
    private var nextCheck = 0L
    private var nextReport = 0L
    private var reportedPresentation: XrPresentation? = null
    private var lease = 0L
    private val heartbeat: CrownHeartbeat = CrownHeartbeat(
        post = { task, delay -> main.postDelayed(task, delay) },
        remove = { main.removeCallbacks(it) },
        refresh = { refresh() },
        release = { release(report = true) },
    )

    fun updateForeground() = heartbeat.update(foreground())

    private var brightnessReport = 0

    private fun release(report: Boolean = false) {
        brightnessReport = 0
        input.close()
        navigation.update(false)
        lease = 0
        // Invalidate held keys and pending long presses on a temporary pause
        // without losing the pause latch, saved selection or this stream's ACK.
        val video = link
        if (report && video != null) {
            val reset = state.configure(false, false)
            if (reset && video === current() && video.crownLive) publish(reset = true)
        }
        setup = setup.copy(bound = false)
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
        val trusted = HeadsetSetup.trustedInput(activity)
        val snapshot = HeadsetSetup.read(activity, trusted)
        return CrownHandshake(newState(), SessionMarker.create(directory, trusted), snapshot)
    }

    private fun canCapture(video: VideoClient) =
        video === current() && video.crownReady() && foreground() &&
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
            state = checkNotNull(video.handshake).state
            nextReport = 0
        }
        val now = SystemClock.elapsedRealtime()
        val brightness = video.displayBrightness.poll(activity, now)
        if (brightnessReport != brightness) {
            brightnessReport = brightness
            nextReport = 0
        }
        if (now >= nextCheck) {
            val latest = HeadsetSetup.read(activity).copy(bound = setup.bound)
            if (setup != latest) nextReport = 0
            setup = latest
            nextCheck = now + 1_000
        }
        if (input.armed(now) && state.escape(now)) nextReport = 0
        processCommand(video)
        val eligible = !state.paused && (lease == 0L || now < lease) && canCapture(video)
        // The dial and physical keys are independent of the PICO Home window flag.
        val allowHome = navigation.available &&
            CrownState.canGuardHome(video.xrPresentation, !blur && activity.hasWindowFocus())
        val selected = state.requested(eligible && setup.authorized, allowHome)
        val watch = eligible && setup.authorized
        if (setup.authorized) input.update(selected or (if (watch) InputProtocol.OBSERVE else 0), now)
        else input.close()
        val bound = input.bound(now)
        if (bound != setup.bound) {
            setup = setup.copy(bound = bound)
            nextReport = 0
        }
        val armed = input.armed(now)
        navigation.update(armed && CrownState.navigation(selected))
        val reset = state.configure(eligible, armed, navigation.active, input.observing(now))
        lease = if (armed) now + CrownState.LEASE_MS else 0
        if (reset || now >= nextReport || video.xrPresentation != reportedPresentation) publish(reset)
    }

    private fun publish(reset: Boolean = false) {
        val video = link ?: return
        val presentation = video.xrPresentation
        val packet = checkNotNull(video.handshake).packet(setup, navigation.active, video.passthroughShown,
            presentation, brightnessReport, video.displayBrightness.rejected)
        video.reportCrown(packet, reset)
        reportedPresentation = presentation
        nextReport = SystemClock.elapsedRealtime() + if (state.active) 50 else 250
    }

    fun pause() {
        state.paused = true
        nextReport = 0
        refresh()
    }

    private fun ready(now: Long): Boolean {
        val video = link ?: return false
        if (now < lease && setup.authorized && input.armed(now) &&
            canCapture(video) && !state.escape(now)) return true
        refresh()
        return false
    }

    fun turn(delta: Long) {
        if (ready(SystemClock.elapsedRealtime()) && state.turn(delta)) publish()
    }

    fun key(scan: Int, down: Boolean, repeat: Boolean): Boolean {
        val now = SystemClock.elapsedRealtime()
        if (!ready(now) || !state.key(scan, down, repeat, now)) return false
        if (!repeat) publish()
        return true
    }
}
