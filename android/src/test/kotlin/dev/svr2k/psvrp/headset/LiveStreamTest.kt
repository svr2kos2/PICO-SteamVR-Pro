package dev.svr2k.psvrp.headset

import dev.svr2k.psvrp.headset.protocol.AUX_SIZE
import dev.svr2k.psvrp.headset.protocol.Frame
import dev.svr2k.psvrp.headset.protocol.Gaze
import dev.svr2k.psvrp.headset.protocol.Stream
import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.EOFException
import java.io.File
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketAddress
import java.net.SocketException
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit
import java.nio.ByteBuffer
import org.junit.Assert.*
import org.junit.Test

class LiveStreamTest {
    private fun fixture(file: String) = File(System.getProperty("psvrp.fixtures"), "$file.hex")
        .readText().filterNot(Char::isWhitespace).chunked(2).map { it.toInt(16).toByte() }.toByteArray()

    private val hello = fixture("pvs9")
    private val eyes = fixture("xrf2")
    private val frame = fixture("frm9")
    private val request = Connection("192.168.2.2", STREAM_PORT)
    private val output = ByteArrayOutputStream()
    private val prefix = "PSP3".toByteArray(Charsets.US_ASCII)
    private val quiet = "AUD1".toByteArray() + ByteArray(36)

    private fun video(w: Int, h: Int) =
        hello.copyOf().also { ByteBuffer.wrap(it).putShort(4, w.toShort()).putShort(6, h.toShort()) }

    private fun layout(w: Int, h: Int, inner: Int, outer: Int) = ByteBuffer.allocate(12)
        .put("VID1".toByteArray()).putShort(w.toShort()).putShort(h.toShort())
        .putShort(inner.toShort()).putShort(outer.toShort()).array() + quiet

    private val uniform = hello + layout(1920, 1776, 1000, 1000)
    private val packed = hello + layout(3840, 3552, 1000, 333)
    private fun vid2(legacy: ByteArray, flags: Int) = ByteBuffer.allocate(legacy.size + 4)
        .put(legacy, 0, 36).putInt(24, 0x56494432).putInt(flags).put(quiet).array()

    @Test fun retryUsesTheReplacementAudioSession() {
        fun audio(port: Int) = packed.copyOf().also {
            ByteBuffer.wrap(it).put(40, 3).put(41, 1).putShort(42, port.toShort())
        }
        val peers = ArrayDeque(listOf(Peer(audio(50001)), Peer(audio(50002) + eyes)))
        Startup(request) { peers.removeFirst() }.use {
            assertEquals(50001, it.negotiate().audio?.port)
            val replacement = requireNotNull(it.accept(Probe.optics).audio)
            assertEquals(50002, replacement.port)
            assertTrue(replacement.microphone)
            assertEquals(1, replacement.source.code)
        }
    }
    private fun negotiate(bytes: ByteArray) = request.negotiate(DataInputStream(bytes.inputStream()), output)
    private fun open(bytes: ByteArray) = negotiate(bytes).accept(Probe.optics)

    /** A deterministic socket double, including the wake-up error before our first XRF2 write. */
    private class Peer(bytes: ByteArray, abortWrite: Boolean = false) : Socket() {
        private val source = bytes.inputStream()
        val sent = object : ByteArrayOutputStream() {
            override fun write(b: ByteArray, off: Int, len: Int) {
                if (abortWrite && size() >= 4) throw SocketException("Software caused connection abort")
                super.write(b, off, len)
            }
        }
        var connections = 0
        override fun connect(endpoint: SocketAddress?, timeout: Int) { connections++ }
        override fun setTcpNoDelay(on: Boolean) = Unit
        override fun setSoTimeout(timeout: Int) = Unit
        override fun getInputStream() = source
        override fun getOutputStream() = sent
    }

    @Test fun interruptedProjectionRetriesOnceAndReusesTheOriginalOptics() {
        for (first in listOf(Peer(packed, true), Peer(packed), Peer(packed + eyes.copyOf(27)))) {
            val second = Peer(packed + eyes)
            val peers = ArrayDeque(listOf(first, second))
            Startup(request) { peers.removeFirst() }.use { startup ->
                startup.negotiate()
                var retries = 0
                val stream = startup.accept(Probe.optics) { retries++ }
                assertEquals(1, retries)
                assertTrue(first.isClosed)
                assertSame(second, startup.socket)
                assertArrayEquals(prefix + eyes, second.sent.toByteArray())
                stream.sendPose(Probe.pose)
                assertEquals(4 + 92 + 80, second.sent.size())
                assertThrows(EOFException::class.java) { stream.readFrame() }
                assertThrows(IllegalStateException::class.java) { startup.accept(Probe.optics) }
            }
            assertTrue(second.isClosed)
        }
    }

    @Test fun retryRejectsChangedVideoOrInputBeforeSendingOpticsOrTracking() {
        val changed = packed.copyOf().also { ByteBuffer.wrap(it).putFloat(16, .065f) }
        // Both layouts happen to have the same encoded size.
        for (description in listOf(changed, uniform, vid2(packed, 0))) {
            val replacement = Peer(description + eyes)
            val peers = ArrayDeque(listOf(Peer(packed), replacement))
            Startup(request) { peers.removeFirst() }.use {
                it.negotiate()
                assertThrows(IllegalArgumentException::class.java) { it.accept(Probe.optics) }
                assertArrayEquals(prefix, replacement.sent.toByteArray())
            }
        }
    }

    @Test fun stopsAndMalformedAcknowledgementsNeverReconnect() {
        val end = "END1".toByteArray()
        for (reply in listOf(end, "BAD1".toByteArray())) {
            val only = Peer(uniform + reply)
            val peers = ArrayDeque(listOf(only))
            Startup(request) { peers.removeFirst() }.use {
                it.negotiate()
                if (reply === end) {
                    assertThrows(Stream.HostStopped::class.java) { it.accept(Probe.optics) }
                    assertArrayEquals(prefix, only.sent.toByteArray())
                } else {
                    assertThrows(IllegalArgumentException::class.java) { it.accept(Probe.optics) }
                }
            }
        }
        val peers = ArrayDeque(listOf(Peer(packed + end)))
        Startup(request) { peers.removeFirst() }.use {
            it.negotiate()
            assertThrows(Stream.HostStopped::class.java) { it.awaitPermission(CompletableFuture()) }
        }
        val local = Startup(request) { Peer(packed) }
        local.negotiate()
        local.close()
        assertThrows(Stream.HostStopped::class.java) { local.accept(Probe.optics) }
    }

    @Test(timeout = 10_000) fun loopbackRetriesBeforeAckThenHonorsTheDesktopStop() {
        ServerSocket(0, 2, InetAddress.getByName("127.0.0.1")).use { server ->
            server.soTimeout = 3_000
            val peer = CompletableFuture.runAsync {
                repeat(2) { attempt ->
                    server.accept().use { socket ->
                        socket.soTimeout = 3_000
                        val input = socket.getInputStream()
                        val output = socket.getOutputStream()
                        assertArrayEquals(prefix, input.readNBytes(4))
                        output.write(packed)
                        assertArrayEquals(eyes, input.readNBytes(92))
                        if (attempt == 0) {
                            // Emulate a broken link halfway through the acknowledgement.
                            output.write(eyes, 0, 35)
                        } else {
                            output.write(eyes)
                            assertArrayEquals(Probe.pose.packet(true), input.readNBytes(80))
                            output.write("END1".toByteArray())
                        }
                    }
                }
            }
            Startup(Connection("127.0.0.1", server.localPort)).use { startup ->
                startup.negotiate()
                val original = startup.socket
                var retries = 0
                val stream = startup.accept(Probe.optics) { retries++ }
                assertEquals(1, retries)
                assertNotSame(original, startup.socket)
                assertTrue(original.isClosed)
                stream.sendPose(Probe.pose)
                assertThrows(Stream.HostStopped::class.java) { stream.readFrame() }
            }
            peer.get(4, TimeUnit.SECONDS)
        }
    }

    @Test fun aSecondInterruptedExchangeIsFinal() {
        val peers = ArrayDeque(listOf(Peer(uniform), Peer(uniform)))
        Startup(request) { peers.removeFirst() }.use {
            it.negotiate()
            assertThrows(EOFException::class.java) { it.accept(Probe.optics) }
            assertTrue(peers.isEmpty())
        }
    }

    @Test fun readsVideoBeforeOpticsAndOmitsUnrequestedEyeInput() {
        val offered = negotiate(uniform + eyes)
        assertArrayEquals(prefix, output.toByteArray())
        assertFalse(requireNotNull(offered.layout).foveated)
        val stream = offered.accept(Probe.optics)
        assertArrayEquals(prefix + eyes, output.toByteArray())
        stream.sendPose(Probe.pose, Gaze.sample(Probe.pose.sampleNs, 1f, 0f, 0f, 0f))
        assertArrayEquals(prefix + eyes + fixture("pos1"), output.toByteArray())
    }

    @Test fun inputFlagsControlEyesIndependentlyOfVideoAndMissingSamplesPreserveFraming() {
        val gaze = requireNotNull(Gaze.sample(Probe.pose.sampleNs, 1f, 0f, 0f, 0f))
        val next = Probe.pose.copy(id = 2, sampleNs = Probe.pose.sampleNs + 1)
        val flat = frame.copyOf().also { ByteBuffer.wrap(it).putInt(116, 2) }
        for ((legacy, foveated) in listOf(uniform to false, packed to true)) {
            assertEquals(foveated, requireNotNull(negotiate(legacy).layout).eyeTracking)
            for (flags in 0..1) {
                output.reset()
                val tracking = flags == 1
                val offer = negotiate(vid2(legacy, flags) + eyes + if (foveated) frame else flat)
                val layout = requireNotNull(offer.layout)
                assertEquals(foveated, layout.foveated)
                assertEquals(tracking, layout.eyeTracking)
                val stream = offer.accept(Probe.optics)
                stream.sendPose(Probe.pose, gaze)
                stream.sendPose(next)
                assertArrayEquals(prefix + eyes + Probe.pose.packet(tracking, gaze) +
                    next.packet(tracking), output.toByteArray())
                assertEquals(4 + 92 + 2 * (if (tracking) 80 else 52), output.size())
                assertEquals(!foveated, stream.readFrame().uniform)
            }
        }
    }

    @Test fun unsupportedOrTruncatedInputFlagsFailBeforeMotion() {
        for (flags in listOf(2, 3, Int.MIN_VALUE)) {
            assertThrows(IllegalArgumentException::class.java) { negotiate(vid2(uniform, flags)) }
        }
        assertThrows(EOFException::class.java) { negotiate(vid2(packed, 1).copyOf(39)) }
        assertArrayEquals(prefix.repeatBytes(4), output.toByteArray())
    }

    @Test fun xrf2KeepsActualOffsetsWhilePos1ClampsToTheDesktopRange() {
        val local = Probe.optics
        for ((physical, expected) in listOf(
            .04f to .045f, .044999f to .045f, .045f to .045f, .064f to .064f,
            .085f to .085f, .085001f to .085f, .09f to .085f,
        )) {
            val optics = local.copy(
                left = local.left.copy(eyeToHead = local.left.eyeToHead.copy(x = -physical / 2)),
                right = local.right.copy(eyeToHead = local.right.eyeToHead.copy(x = physical / 2)),
            )
            val xrf = ByteBuffer.wrap(optics.packet())
            assertEquals(physical, xrf.getFloat(64) - xrf.getFloat(20), 0f)
            val pos = Probe.pose.copy(ipd = optics.poseIpd)
            assertEquals(expected, ByteBuffer.wrap(pos.packet()).getFloat(48), 0f)
        }
        for (value in listOf(.044999f, .085001f, Float.NaN)) {
            assertThrows(IllegalArgumentException::class.java) { Probe.pose.copy(ipd = value) }
        }
    }

    @Test fun keepsMeasuredEyeTimeAndRejectsStalePosesWithoutLosingHeadTracking() {
        val values = FloatArray(11).apply { this[7] = 1f }
        val pose = Probe.pose
        val now = pose.sampleNs
        fun packet(sensor: Long): ByteBuffer {
            val gaze = Gaze.tracked(now, sensor, values)
            val bytes = pose.packet(true, gaze)
            assertArrayEquals(fixture("pos1"), bytes.copyOf(52))
            return ByteBuffer.wrap(bytes)
        }
        for (delta in listOf(-150_000_000L, -25_000_000L, 0L, 150_000_000L)) {
            val encoded = packet(now + delta)
            assertEquals(now + delta, encoded.getLong(56))
            assertEquals(1f, encoded.getFloat(64), 0f)
        }
        // No runtime sensor timestamp: use the local observation time for a valid pose.
        assertEquals(now, packet(0).getLong(56))
        for (sensor in listOf(-1L, now - 150_000_001, now + 150_000_001, Long.MAX_VALUE)) {
            val missing = packet(sensor)
            assertEquals(0L, missing.getLong(56))
            assertEquals(0f, missing.getFloat(64), 0f)
            assertEquals(1f, missing.getFloat(76), 0f)
        }
        values[7] = 0f
        assertEquals(0L, packet(0).getLong(56))
    }

    @Test fun gazeKeepsThePoseClockAndInvalidSamplesAlwaysReturnToCenter() {
        val stream = open(packed + eyes)
        val ns = Probe.pose.sampleNs
        fun eye(t: Long, x: Float, w: Float) = ByteBuffer.allocate(28).put("EYE1".toByteArray())
            .putLong(t).putFloat(x).putFloat(0f).putFloat(0f).putFloat(w).array()
        val gaze = Gaze.sample(ns, 1f, 0f, 0f, 0f)
        assertNotNull(gaze)
        stream.sendPose(Probe.pose, gaze)
        val next = Probe.pose.copy(id = 2, sampleNs = ns + 1)
        stream.sendPose(next)
        val invalid = Gaze.sample(ns, Float.NaN, 0f, 0f, 1f)
        assertNull(invalid)
        assertNull(Gaze.sample(ns, 0f, 0f, 0f, 1.002f))
        assertNull(Gaze.sample(0L, 0f, 0f, 0f, 1f))
        assertNull(Gaze.sample(ns, 0f, 0f, 0f, 0f))
        val last = next.copy(id = 3, sampleNs = ns + 2)
        stream.sendPose(last, invalid)
        assertArrayEquals(prefix + eyes + fixture("pos1") + eye(ns, 1f, 0f) +
            next.packet() + eye(0, 0f, 1f) + last.packet() + eye(0, 0f, 1f), output.toByteArray())
    }

    @Test fun acceptsExactExtremesAndSupersampledScales() {
        val min = negotiate(video(720, 336) + layout(960, 888, 750, 250))
        assertEquals(960, min.layout?.renderWidth)
        val max = negotiate(video(7680, 3552) + layout(7680, 7104, 1000, 1000))
        assertEquals(7104, max.layout?.renderHeight)
        assertFalse(requireNotNull(max.layout).foveated)
        assertEquals(2592, negotiate(video(5184, 2400) + layout(2592, 2400, 1000, 1000)).layout?.renderWidth)
        for (scale in 50..400 step 5) {
            fun size(n: Int) = Math.round(n * scale / 800.0).toInt() * 8
            val w = size(1920)
            val h = size(1776)
            for (inner in listOf(750, 751, 879, 900, 1000)) for (outer in listOf(250, 333, 334, 500, 667, 670)) {
                fun packed(n: Int) = Math.round(n * (inner + 3 * outer) / 32000.0).toInt() * 8
                val offer = negotiate(video(2 * minOf(packed(w), 3840), minOf(packed(h), 3552)) +
                    layout(w, h, inner, outer))
                assertTrue(requireNotNull(offer.layout).foveated)
                assertEquals(w, offer.layout.renderWidth)
                assertEquals(h, offer.layout.renderHeight)
            }
        }
    }

    @Test fun acceptsEveryPermilleValueWithoutQuantizingTheShaderDensities() {
        fun verify(inner: Int, outer: Int) {
            fun encoded(n: Int) = Math.round(n * (inner + 3 * outer) / 32000.0).toInt() * 8
            val config = video(2 * encoded(1920), encoded(1776))
            val accepted = requireNotNull(negotiate(config + layout(1920, 1776, inner, outer)).layout)
            assertTrue(accepted.foveated)
            assertEquals(inner, accepted.inner)
            assertEquals(outer, accepted.outer)
        }
        for (inner in 750..1000) verify(inner, 397)
        for (outer in 250..670) verify(863, outer)
    }

    @Test fun packingPrecedesTheIndependentPerAxisLimits() {
        // Minimum density at 400% remains below the encoded cap on both axes.
        val packed = negotiate(video(5760, 2664) + layout(7680, 7104, 750, 250))
        assertEquals(7680, packed.layout?.renderWidth)
        assertEquals(7104, packed.layout?.renderHeight)
        assertEquals(5760, packed.config.width)
        assertEquals(2664, packed.config.height)
        negotiate(video(7680, 1776) + layout(7680, 1776, 1000, 1000))
        negotiate(video(3840, 3552) + layout(1920, 7104, 1000, 1000))
        val full = video(7680, 3552)
        for (bad in listOf(
            layout(7688, 7104, 1000, 1000), layout(7680, 7112, 1000, 1000),
            layout(7679, 7104, 1000, 1000), layout(7680, 7103, 1000, 1000),
            layout(7680, 7104, 749, 670), layout(7680, 7104, 1001, 670),
            layout(7680, 7104, 1000, 671), layout(7680, 7104, 999, 1000),
            layout(7680, 7104, 750, 250),
        )) assertThrows(IllegalArgumentException::class.java) { negotiate(full + bad) }
        // 249 would round to the same encoded dimensions as 250 on a small panel.
        assertThrows(IllegalArgumentException::class.java) {
            negotiate(video(720, 336) + layout(960, 888, 750, 249))
        }
    }

    @Test fun malformedNegotiationNeverReleasesOpticsOrMotion() {
        val vid = layout(1920, 1776, 1000, 1000)
        val malformed = listOf(hello + eyes, video(3839, 1776) + vid, video(3840, 1775) + vid,
            video(3856, 1776) + vid, hello + layout(1920, 1784, 1000, 1000),
            hello + layout(1920, 1776, 900, 1000), hello + layout(3840, 3552, 1000, 350))
        for (bytes in malformed) {
            assertThrows(IllegalArgumentException::class.java) { open(bytes) }
        }
        assertThrows(EOFException::class.java) { open(byteArrayOf()) }
        assertThrows(EOFException::class.java) { open(packed.copyOf(35)) }
        assertArrayEquals(prefix.repeatBytes(malformed.size + 2), output.toByteArray())
    }

    private fun ByteArray.repeatBytes(n: Int) = ByteArray(n * size) { this[it % size] }

    @Test fun mismatchedPackingFlagFailsBeforeDecode() {
        val flat = frame.copyOf().also { ByteBuffer.wrap(it).putInt(116, 2) }
        assertThrows(IllegalArgumentException::class.java) { open(uniform + eyes + frame).readFrame() }
        assertThrows(IllegalArgumentException::class.java) { open(packed + eyes + flat).readFrame() }
    }

    @Test fun metadataFollowsTheSelectedImageAndAcknowledgedEyeOffsets() {
        val accepted = eyes.copyOf()
        ByteBuffer.wrap(accepted).putFloat(4, -1.15f)
        // Different frame, pose and focus coordinates for the next picture.
        val second = frame.copyOf()
        ByteBuffer.wrap(second).putLong(4, 2).putLong(12, 42).putFloat(32, .125f).putInt(80, 180).putInt(92, 216)
        val stream = open(packed + accepted + frame + second)
        val applied = requireNotNull(stream.optics)
        val plane = ByteArray(AUX_SIZE)
        val first = stream.readFrame(plane)
        val queue = SurfaceFrames()
        queue.submit(210, FrameMetadata(first, applied))
        val next = stream.readFrame(plane)
        assertSame(first.auxiliary, next.auxiliary)
        queue.submit(220, FrameMetadata(next, applied))

        // AcquireLatestImage skipped the first image.
        val chosen = queue.latch(220)
        assertEquals(2L, chosen.id)
        assertEquals(42L, chosen.pose.id)
        val native = FloatArray(34)
        chosen.publish(native)
        assertEquals(.125f, native[0], 0f)
        assertEquals(-1.15f, native[7], 0f)
        assertEquals(applied, native.copyOfRange(7, 29).headsetOptics())
        assertArrayEquals(floatArrayOf(180f, 1332f, 1440f, 216f, 0f), native.copyOfRange(29, 34), 0f)
        assertThrows(IllegalStateException::class.java) { queue.latch(210) }
        assertThrows(IllegalStateException::class.java) { queue.latch(220) }
    }

    @Test fun intentionalStopIsDistinctFromTruncatedVideo() {
        val end = "END1".toByteArray()
        val stream = open(packed + eyes + frame + end)
        stream.readFrame()
        assertThrows(Stream.HostStopped::class.java) { stream.readFrame() }
        assertThrows(EOFException::class.java) {
            open(packed + eyes + frame.copyOf(frame.size - 10) + end).readFrame()
        }
    }

    @Test fun packedFrameRemainsPackedAndKeepsIndependentRightEye() {
        val packet = frame.copyOf()
        ByteBuffer.wrap(packet).putInt(88, 900).putInt(92, 1080)
        val stream = open(packed + eyes + packet)
        val received: Frame = stream.readFrame()
        val native = FloatArray(34)
        FrameMetadata(received, requireNotNull(stream.optics)).publish(native)
        assertArrayEquals(floatArrayOf(1440f, 1332f, 900f, 1080f, 0f), native.copyOfRange(29, 34), 0f)
    }
}
