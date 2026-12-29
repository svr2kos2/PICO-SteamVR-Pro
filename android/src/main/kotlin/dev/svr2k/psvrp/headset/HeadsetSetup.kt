package dev.svr2k.psvrp.headset

import android.content.Context
import android.os.PowerManager
import java.io.File
import java.nio.ByteBuffer
import java.security.SecureRandom

/** One XR submission result. Do not combine flags from different frames. */
internal data class PassthroughReport(val shown: Boolean, val armsActive: Boolean, val armsUnavailable: Boolean) {
    fun withFocus(focused: Boolean) = if (focused || !shown) this else copy(shown = false, armsActive = false)
}

/** No property values, device identifiers or lists of other services leave the headset. */
internal data class SetupSnapshot(
    val grant: Boolean?,
    val bound: Boolean?,
    val mask: Int,
    val powerAllowlisted: Boolean? = null,
) {
    val authorized get() = grant == true

    private fun tri(value: Boolean?) = when (value) {
        null -> 0
        false -> 1
        true -> 2
    }

    // XHI2 is only offered after an explicit connection from the launcher.
    // Bit 0 grants this session control. Bit 12 advertises extended CTL1.
    fun flags(home: Boolean, passthrough: PassthroughReport?) =
        0x1001 or (tri(grant) shl 1) or (tri(bound) shl 3) or
            (mask shl 5) or (tri(passthrough?.shown) shl 9) or (if (home) 1 shl 11 else 0) or
            (if (passthrough?.armsActive == true) 1 shl 13 else 0) or
            (if (passthrough?.armsUnavailable == true) 1 shl 14 else 0) or
            (tri(powerAllowlisted) shl 15)

    fun packet(state: CrownState, navigation: Boolean, passthrough: PassthroughReport?, nonce: ByteArray): ByteArray {
        require(nonce.size == 16)
        val base = state.packet(authorized, bound == true, navigation)
        return ByteBuffer.allocate(72).put(base).putInt(0, 0x58484932)
            .putInt(flags(state.home, passthrough)).put(nonce).array()
    }
}

internal object HeadsetSetup {
    private external fun maskStatus(): Int

    fun read(context: Context, modern: Boolean): SetupSnapshot {
        val service = CrownService.bound
        val bound = if (service == null) false else service.connected()
        val grant = CrownService.granted(context)
        val mask = if (modern) try {
            maskStatus()
        } catch (_: LinkageError) { 0 } else 0
        val powerAllowlisted = if (modern) try {
            context.getSystemService(PowerManager::class.java)?.isIgnoringBatteryOptimizations(context.packageName)
        } catch (_: RuntimeException) { null } else null
        return SetupSnapshot(grant, bound, mask, powerAllowlisted)
    }
}

/** Fresh for each accepted video connection. A missing external directory disables ADB matching. */
internal class SessionMarker private constructor(private val file: File?, val nonce: ByteArray) : AutoCloseable {
    companion object {
        private const val NAME = "psvrp-session-id"
        private fun hex(bytes: ByteArray) = bytes.joinToString("") {
            (it.toInt() and 255).toString(16).padStart(2, '0')
        }

        @Synchronized fun create(directory: File?): SessionMarker {
            if (directory != null) try {
                val nonce = ByteArray(16).also { SecureRandom().nextBytes(it) }
                check(nonce.any { it != 0.toByte() })
                val file = File(directory, NAME)
                val text = hex(nonce)
                file.writeText(text, Charsets.US_ASCII)
                check(file.length() == 32L && file.readText(Charsets.US_ASCII) == text)
                return SessionMarker(file, nonce)
            } catch (_: Exception) {
                // A configuration check must never prevent video playback.
            }
            return SessionMarker(null, ByteArray(16))
        }
    }

    override fun close() {
        // A late close must not remove a subsequent connection's marker.
        val marker = file ?: return
        synchronized(Companion) {
            runCatching {
                if (marker.length() == 32L && marker.readText(Charsets.US_ASCII) == hex(nonce)) marker.delete()
            }
        }
    }
}

/** Prepared before the XR loop. Only the initial packet is written by the POS1 writer directly. */
internal class CrownHandshake(
    val state: CrownState,
    private val marker: SessionMarker,
    setup: SetupSnapshot,
) : AutoCloseable {
    val initial: ByteArray

    init {
        state.configure(false, false)
        initial = packet(setup, false, null)
    }

    fun packet(setup: SetupSnapshot, navigation: Boolean, passthrough: PassthroughReport?) =
        setup.packet(state, navigation, passthrough, marker.nonce)

    override fun close() = marker.close()
}
