package moe.svr.psvrp.headset

import java.nio.ByteBuffer
import java.nio.file.Files
import org.junit.Assert.*
import org.junit.Test

class CrownTest {
    @Test fun xrFocusIsIndependentOfPhysicalCaptureAndGaze() {
        val setup = SetupSnapshot(true, true, 0)
        val state = CrownState(CrownState.ROTATE)
        state.configure(true, true, observe = true)
        val nonce = ByteArray(16) { it.toByte() }
        val eyesOff = PassthroughReport(false, false, false, false)
        fun report(presentation: XrPresentation?) =
            ByteBuffer.wrap(setup.packet(state, false, eyesOff, nonce, presentation))
        val initial = report(null)
        assertEquals(0, initial.getInt(52) ushr 28 and 3)
        for ((xr, code) in listOf(XrPresentation.FOCUSED to 2, XrPresentation.VISIBLE to 1,
            XrPresentation.HIDDEN to 1, XrPresentation.FOCUSED to 2)) {
            val sample = report(xr)
            assertEquals(72, sample.capacity())
            assertEquals(code, sample.getInt(52) ushr 28 and 3)
            assertEquals(initial.getInt(52), sample.getInt(52) and 0xcfffffff.toInt())
            assertEquals(initial.getInt(4), sample.getInt(4))
            assertEquals(initial.getInt(12), sample.getInt(12))
            assertArrayEquals(nonce, sample.array().copyOfRange(56, 72))
        }
        state.configure(false, false)
        assertEquals(2, report(XrPresentation.FOCUSED).getInt(52) ushr 28 and 3)
    }

    @Test fun gazeSamplingIsIndependentOfPassthroughAndKeyObservation() {
        val setup = SetupSnapshot(true, true, 0)
        val eyes = PassthroughReport(false, false, false, true)
        assertEquals(0, setup.flags(false, null) ushr 26)
        assertEquals(2, setup.flags(false, eyes) ushr 26)
        assertEquals(1, setup.flags(false, eyes.forPresentation(XrPresentation.VISIBLE)) ushr 26)
        val state = CrownState()
        state.configure(true, true, observe = true)
        state.key(114, true, false, 101)
        val flags = ByteBuffer.wrap(setup.packet(state, false, eyes, ByteArray(16))).getInt(52)
        assertEquals(2, flags ushr 26 and 3)
        assertEquals(8, flags ushr 22 and 15)
    }

    @Test fun observationOnlyExtendsXhi2AndClearsOnBlur() {
        val state = CrownState()
        val setup = SetupSnapshot(true, true, 0)
        fun read() = ByteBuffer.wrap(setup.packet(state, false, null, ByteArray(16)))
        state.configure(true, true, observe = true)
        assertTrue(state.key(172, true, false, 10))
        assertTrue(state.key(115, true, false, 11))
        val down = read()
        assertEquals(4, down.getInt(4))
        assertEquals(6, down.getInt(52) ushr 18 and 15)
        assertEquals(6, down.getInt(52) ushr 22 and 15)
        assertEquals(0L, down.getLong(32))
        assertEquals(0L, down.getLong(40))
        assertFalse(state.escape(4000))
        assertTrue(state.key(172, false, false, 4001))
        assertEquals(4, read().getInt(52) ushr 18 and 15)
        assertEquals(6, read().getInt(52) ushr 22 and 15)
        state.configure(false, true, observe = true)
        assertEquals(0, read().getInt(52) ushr 17 and 511)
        assertFalse(state.key(115, true, false, 4002))
        state.configure(true, true, observe = true)
        assertEquals(1, read().getInt(52) ushr 17 and 511)
        state.accept(command(1, CrownState.PAUSE))
        assertEquals(0, read().getInt(52) ushr 17 and 511)
    }

    private fun command(serial: Int, action: Int) = (serial shl 6) or action
    private fun CrownState.report(grant: Boolean = true, bound: Boolean = true) =
        ByteBuffer.wrap(SetupSnapshot(grant, bound, 0).packet(this, false, null, ByteArray(16)))

    @Test fun authorizationAndServiceBindingAreReportedSeparatelyWithNothingCapturedByDefault() {
        val state = CrownState()
        assertEquals(0, state.requested(true))
        state.configure(true, true)
        assertFalse(state.active)
        assertFalse(state.turn(8))
        assertFalse(state.key(172, true, false, 1))
        assertEquals(0x8000, state.report(false, true).getInt(48))
        assertEquals(0x8001, state.report(true, false).getInt(48))
        assertEquals(0x8003, state.report().getInt(48))
        assertFalse(state.accepts(command(1, 19), false))
        assertFalse(state.accepts(command(1, CrownState.RESUME), false))
        assertTrue(state.accepts(command(1, CrownState.PAUSE), false))
        assertFalse(state.accepts(command(0, 19), true))
        assertFalse(state.accepts(command(1, 35), false))
        assertFalse(state.accepts(command(1, 36), true))
        assertFalse(state.accepts(command(65536, 19), true))
        assertEquals(0, CrownState(-1).settings)
    }

    @Test fun onlyTheLatestExplicitLauncherConnectionCanActivateControls() {
        val ip = "192.168.2.2"
        val old = CrownConsent.grant(ip, STREAM_PORT)
        CrownConsent.grant(ip, STREAM_PORT)
        assertFalse(CrownConsent.consume(ip, STREAM_PORT, old))
        assertFalse(CrownConsent.consume(ip, STREAM_PORT, null))
    }

    @Test fun localPermissionIsSingleUseAndCannotBeBorrowedByAnotherHostOrFeature() {
        val ip = "192.168.2.2"
        val token = CrownConsent.grant(ip, STREAM_PORT)
        assertFalse(MicConsent.consume(ip, STREAM_PORT, token))
        assertTrue(CrownConsent.consume(ip, STREAM_PORT, token))
        assertFalse(CrownConsent.consume(ip, STREAM_PORT, token))
        assertFalse(CrownConsent.consume("192.168.2.3", STREAM_PORT, CrownConsent.grant(ip, STREAM_PORT)))
        assertFalse(CrownConsent.consume(ip, STREAM_PORT + 1, CrownConsent.grant(ip, STREAM_PORT)))
        assertFalse(CrownConsent.consume(ip, STREAM_PORT, null))
    }

    @Test fun onlySelectedInputsAreForwardedAndNoCombinationImplicitlyOwnsHome() {
        for (mask in 0..31) for (focused in listOf(false, true)) for (bound in listOf(false, true)) {
            val state = CrownState(mask)
            val enabled = if (focused && bound) mask else 0
            assertTrue(state.configure(focused, bound))
            assertFalse(CrownState.navigation(state.requested(focused && bound, allowHome = true)))
            assertEquals(enabled and 16 != 0, state.turn(-1))
            for ((idx, scan) in listOf(212, 172, 115, 114).withIndex()) {
                val selected = enabled and (1 shl idx) != 0
                assertFalse(state.key(scan, false, false, 0))
                assertFalse(state.key(scan, true, true, 1))
                assertEquals(selected, state.key(scan, true, false, 2))
                assertEquals(selected, state.key(scan, true, false, 3))
                assertEquals(selected, state.key(scan, true, true, 4))
                assertEquals(selected, state.key(scan, false, false, 5))
                assertEquals(if (selected) 1 else 0, state.report().getInt(32 + 4 * idx))
            }
            assertFalse(state.key(1, true, false, 6))
            assertFalse(state.turn(0))
            assertFalse(state.configure(focused, bound))
            val snapshot = state.report()
            assertEquals((enabled and 15) shl 8, snapshot.getInt(4) and 0xff0)
            assertEquals(if (enabled and 16 == 0) 0L else -1L, snapshot.getLong(16))
        }
        assertEquals(0x5123, CrownNavigation.changed(0x4123, true))
        assertEquals(0x4123, CrownNavigation.changed(0x5123, false))
        assertThrows(IllegalStateException::class.java) { CrownNavigation.changed(0x5123, true) }
    }

    @Test fun visibleStreamKeepsDialAndButtonObservationButDoesNotBlockHome() {
        val state = CrownState(CrownState.ROTATE)
        fun update(presentation: XrPresentation, now: Long, frame: Long) =
            state.configure(CrownState.canCapture(presentation, now, frame), armed = true, observe = true)
        assertTrue(update(XrPresentation.FOCUSED, 110, 100))
        assertTrue(state.turn(12))
        assertFalse(update(XrPresentation.VISIBLE, 120, 100))
        assertTrue(state.turn(-3))
        assertEquals(9L, state.report().getLong(16))
        for ((i, scan) in listOf(212, 172, 115, 114).withIndex()) {
            assertTrue(state.key(scan, true, false, 121))
            assertEquals(1 shl i, state.observation ushr 18 and 15)
            assertEquals(0, state.report().getInt(4) and 0xff0)
            assertTrue(state.key(scan, false, false, 122))
        }
        assertTrue(update(XrPresentation.HIDDEN, 130, 100))
        assertFalse(state.turn(1))
        assertEquals(0, state.observation)
        assertFalse(CrownState.canCapture(XrPresentation.VISIBLE, 100, 0))
        assertFalse(CrownState.canCapture(XrPresentation.VISIBLE, 100 + CrownState.LEASE_MS, 100))
    }

    @Test fun overlayReleasesOnlyHomeAndPreservesTheSavedSelection() {
        val state = CrownState(63)
        for (xr in XrPresentation.entries) for (window in listOf(false, true)) {
            val mask = state.requested(CrownState.canCapture(xr, 101, 100), CrownState.canGuardHome(xr, window))
            assertEquals(when {
                xr == XrPresentation.HIDDEN -> 0
                xr == XrPresentation.FOCUSED && window -> 63
                else -> 31
            }, mask)
        }
        assertEquals(63, state.selection)
        state.paused = true
        assertEquals(0, state.requested(true, false))
    }

    @Test fun theMenuPreferenceRequiresActiveHomeGuard() {
        for (initial in 0..31) {
            val state = CrownState(initial)
            state.accept(command(1, CrownState.HOME_ON))
            assertTrue(state.home)
            assertEquals(initial, state.settings)
            assertFalse(CrownState.navigation(state.requested(true)))
            assertTrue(CrownState.navigation(state.requested(true, allowHome = true)))
            assertFalse(CrownState.navigation(state.requested(false, allowHome = true)))
            val edited = initial xor 19
            state.accept(command(2, edited))
            assertTrue(state.home)
            assertEquals(edited, state.settings)
            val next = CrownState(state.selection)
            assertTrue(next.home)
            next.accept(command(1, CrownState.HOME_OFF))
            assertFalse(next.home)
            assertEquals(edited, next.settings)
        }
    }

    @Test fun homeAloneKeepsLocalEscapeWithoutSendingAnyCrownKeyEdges() {
        val state = CrownState()
        state.accept(command(1, CrownState.HOME_ON))
        state.configure(true, true, navigating = false)
        assertFalse(state.key(172, true, false, 0))
        assertTrue(state.configure(true, true, navigating = true))
        assertTrue(state.active)
        assertTrue(state.privateGuard)
        assertFalse(state.key(212, true, false, 0))
        assertTrue(state.key(172, true, false, 1))
        val protected = state.report()
        assertEquals(4, protected.getInt(4))
        assertEquals(0, protected.getInt(36))
        assertTrue(state.key(172, false, false, 2))
        assertFalse(state.escape(3001))
        assertTrue(state.key(172, true, false, 4000))
        state.configure(false, false)
        assertFalse(state.escape(7000))
        state.configure(true, true, navigating = true)
        assertTrue(state.key(172, true, false, 8000))
        assertTrue(state.escape(11000))
        assertEquals(0, state.requested(true, allowHome = true))
        assertTrue(state.home)
    }

    @Test fun launcherOffersControlsButCaptureRequiresSystemAuthorizationAndBinding() {
        val unknown = SetupSnapshot(null, null, 0)
        assertEquals(0x1001, unknown.flags(false, null))
        assertFalse(unknown.authorized)
        val off = SetupSnapshot(false, false, 5)
        assertEquals(0x12ab, off.flags(false, PassthroughReport(false, false, false)))
        assertFalse(off.authorized)
        val checked = SetupSnapshot(true, true, 10)
        assertEquals(0x1555, checked.flags(false, PassthroughReport(true, false, false)))
        assertTrue(checked.authorized)
        val state = CrownState()
        val report = CrownHandshake(state, SessionMarker.create(null), checked)
        val first = ByteBuffer.wrap(report.initial)
        assertEquals(72, first.remaining())
        assertEquals(0x58484932, first.int)
        assertEquals(0, first.getInt(4))
        assertEquals(1, first.getInt(8))
        assertEquals(1, first.getInt(12))
        assertEquals(0x8003, first.getInt(48))
        assertEquals(0x40001155, first.getInt(52))
        assertArrayEquals(ByteArray(16), report.initial.copyOfRange(56, 72))
        val visible = ByteBuffer.wrap(report.packet(checked, false, null, XrPresentation.VISIBLE))
        assertEquals(2, visible.getInt(8))
        assertEquals(0x50001155, visible.getInt(52))
        val readOnly = ByteBuffer.wrap(report.packet(checked, false, null, XrPresentation.FOCUSED, 51))
        assertEquals(151, readOnly.get(4).toInt() and 255)
        assertEquals(0x60001155, readOnly.getInt(52))
        report.close()
    }

    @Test fun powerAllowlistIsIndependentOfInputAndDoesNotExtendThePacket() {
        val nonce = ByteArray(16) { (it + 1).toByte() }
        val state = CrownState()
        state.configure(false, false)
        for ((allowed, bits) in listOf(null to 0, false to 0x8000, true to 0x10000)) {
            val snapshot = SetupSnapshot(true, false, 10, powerAllowlisted = allowed)
            val packet = snapshot.packet(state, false, PassthroughReport(true, false, true), nonce)
            assertEquals(72, packet.size)
            assertEquals(0x4000554d or bits, ByteBuffer.wrap(packet).getInt(52))
            assertArrayEquals(nonce, packet.copyOfRange(56, 72))
            assertTrue(snapshot.authorized)
        }
    }

    @Test fun armSubmissionAndFailureAreDistinctFromVisibilityAndSupport() {
        val checked = SetupSnapshot(true, true, 10)
        val arms = PassthroughReport(true, true, false)
        assertEquals(0x3555, checked.flags(false, arms.forPresentation(XrPresentation.FOCUSED)))
        assertEquals(0x1355, checked.flags(false, arms.forPresentation(XrPresentation.VISIBLE)))
        val room = PassthroughReport(true, false, false, true)
        assertEquals(room.copy(samplingEyes = false), room.forPresentation(XrPresentation.VISIBLE))
        assertEquals(room.copy(shown = false, samplingEyes = false), room.forPresentation(XrPresentation.HIDDEN))
        assertEquals(0x5355, checked.flags(false, PassthroughReport(false, false, true)))
        assertEquals(0x5555, checked.flags(false, PassthroughReport(true, false, true)))
    }

    @Test fun sessionMarkerIsPerConnectionAndAnOldCloseCannotDeleteTheNextMarker() {
        val dir = Files.createTempDirectory("psvrp-setup").toFile()
        val file = dir.resolve("psvrp-session-id")
        try {
            val first = SessionMarker.create(dir)
            assertTrue(first.nonce.any { it != 0.toByte() })
            assertTrue(file.readText().matches(Regex("[a-f0-9]{32}")))
            val second = SessionMarker.create(dir)
            assertFalse(first.nonce.contentEquals(second.nonce))
            first.close()
            assertEquals(second.nonce.joinToString("") { "%02x".format(it) }, file.readText())
            assertArrayEquals(ByteArray(16), SessionMarker.create(file).nonce)
            second.close()
            assertFalse(file.exists())
        } finally {
            file.delete()
            dir.delete()
        }
    }

    @Test fun localEscapePersistsThroughFocusChangesSettingsAndWakeButNotANewSession() {
        val state = CrownState(19)
        state.accept(command(1, CrownState.RESUME))
        state.configure(true, true)
        assertTrue(state.key(172, true, false, 10))
        assertTrue(state.key(172, true, true, 2_000))
        assertFalse(state.escape(3_009))
        assertTrue(state.escape(3_010))
        assertTrue(state.configure(false, false))
        assertEquals(0, state.report().getInt(4))
        state.accept(command(1, CrownState.RESUME))
        assertTrue(state.paused)
        state.accept(command(2, 18))
        assertEquals(18, state.settings)
        assertTrue(state.paused)
        assertEquals(0x2b203, state.report().getInt(48))
        assertEquals(0, state.requested(true))
        val wake = CrownState(state.settings, state.paused)
        wake.configure(true, true)
        assertFalse(wake.active)
        assertEquals(0, wake.ack)
        wake.accept(command(1, CrownState.RESUME))
        wake.configure(true, true)
        assertTrue(wake.active)
        assertFalse(wake.key(172, false, false, 3_100))
        assertFalse(CrownState(wake.settings).paused)
    }

    @Test fun lostFocusUnbindAndTimeoutReleaseHeldKeysAndStartANewBaseline() {
        assertFalse(CrownState.fresh(1, 0))
        assertFalse(CrownState.fresh(999, 1_000))
        assertTrue(CrownState.fresh(1_249, 1_000))
        assertFalse(CrownState.fresh(1_250, 1_000))
        for ((focus, bound) in listOf(false to true, true to false, false to false)) {
            val state = CrownState(19)
            state.configure(true, true)
            state.turn(5028)
            state.key(172, true, false, 1)
            val down = state.report()
            assertEquals(0x327, down.getInt(4))
            assertEquals(1, down.getInt(12))
            assertTrue(state.configure(focus, bound))
            val lost = state.report()
            assertEquals(if (focus) 4 else 0, lost.getInt(4))
            assertEquals(2, lost.getInt(12))
            assertArrayEquals(ByteArray(32), lost.array().copyOfRange(16, 48))
            assertFalse(state.escape(4000))
            state.configure(true, true)
            assertFalse(state.key(172, false, false, 4001))
            assertEquals(3, state.report().getInt(12))
        }
    }

    @Test fun coalescingKeepsTheZeroBaselineAndShortTapsButDropsAnExpiredEpoch() {
        val state = CrownState(19)
        val outbox = CrownOutbox()
        fun send(reset: Boolean) = outbox.offer(SetupSnapshot(true, true, 0).packet(state, true, null, ByteArray(16)), reset)
        send(state.configure(true, true))
        state.key(172, true, false, 1)
        send(false)
        state.key(172, false, false, 2)
        state.turn(-5028)
        send(false)
        val first = ByteBuffer.wrap(outbox.poll()!!)
        val tap = ByteBuffer.wrap(outbox.poll()!!)
        assertEquals(1, first.getInt(8))
        assertEquals(0L, first.getLong(16))
        assertEquals(0, first.getInt(36))
        assertEquals(3, tap.getInt(8))
        assertEquals(-5028L, tap.getLong(16))
        assertEquals(1, tap.getInt(36))
        assertEquals(0x307, tap.getInt(4))
        assertNull(outbox.poll())
        send(false)
        send(state.configure(false, false))
        assertEquals(0, ByteBuffer.wrap(outbox.poll()!!).getInt(4))
        assertNull(outbox.poll())
    }
}
