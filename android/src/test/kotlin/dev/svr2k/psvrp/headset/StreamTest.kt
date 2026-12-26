package dev.svr2k.psvrp.headset

import dev.svr2k.psvrp.headset.protocol.AUX_SIZE
import dev.svr2k.psvrp.headset.protocol.Config
import dev.svr2k.psvrp.headset.protocol.Focus
import dev.svr2k.psvrp.headset.protocol.Frame
import dev.svr2k.psvrp.headset.protocol.Stream
import dev.svr2k.psvrp.headset.protocol.hevcPictureOffset
import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.EOFException
import java.io.File
import java.net.Socket
import java.nio.ByteBuffer
import java.util.zip.DeflaterOutputStream
import org.junit.Assert.*
import org.junit.Test

private fun read(name: String) = File(System.getProperty("psvrp.fixtures"), name).readText()
private fun fixture(name: String) = read("$name.hex").filterNot(Char::isWhitespace).chunked(2)
    .map { it.toInt(16).toByte() }.toByteArray()

private fun ByteArray.rewrite(offset: Int, value: Int) =
    copyOf().also { ByteBuffer.wrap(it).putInt(offset, value) }

private fun compress(data: ByteArray): ByteArray {
    val buffer = ByteArrayOutputStream()
    DeflaterOutputStream(buffer).use { it.write(data) }
    return buffer.toByteArray()
}

private fun checkFrame(frame: Frame) {
    assertEquals(1L, frame.id)
    assertEquals(Probe.pose, frame.pose)
    assertEquals(Focus(1440, 1332), frame.left)
    assertEquals(frame.left, frame.right)
    assertEquals(256, frame.opacity)
    assertNull(frame.plane)
    assertFalse(frame.liveDepth)
    assertFalse(frame.uniform)
    assertFalse(frame.showFocus)
    assertArrayEquals(ByteArray(AUX_SIZE).apply { this[0] = -1 }, frame.auxiliary)
}

class StreamTest {
    private val hello = fixture("pvs9")
    private val ack = fixture("xrf2")
    private val frame = fixture("frm9")
    private val video = frame.copyOfRange(124 + ByteBuffer.wrap(frame).getInt(120), frame.size)
    private val out = ByteArrayOutputStream()

    private fun open(body: ByteArray = frame, prefix: ByteArray = hello + ack): Stream {
        val input = DataInputStream((prefix + body).inputStream())
        return Stream.open(input, out, Probe.optics)
    }

    private fun invalid(body: ByteArray) {
        assertThrows(IllegalArgumentException::class.java) { open(body).readFrame() }
    }

    @Test fun sharedFixturesRoundTrip() {
        assertArrayEquals(ack, Probe.optics.packet())
        assertArrayEquals(fixture("pos1"), Probe.pose.packet())
        val result = Probe.offline(::read)
        assertEquals(Config(3840, 1776, 90, 2, 0f, .064f), result.config)
        checkFrame(result.frame)
        assertArrayEquals(video, result.frame.video)
    }

    @Test fun decoderGetsParameterSetsAndAnIdr() {
        val start = hevcPictureOffset(video)
        assertTrue(start in 1 until video.size)
        assertThrows(IllegalArgumentException::class.java) { hevcPictureOffset(video.copyOf(start)) }
        val idrOnly = video.copyOfRange(start, video.size)
        assertThrows(IllegalArgumentException::class.java) { hevcPictureOffset(idrOnly) }
    }

    @Test fun reconnectUsesAcknowledgedOpticsAndResetsCounters() {
        val other = ack.rewrite(4, (-1.25f).toRawBits())
        val connection = open(prefix = hello + other)
        assertArrayEquals(ack, out.toByteArray())
        assertEquals(-1.25f, connection.optics!!.left.left, 0f)
        connection.sendPose(Probe.pose)
        assertThrows(IllegalArgumentException::class.java) { connection.sendPose(Probe.pose) }
        checkFrame(connection.readFrame())
        open().also { it.sendPose(Probe.pose); checkFrame(it.readFrame()) }
    }

    @Test fun skipIsLegalButRepeatedFrameFails() {
        val third = frame.rewrite(8, 3)
        val stream = open(frame + third + third)
        assertEquals(1, stream.readFrame().id)
        assertEquals(3, stream.readFrame().id)
        assertThrows(IllegalArgumentException::class.java) { stream.readFrame() }
    }

    @Test fun fixedProjectionOmitsOpticsAndRightFocus() {
        val shorter = frame.copyOfRange(0, 88) + frame.copyOfRange(96, frame.size)
        val stream = open(shorter, hello.rewrite(12, 1.15f.toRawBits()))
        assertNull(stream.optics)
        assertEquals(0, out.size())
        val result = stream.readFrame()
        assertNull(result.right)
        assertEquals(256, result.opacity)
        assertArrayEquals(video, result.video)
    }

    @Test fun invalidConfigAndOpticsFailBeforeFrames() {
        for (prefix in listOf(
            hello.rewrite(0, 0), hello.rewrite(4, 0), hello.rewrite(8, 0),
            hello.rewrite(12, (-0f).toRawBits()), hello.rewrite(16, Float.NaN.toRawBits()),
            hello.rewrite(20, 1), hello + ack.rewrite(0, 0), hello + ack.rewrite(4, 0),
            hello + ack.rewrite(20, 0), hello + ack.rewrite(44, 0),
        )) assertThrows(IllegalArgumentException::class.java) { open(prefix = prefix) }
    }

    @Test fun headerAndPayloadLimits() {
        for ((offset, value) in listOf(
            0 to 0, 8 to 0, 28 to 0, 28 to (8 * 1024 * 1024 + 1),
            32 to Float.NaN.toRawBits(), 56 to 0, 60 to 0, 80 to 1, 92 to 2700,
            96 to 257, 112 to 1f.toRawBits(), 116 to 8, 120 to 0, 120 to (4 * 1024 * 1024 + 1),
        )) invalid(frame.rewrite(offset, value).copyOf(124))
        invalid(frame.rewrite(76, 1).rewrite(116, 2))
        invalid(frame.rewrite(frame.size - video.size, 0))
    }

    @Test fun truncatedStreamNeverReturnsPartialFrame() {
        for (size in listOf(0, 4, 122, 124, 125, frame.size - 1)) {
            assertThrows(EOFException::class.java) { open(frame.copyOf(size)).readFrame() }
        }
        assertThrows(EOFException::class.java) { open(byteArrayOf(), hello.copyOf(23)) }
        assertThrows(EOFException::class.java) { open(byteArrayOf(), hello + ack.copyOf(90)) }
    }

    @Test fun rejectBadZlibShortLongOrTrailingPlanes() {
        val valid = compress(ByteArray(AUX_SIZE))
        for (packed in listOf(
            byteArrayOf(3, 3), compress(ByteArray(AUX_SIZE - 1)), compress(ByteArray(AUX_SIZE + 1)),
            valid + 0.toByte(), valid.copyOf(valid.size - 1),
        )) invalid(frame.copyOf(124).rewrite(120, packed.size) + packed + video)
    }

    @Test fun probeOnlyAcceptsPrivateOrLoopbackLiteralAddresses() {
        for (host in listOf("127.0.0.1", "10.0.0.4", "172.31.255.1", "192.168.1.1")) {
            assertEquals(host, Probe.address(host, 37695).address.hostAddress)
        }
        for (host in listOf("example.org", "1.1.1.1", "192.168.1.01", "172.32.0.1", "127.0.0.256")) {
            assertThrows(IllegalArgumentException::class.java) { Probe.address(host, 37695) }
        }
        assertThrows(IllegalArgumentException::class.java) { Probe.address("127.0.0.1", 65536) }
    }
}

/** Explicit integration task only. The ordinary unit suite never needs a host service. */
class RustProbeTest {
    @Test(timeout = 12000) fun exchangeWithRust() {
        val port = requireNotNull(System.getProperty("psvrp.probePort")).toInt()
        val result = Socket().use { Probe.connect(it, Probe.address("127.0.0.1", port)) }
        checkFrame(result.frame)
        val expected = Probe.offline(::read)
        assertEquals(expected.config, result.config)
        assertArrayEquals(expected.frame.video, result.frame.video)
        println("PVS9 / XRF2 / POS1 / FRM9 OK, HEVC " + result.frame.video.size + " bytes")
    }
}
