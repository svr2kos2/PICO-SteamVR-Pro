package moe.svr.psvrp.headset

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.Settings
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.*
import androidx.compose.ui.unit.dp
import moe.svr.psvrp.input.InputProtocol

internal enum class Access(val permission: String, val title: Int, val detail: Int) {
    EYES("com.picovr.permission.EYE_TRACKING", R.string.access_eyes, R.string.access_eyes_help),
    HANDS("com.picovr.permission.HAND_TRACKING", R.string.access_hands, R.string.access_hands_help),
    FACE("com.picovr.permission.FACE_TRACKING", R.string.access_face, R.string.access_face_help),
    MIC(Manifest.permission.RECORD_AUDIO, R.string.access_mic, R.string.access_mic_help),
    SPACE("com.picovr.permission.SPATIAL_DATA", R.string.access_space, R.string.access_space_help);

    fun granted(context: Context) = try {
        context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED
    } catch (_: SecurityException) { false }
}

private fun packageUri(name: String) = Uri.fromParts("package", name, null)

internal fun MainActivity.openAccessSettings(vararg preferred: Intent) {
    if (!active) return
    failure = null
    for (intent in preferred.ifEmpty { arrayOf(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, packageUri(packageName))) }) {
        try {
            startActivity(intent)
            return
        } catch (_: RuntimeException) {
            // A system activity can resolve but still require a privileged caller on a particular OS.
        }
    }
    failure = getString(R.string.access_unavailable)
}

@Composable
private fun SectionTitle(title: Int) {
    Label(stringResource(title), modifier = Modifier.fillMaxWidth().padding(top = 6.dp).semantics { heading() }, size = 19)
}

internal val AccessButtonWidth = 186.dp

private val Ready = Color(0xFF62DCBC)

@Composable
private fun AccessRow(
    title: Int, detail: Int, action: Int, ready: Boolean, enabled: Boolean,
    hint: Int? = null, onClick: () -> Unit,
) {
    var expanded by rememberSaveable { mutableStateOf(false) }
    val label = stringResource(title)
    val status = stringResource(action)
    val description = stringResource(if (expanded) R.string.expanded else R.string.collapsed)
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Action(Modifier.weight(1f).semantics { stateDescription = description }, onClick = { expanded = !expanded }) {
            Label(label, modifier = Modifier.weight(1f))
            Glyph(if (expanded) R.drawable.ic_collapse else R.drawable.ic_expand)
        }
        Action(Modifier.width(AccessButtonWidth), enabled = enabled, description = "$label · $status", onClick = onClick) {
            Label(status, if (ready) Ready else Accent, Modifier.weight(1f).clearAndSetSemantics { })
            Glyph(R.drawable.ic_arrow)
        }
    }
    if (hint != null) Note(stringResource(hint), Modifier.fillMaxWidth().padding(horizontal = 14.dp), Color(0xFFFFC37A))
    if (expanded) {
        val requester = remember { BringIntoViewRequester() }
        Note(stringResource(detail), Modifier.fillMaxWidth().padding(horizontal = 14.dp)
            .bringIntoViewRequester(requester))
        LaunchedEffect(requester) { requester.bringIntoView() }
    }
}

@Composable
internal fun AccessPanel(window: MainActivity) {
    val revision = window.accessRevision
    SectionTitle(R.string.access_tracking)
    val grants = remember(revision) { Access.entries.filter { it.granted(window) }.toSet() }
    Note(stringResource(R.string.access_intro), Modifier.fillMaxWidth())
    for (item in Access.entries) {
        val granted = item in grants
        val label = when {
            granted -> R.string.access_granted
            window.needsSettings(item) -> R.string.open_settings
            else -> R.string.access_request
        }
        val hint = if (item == Access.FACE && granted && Access.MIC !in grants) R.string.access_face_mic else null
        AccessRow(item.title, item.detail, label, granted, window.canRequest, hint) { window.manage(item) }
    }

    SectionTitle(R.string.access_device)
    val input = remember(revision) { window.inputState() }
    val trusted = input != InputState.MISSING && input != InputState.CONFLICT
    val writable = remember(revision) { runCatching { Settings.System.canWrite(window) }.getOrNull() }
    val service = remember(revision) { if (trusted) HeadsetSetup.granted(window) else null }
    val battery = remember(revision) { if (trusted) HeadsetSetup.batteryExempt(window) else null }
    fun settingsLabel(value: Boolean?) = when (value) {
        true -> R.string.access_enabled
        false -> R.string.open_settings
        null -> R.string.access_check
    }
    AccessRow(R.string.access_display, R.string.access_display_help, settingsLabel(writable),
        writable == true, window.active) {
        window.openAccessSettings(
            Intent(Settings.ACTION_MANAGE_WRITE_SETTINGS, packageUri(window.packageName)),
            Intent(Settings.ACTION_MANAGE_WRITE_SETTINGS),
        )
    }
    InputInstaller(window, input)
    if (trusted) {
        AccessRow(R.string.access_service, R.string.access_service_help, settingsLabel(service),
            service == true, window.active) {
            window.openAccessSettings(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
        }
        val batteryStatus = when (battery) {
            true -> R.string.access_unrestricted
            false -> R.string.access_not_exempt
            null -> R.string.access_check
        }
        AccessRow(R.string.access_battery, R.string.access_battery_help, batteryStatus,
            battery == true, window.active, hint = if (battery == false) R.string.access_battery_hint else null) {
            // Verified on B3110 OS 6.4.0. The generic battery list is the portable fallback.
            window.openAccessSettings(
                Intent("android.settings.VIEW_ADVANCED_POWER_USAGE_DETAIL", packageUri(InputProtocol.PACKAGE)),
                Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS),
                Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, packageUri(InputProtocol.PACKAGE)),
            )
        }
    }
    Note(stringResource(R.string.access_arms), Modifier.fillMaxWidth())

    SectionTitle(R.string.privacy_notice)
    PrivacyNotice()
    DecoderTest(window)
}

@Composable
private fun DecoderTest(window: MainActivity) {
    var open by remember { mutableStateOf(false) }
    val state = stringResource(if (open) R.string.expanded else R.string.collapsed)
    Action(Modifier.fillMaxWidth().semantics { stateDescription = state }, onClick = { open = !open }) {
        Glyph(R.drawable.ic_preview)
        Label(stringResource(R.string.offline), modifier = Modifier.weight(1f))
        Glyph(if (open) R.drawable.ic_collapse else R.drawable.ic_expand)
    }
    if (open) {
        val requester = remember { BringIntoViewRequester() }
        Column(Modifier.fillMaxWidth().bringIntoViewRequester(requester),
            horizontalAlignment = androidx.compose.ui.Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Sample(window)
        }
        LaunchedEffect(requester) { requester.bringIntoView() }
    }
}
