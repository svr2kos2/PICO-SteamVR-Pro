package moe.svr.psvrp.input

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.util.Log

// Never infer removal from a lost Binder, a suspended app or an ordinary package update.
internal fun shouldOfferRemoval(
    action: String?, data: String?, replacing: Boolean, archiving: Boolean, lookup: () -> Unit,
): Boolean {
    if (action != Intent.ACTION_PACKAGE_FULLY_REMOVED || data != "package:${InputProtocol.HEADSET}" ||
        replacing || archiving) return false
    return try {
        lookup()
        false // A queued broadcast may arrive after a reinstall.
    } catch (_: PackageManager.NameNotFoundException) {
        true
    } catch (_: RuntimeException) {
        false
    }
}

class HeadsetRemoved : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val removed = shouldOfferRemoval(
            intent.action, intent.dataString, intent.getBooleanExtra(Intent.EXTRA_REPLACING, false),
            intent.getBooleanExtra(Intent.EXTRA_ARCHIVAL, false),
        ) {
            val flags = PackageManager.MATCH_ARCHIVED_PACKAGES or PackageManager.MATCH_DISABLED_COMPONENTS.toLong()
            context.packageManager.getPackageInfo(InputProtocol.HEADSET, PackageManager.PackageInfoFlags.of(flags))
        }
        if (!removed) return
        // Android decides whether to show the confirmation from the background. Never retry on cancel.
        try {
            context.startActivity(InputProtocol.uninstallIntent().addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        } catch (error: RuntimeException) {
            Log.w("PSVRP-Input", "System uninstall dialog unavailable", error)
        }
    }
}
