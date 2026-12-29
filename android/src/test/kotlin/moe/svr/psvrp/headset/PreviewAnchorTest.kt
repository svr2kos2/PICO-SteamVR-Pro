package moe.svr.psvrp.headset

import moe.svr.psvrp.headset.protocol.AnchorCatalog
import moe.svr.psvrp.headset.protocol.AnchorProfile
import java.util.UUID
import org.junit.Assert.*
import org.junit.Test

class PreviewAnchorTest {
    private val headset = UUID.fromString("ff010203-0405-0607-0809-0a0b0c0d0e0f")
    private val id = UUID.fromString("100f0e0d-0c0b-0a09-0807-060504030201")

    @Test fun allRowsExitTheSamePreviewAndCannotRelaunchWhileClosing() {
        val previews = PreviewSessions()
        val other = UUID.randomUUID()
        val states = mutableListOf<String>()
        previews.changed = {
            states += previews.current?.let { if (it.exiting) "closing" else "exit" } ?: "open"
        }
        val first = checkNotNull(previews.reserve(id))
        assertNull(previews.reserve(other))
        assertSame(first, previews.enter(id))
        assertNull(previews.enter(id))
        assertNull(previews.enter(other))
        previews.exit(first)
        previews.exit(first)
        assertTrue(first.exiting)
        assertNull(previews.reserve(id))
        previews.finish(first)
        assertEquals(listOf("exit", "closing", "open"), states)
        val next = checkNotNull(previews.enter(id)) // PC or direct launch
        previews.exit(first)
        previews.finish(first)
        assertSame(next, previews.current)
        assertFalse(next.exiting)
    }

    @Test fun exitBeforeActivityCreationCancelsTheForegroundWait() {
        val previews = PreviewSessions()
        val wake = WakeGate()
        val first = checkNotNull(previews.reserve(id))
        previews.exit(first)
        assertSame(first, previews.enter(id, wake::close))
        wake.foreground(true)
        assertNull(wake.awaitForeground(0))
        previews.finish(first)
        assertNull(previews.current)
    }

    @Test fun rejectedLaunchClearsOnlyAnUnclaimedRequest() {
        val previews = PreviewSessions()
        previews.reserve(id)
        previews.reject(id)
        assertNull(previews.current)
        val active = checkNotNull(previews.enter(id))
        previews.reject(id)
        assertSame(active, previews.current)
        previews.finish(active)
        assertNull(previews.current)
    }

    private val key = """{"headset":[255,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15],
                         "anchor":[16,15,14,13,12,11,10,9,8,7,6,5,4,3,2,1]}"""
    private val base = "[1,0,0,1.5, 0,1,0,2, 0,0,1,3]"
    private val rotate = "[0,0,1,4, 0,1,0,5, -1,0,0,6]"
    private val quarter = .70710677f
    private val zeroes = List(32) { 0 }.toString()
    private fun profile(json: String) = AnchorProfile(7, json.toByteArray())
    private fun v2(m: String, serial: String = "LHB-0123ABCD") =
        """{"kind":"calibration_v2","profile":{"key":$key,"name":"书房","center_m":[9,8,7],"stations":{"$serial":$m}}}"""
    private fun v1(reported: String) =
        """{"kind":"calibration_v1","profile":{"key":$key,"name":"客厅","anchor_from_lighthouse":$rotate,
            "space":{"universe":2,"origin":0,"driver":$zeroes,"frame":$zeroes,
                     "database":{"LHB-00000002":$base},"reported":{$reported}}}}"""
    private fun read(json: String) = AnchorCatalog(headset, mapOf(id to profile(json))).previewAnchor(id)

    @Test fun directStationPoseIgnoresCalibrationCentreAndDoesNotChangePayload() {
        val catalog = AnchorCatalog(headset, mapOf(id to profile(v2(rotate))))
        val before = catalog.bytes()
        val anchor = checkNotNull(catalog.previewAnchor(id))
        assertEquals("书房", anchor.name)
        assertEquals(id, anchor.id)
        val station = anchor.stations.single()
        assertEquals("LHB-0123ABCD", station.serial)
        assertArrayEquals(floatArrayOf(4f, 5f, 6f, 0f, quarter, 0f, quarter), station.pose, 1e-6f)
        assertArrayEquals(before, catalog.bytes())
    }

    @Test fun legacyComposesOnlyReportedDriverPosesInTheCorrectOrder() {
        val anchor = checkNotNull(read(v1(""""LHB-00000001":$base""")))
        assertEquals("客厅", anchor.name)
        val station = anchor.stations.single()
        assertEquals("LHB-00000001", station.serial)
        assertArrayEquals(floatArrayOf(7f, 7f, 4.5f, 0f, quarter, 0f, quarter), station.pose, 1e-6f)
        assertTrue(checkNotNull(read(v1(""))).stations.isEmpty())
    }

    @Test fun stableAtHalfTurnsAboutEveryAxis() {
        for (axis in 0..2) {
            val matrix = List(12) {
                when (it) {
                    axis * 5 -> 1
                    0, 5, 10 -> -1
                    else -> 0
                }
            }
            val station = checkNotNull(read(v2(matrix.toString()))).stations.single()
            val expected = FloatArray(7).also { it[3 + axis] = 1f }
            assertArrayEquals(expected, station.pose, 1e-6f)
        }
    }

    @Test fun emptyAndNoteArePreviewableButInvalidAndMissingEntriesAreNot() {
        val empty = UUID(0, 1)
        val bad = UUID(0, 2)
        val catalog = AnchorCatalog(headset, mapOf(
            id to profile("""{"kind":"note_v1","name":"墙角"}"""),
            empty to AnchorProfile(),
            bad to profile("broken"),
        ))
        assertNull(catalog.previewAnchor(UUID(0, 3)))
        assertNull(catalog.previewAnchor(bad))
        assertEquals(PreviewAnchor(id, "墙角", emptyList()), catalog.previewAnchor(id))
        assertEquals(PreviewAnchor(empty, "", emptyList()), catalog.previewAnchor(empty))
    }

    @Test fun rejectWrongInstallationOrAnchorUnsupportedSchemaAndMalformedPoses() {
        assertNull(read(v2(base).replace("[255,", "[0,")))
        assertNull(read(v2(base).replace("[16,", "[0,")))
        assertNull(read(v2(base).replace("calibration_v2", "calibration_v3")))
        assertNull(read(v2(base, "LHB-00000000")))
        assertNull(read(v2(base, "fake")))
        assertNull(read(v2(base) + "trailing"))
        assertNull(read(v2("[1,0]")))
        assertNull(read(v2(base.replace("1.5", "1001"))))
        assertNull(read(v2(base.replace("1.5", "\"1.5\""))))
        assertNull(read(v2(base.replaceFirst("[1,", "[-1,"))))
        assertNull(read(v2(base.replaceFirst("[1,", "[2,"))))
        assertNull(read(v1(""""LHB-00000001":[1]""")))
    }
}
