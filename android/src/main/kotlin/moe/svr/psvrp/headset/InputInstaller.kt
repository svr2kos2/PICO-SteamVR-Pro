package moe.svr.psvrp.headset

import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.Settings
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.res.stringResource
import androidx.core.content.FileProvider
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import moe.svr.psvrp.input.InputProtocol
import java.io.File

class InputApkProvider : FileProvider()

private val signingFlags = PackageManager.PackageInfoFlags.of(PackageManager.GET_SIGNING_CERTIFICATES.toLong())

private fun PackageInfo.signer() = signingInfo?.apkContentsSigners?.singleOrNull()

internal enum class InputState { MISSING, UPDATE, CURRENT, CONFLICT, NEWER }

internal fun MainActivity.inputState(): InputState {
    val main = packageManager.getPackageInfo(packageName, signingFlags)
    val installed = try {
        packageManager.getPackageInfo(InputProtocol.PACKAGE, signingFlags)
    } catch (_: PackageManager.NameNotFoundException) {
        return InputState.MISSING
    }
    return when {
        main.signer() == null || installed.signer() != main.signer() -> InputState.CONFLICT
        installed.longVersionCode > main.longVersionCode -> InputState.NEWER
        installed.longVersionCode < main.longVersionCode || installed.versionName != main.versionName -> InputState.UPDATE
        else -> InputState.CURRENT
    }
}

// Only expose the embedded file to the system installer. Never accept a path or URL from a peer.
private fun MainActivity.inputIntent(): Intent {
    val dir = File(cacheDir, "installer").apply { mkdirs() }
    val file = File(dir, "input.apk")
    assets.open("input.apk").use { source -> file.outputStream().use { source.copyTo(it) } }
    val apk = checkNotNull(packageManager.getPackageArchiveInfo(file.absolutePath, signingFlags))
    val main = packageManager.getPackageInfo(packageName, signingFlags)
    check(apk.packageName == InputProtocol.PACKAGE && apk.longVersionCode == main.longVersionCode &&
        apk.versionName == main.versionName && apk.signer() != null && apk.signer() == main.signer())
    val uri = FileProvider.getUriForFile(this, "$packageName.installer", file)
    return Intent(Intent.ACTION_VIEW).apply {
        setDataAndType(uri, "application/vnd.android.package-archive")
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    }
}

@Composable
internal fun InputInstaller(window: MainActivity, state: InputState) {
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    val enabled = window.active && !busy
    val installed = state != InputState.MISSING
    val installable = !installed || state == InputState.UPDATE
    val needsSource = installable && !window.packageManager.canRequestPackageInstalls()

    fun install() {
        if (!enabled || !installable) return
        busy = true
        window.failure = null
        scope.launch {
            try {
                val intent = if (!window.packageManager.canRequestPackageInstalls()) {
                    Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${window.packageName}"))
                } else withContext(Dispatchers.IO) { window.inputIntent() }
                if (window.active && window.page == Page.ACCESS && window.inputState() == state) {
                    window.startActivity(intent)
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                window.failure = window.getString(R.string.input_install_failed)
            } finally {
                busy = false
            }
        }
    }

    val title = stringResource(R.string.input_component)
    val action = stringResource(if (installed) R.string.input_uninstall else R.string.access_install)
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f).padding(horizontal = 14.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Label(title)
            Note(stringResource(R.string.access_input_help))
        }
        Action(Modifier.width(AccessButtonWidth), enabled = enabled, description = "$title · $action", onClick = {
            if (!installed) install() else {
                window.failure = null
                try {
                    window.startActivity(InputProtocol.uninstallIntent())
                } catch (_: RuntimeException) {
                    window.failure = window.getString(R.string.input_uninstall_failed)
                }
            }
        }) {
            Label(action, if (installed) Color(0xFFFF9995) else Accent, Modifier.clearAndSetSemantics {})
        }
    }
    if (state == InputState.UPDATE) {
        Action(Modifier.fillMaxWidth(), enabled = enabled, onClick = ::install) {
            Label(stringResource(R.string.input_update), Accent)
        }
    }
    val hint = when {
        state == InputState.CONFLICT -> R.string.input_conflict
        state == InputState.NEWER -> R.string.input_newer
        needsSource -> R.string.input_source
        else -> null
    }
    if (hint != null) Note(stringResource(hint), Modifier.fillMaxWidth().padding(horizontal = 14.dp), Color(0xFFFFC37A))
}
