package moe.svr.psvrp.input

import android.content.Intent
import android.content.pm.PackageManager
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class HeadsetRemovedTest {
    private val removed = Intent.ACTION_PACKAGE_FULLY_REMOVED
    private val headset = "package:moe.svr.psvrp.headset"

    @Test fun onlyCompleteRemovalOfTheHeadsetAppTriggersLookup() {
        val unexpected = { error("unexpected package lookup") }
        assertFalse(shouldOfferRemoval(Intent.ACTION_PACKAGE_REMOVED, headset, false, false, unexpected))
        assertFalse(shouldOfferRemoval(removed, "package:moe.svr.psvrp.input", false, false, unexpected))
        assertFalse(shouldOfferRemoval(removed, null, false, false, unexpected))
        assertFalse(shouldOfferRemoval(removed, headset, true, false, unexpected))
        assertFalse(shouldOfferRemoval(removed, headset, false, true, unexpected))
    }

    @Test fun reinstallAndLookupErrorsDoNotTriggerUninstall() {
        assertFalse(shouldOfferRemoval(removed, headset, false, false) { Unit })
        assertFalse(shouldOfferRemoval(removed, headset, false, false) { throw SecurityException() })
    }

    @Test fun offersUninstallForConfirmedAbsence() {
        assertTrue(shouldOfferRemoval(removed, headset, false, false) {
            throw PackageManager.NameNotFoundException()
        })
    }
}
