package moe.svr.psvrp.headset

import android.accessibilityservice.AccessibilityServiceInfo
import android.content.ComponentName
import android.content.Context
import android.content.pm.PackageManager
import android.os.PowerManager
import android.provider.Settings
import android.view.accessibility.AccessibilityManager
import moe.svr.psvrp.input.InputProtocol
import java.io.File
import java.nio.ByteBuffer
import java.security.SecureRandom

internal enum class XrPresentation { HIDDEN, VISIBLE, FOCUSED }

/** One XR submission result. Do not combine flags from different frames. */
internal data class PassthroughReport(
    val shown: Boolean, val armsActive: Boolean, val armsUnavailable: Boolean,
    val samplingEyes: Boolean? = null,
) {
    fun forPresentation(state: XrPresentation): PassthroughReport {
        if (state == XrPresentation.FOCUSED) return this
        val room = state == XrPresentation.VISIBLE && shown && !armsActive
        if (shown == room && !armsActive && samplingEyes != true) return this
        return copy(shown = room, armsActive = false, samplingEyes = samplingEyes?.let { false })
    }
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
            (tri(powerAllowlisted) shl 15) or (tri(passthrough?.samplingEyes) shl 26)

    fun packet(state: CrownState, navigation: Boolean, passthrough: PassthroughReport?, nonce: ByteArray,
               presentation: XrPresentation? = null, brightness: Int = 0): ByteArray {
        require(nonce.size == 16)
        val bytes = ByteBuffer.allocate(72)
        state.writeReport(bytes, authorized, bound == true, navigation)
        // Older PCs reject extra status bits. Only report levels after a display command.
        require(brightness in 0..100)
        // Keep the read-only encoding so older PCs never request an APK write.
        if (brightness != 0) bytes.put(4, (100 + brightness).toByte())
        // The initial handshake precedes XR. Do not infer focus from input capture.
        val focus = tri(presentation?.let { it == XrPresentation.FOCUSED }) shl 28
        val display = 1 shl 30
        return bytes
            .putInt(flags(state.home, passthrough) or state.observation or focus or display).put(nonce).array()
    }
}

internal object HeadsetSetup {
    private external fun maskStatus(): Int

    fun granted(context: Context): Boolean? {
        val component = ComponentName(InputProtocol.PACKAGE, InputProtocol.SERVICE)
        // On wake, a granted service can be temporarily missing from the bound list.
        // This is only the grant. Capturing events still requires an actual binding.
        var inaccessible = false
        val saved = try {
            Settings.Secure.getString(context.contentResolver, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES)
        } catch (_: RuntimeException) {
            inaccessible = true
            null
        }
        if (saved != null) return saved.splitToSequence(':').any {
            ComponentName.unflattenFromString(it) == component
        }
        return try {
            val listed = context.getSystemService(AccessibilityManager::class.java)
                .getEnabledAccessibilityServiceList(AccessibilityServiceInfo.FEEDBACK_ALL_MASK).any {
                    val service = it.resolveInfo.serviceInfo
                    service.packageName == component.packageName && service.name == component.className
                }
            if (!listed && inaccessible) null else listed
        } catch (_: RuntimeException) { null }
    }

    fun trustedInput(context: Context): Boolean = try {
        context.packageManager.checkSignatures(context.packageName, InputProtocol.PACKAGE) ==
            PackageManager.SIGNATURE_MATCH
    } catch (_: RuntimeException) { false }

    fun batteryExempt(context: Context): Boolean? = try {
        context.getSystemService(PowerManager::class.java)?.isIgnoringBatteryOptimizations(InputProtocol.PACKAGE)
    } catch (_: RuntimeException) { null }

    fun read(context: Context, trusted: Boolean = trustedInput(context)): SetupSnapshot {
        val grant = if (trusted) granted(context) else false
        val mask = try {
            maskStatus()
        } catch (_: LinkageError) { 0 }
        val powerAllowlisted = if (trusted) batteryExempt(context) else null
        return SetupSnapshot(grant, false, mask, powerAllowlisted)
    }
}

/** Fresh for each accepted video connection. A missing external directory disables ADB matching. */
internal class SessionMarker private constructor(private val file: File?, val nonce: ByteArray) : AutoCloseable {
    companion object {
        private const val NAME = "psvrp-session-id"
        private const val INPUT = "psvrp-input-id"
        private fun hex(bytes: ByteArray) = bytes.joinToString("") {
            (it.toInt() and 255).toString(16).padStart(2, '0')
        }

        @Synchronized fun create(directory: File?, trustedInput: Boolean = false): SessionMarker {
            if (directory != null) try {
                val nonce = ByteArray(16).also { SecureRandom().nextBytes(it) }
                check(nonce.any { it != 0.toByte() })
                val file = File(directory, NAME)
                val text = hex(nonce)
                file.writeText(text, Charsets.US_ASCII)
                check(file.length() == 32L && file.readText(Charsets.US_ASCII) == text)
                // Input setup requires the signed companion. Keep arm setup independent.
                if (trustedInput) runCatching {
                    File(directory, INPUT).writeText(text, Charsets.US_ASCII)
                }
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
            for (candidate in listOf(marker, File(marker.parentFile, INPUT))) runCatching {
                if (candidate.length() == 32L && candidate.readText(Charsets.US_ASCII) == hex(nonce))
                    candidate.delete()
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
        initial = setup.packet(state, false, null, marker.nonce)
    }

    fun packet(setup: SetupSnapshot, navigation: Boolean, passthrough: PassthroughReport?, presentation: XrPresentation,
               brightness: Int = 0) =
        setup.packet(state, navigation, passthrough?.forPresentation(presentation), marker.nonce, presentation, brightness)

    override fun close() = marker.close()
}
