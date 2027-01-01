package moe.svr.psvrp.headset

import moe.svr.psvrp.headset.protocol.AudioMode
import moe.svr.psvrp.headset.protocol.AudioOffer
import moe.svr.psvrp.headset.protocol.AudioWire
import moe.svr.psvrp.headset.protocol.MicSource
import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.EOFException
import java.net.Socket
import java.nio.ByteBuffer
import org.junit.Assert.*
import org.junit.Test

private val audioTestKey = ByteArray(32) { it.toByte() }

class AudioTest {
    private val out = ByteArrayOutputStream()
    private fun audio(mask: Int, source: Int = 0, port: Int = 50912): ByteArray =
        ByteBuffer.allocate(40).put("AUD1".toByteArray()).put(mask.toByte()).put(source.toByte())
            .putShort(port.toShort()).put(audioTestKey).array()

    private fun parse(bytes: ByteArray) = AudioOffer.read(DataInputStream(bytes.inputStream()))

    @Test fun visibleOverlayKeepsMicOnlyAfterFocusAndUntilHidden() {
        val startup = MicGate(resumed = true).presentation(XrPresentation.VISIBLE)
        assertFalse(startup.open)
        val live = startup.presentation(XrPresentation.FOCUSED)
        val menu = live.presentation(XrPresentation.VISIBLE)
        assertEquals(live, menu)
        assertTrue(menu.open)
        assertFalse(menu.copy(resumed = false).open)
        val hidden = menu.presentation(XrPresentation.HIDDEN)
        assertFalse(hidden.open)
        assertFalse(hidden.presentation(XrPresentation.VISIBLE).open)
        assertTrue(hidden.presentation(XrPresentation.FOCUSED).open)
    }

    @Test fun muteSurvivesFocusChangesAndUnmuteDoesNotGrantFocus() {
        val live = MicGate(resumed = true).presentation(XrPresentation.FOCUSED)
        assertTrue(live.open)
        val muted = live.copy(muted = true)
        assertFalse(muted.open)
        assertFalse(muted.presentation(XrPresentation.VISIBLE).presentation(XrPresentation.FOCUSED).open)
        assertFalse(muted.copy(resumed = false, muted = false).open)
        assertFalse(muted.presentation(XrPresentation.HIDDEN).copy(muted = false).open)
        assertFalse(MicGate().open)
        assertTrue(muted.copy(muted = false).open)
    }

    @Test fun microphoneConsentIsOneTimeAndBoundToTheTarget() {
        val host = "192.168.1.2"
        assertFalse(MicConsent.consume(host, 9944, null))
        val id = MicConsent.grant(host, 9944)
        assertTrue(MicConsent.consume(host, 9944, id))
        assertFalse(MicConsent.consume(host, 9944, id))
        assertFalse(MicConsent.consume("192.168.1.3", 9944, MicConsent.grant(host, 9944)))
        assertFalse(MicConsent.consume(host, 9945, MicConsent.grant(host, 9944)))
    }

    @Test fun readsAllDesktopPresetsAndRejectsMalformedOffers() {
        val modes = listOf(MicSource.UNPROCESSED, MicSource.VOICE_COMMUNICATION,
            MicSource.VOICE_RECOGNITION, MicSource.MIC)
        for ((code, source) in modes.withIndex()) {
            val offer = parse(audio(3, code))
            assertEquals(50912, offer.port)
            assertEquals(source, offer.source)
            assertTrue(offer.microphone)
        }
        assertFalse(parse(audio(1)).microphone)
        assertEquals(0, parse(audio(0, port = 0)).mask)
        for (bad in listOf(audio(1, port = 0), audio(0), audio(4), audio(1, 4),
            audio(3).also { it[0] = 0 })) {
            assertThrows(IllegalArgumentException::class.java) { parse(bad) }
        }
        assertThrows(EOFException::class.java) { parse(audio(1).copyOf(39)) }
    }

    @Test fun handshakeOnlyAcceptsDirectionsApprovedByBothPeersAndTheUser() {
        for (video in 1..3) for (user in 0..3) for (server in 1..3) {
            out.reset()
            val hello = "PSA1".toByteArray() + ByteArray(16) + server.toByte()
            val expected = video and user and server
            val start = { parse(audio(video)).connect(DataInputStream(hello.inputStream()), out, user) }
            if (expected == 0) {
                assertNull(start())
                assertEquals(0, out.size())
            } else {
                // Fake server closes before returning its proof.
                assertThrows(EOFException::class.java) { start() }
                assertEquals(49, out.size())
                assertEquals(expected, out.toByteArray()[16].toInt())
            }
        }
    }

    private fun open(offer: Int, mode: AudioMode, proof: ByteArray = ByteArray(32)) {
        val packet = "PSA1".toByteArray() + ByteArray(16) + offer.toByte() + proof
        AudioWire.open(DataInputStream(packet.inputStream()), out, audioTestKey, mode)
    }

    @Test fun fixedSizeBlocksAndEmptyHeartbeats() {
        assertEquals(1920, AudioMode.PLAYBACK.downlinkBytes)
        assertEquals(0, AudioMode.PLAYBACK.uplinkBytes)
        assertEquals(0, AudioMode.MICROPHONE.downlinkBytes)
        assertEquals(960, AudioMode.MICROPHONE.uplinkBytes)
        assertEquals(1920, AudioMode.DUPLEX.downlinkBytes)
        assertEquals(960, AudioMode.DUPLEX.uplinkBytes)
    }

    @Test fun unavailableModesFailBeforeWriting() {
        assertThrows(IllegalArgumentException::class.java) { open(1, AudioMode.MICROPHONE) }
        assertThrows(IllegalArgumentException::class.java) { open(2, AudioMode.DUPLEX) }
        assertThrows(IllegalArgumentException::class.java) { open(7, AudioMode.PLAYBACK) }
        assertEquals(0, out.size())
    }

    @Test fun missingOrInvalidProofFails() {
        assertThrows(EOFException::class.java) { open(3, AudioMode.PLAYBACK, ByteArray(31)) }
        assertEquals(49, out.size())
        assertEquals(1, out.toByteArray()[16].toInt())
        out.reset()
        assertThrows(IllegalArgumentException::class.java) { open(3, AudioMode.DUPLEX) }
        assertEquals(49, out.size())
        assertEquals(3, out.toByteArray()[16].toInt())
    }
}

/** Explicit loopback test. No Android audio API or capture permission is involved. */
class RustAudioProbeTest {
    @Test(timeout = 30000) fun exchangeAllModes() {
        val port = requireNotNull(System.getProperty("psvrp.audioProbePort")).toInt()
        for (mode in AudioMode.entries) {
            Socket().use { socket ->
                socket.soTimeout = 5_000
                socket.tcpNoDelay = true
                socket.connect(Probe.address("127.0.0.1", port), 3_000)
                val input = DataInputStream(socket.getInputStream())
                val wire = AudioWire.open(input, socket.getOutputStream(), audioTestKey, mode)
                assertArrayEquals(ByteArray(mode.downlinkBytes), wire.readDownlink())
                assertThrows(IllegalArgumentException::class.java) { wire.sendUplink(ByteArray(1)) }
                wire.sendUplink(ByteArray(mode.uplinkBytes))
                assertEquals("Unexpected data after PSA1 test frame", -1, input.read())
                println("PSA1 " + mode.name + " OK, down " + mode.downlinkBytes + ", up " + mode.uplinkBytes)
            }
        }
    }
}
