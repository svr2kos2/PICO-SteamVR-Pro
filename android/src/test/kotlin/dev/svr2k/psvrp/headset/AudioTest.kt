package dev.svr2k.psvrp.headset

import dev.svr2k.psvrp.headset.protocol.AudioMode
import dev.svr2k.psvrp.headset.protocol.AudioWire
import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.EOFException
import java.net.Socket
import org.junit.Assert.*
import org.junit.Test

private val audioTestKey = ByteArray(32) { it.toByte() }

class AudioTest {
    private val out = ByteArrayOutputStream()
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
