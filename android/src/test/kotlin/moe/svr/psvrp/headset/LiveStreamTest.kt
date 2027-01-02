package moe.svr.psvrp.headset

import moe.svr.psvrp.headset.protocol.AUX_SIZE
import moe.svr.psvrp.headset.protocol.AnchorReport
import moe.svr.psvrp.headset.protocol.AnchorRequest
import moe.svr.psvrp.headset.protocol.AnchorAck
import moe.svr.psvrp.headset.protocol.AnchorCatalog
import moe.svr.psvrp.headset.protocol.AnchorProfile
import moe.svr.psvrp.headset.protocol.AnchorWrite
import moe.svr.psvrp.headset.protocol.Controls
import moe.svr.psvrp.headset.protocol.Frame
import moe.svr.psvrp.headset.protocol.Face
import moe.svr.psvrp.headset.protocol.Gaze
import moe.svr.psvrp.headset.protocol.Hands
import moe.svr.psvrp.headset.protocol.MAX_VIDEO
import moe.svr.psvrp.headset.protocol.Stream
import moe.svr.psvrp.headset.protocol.VideoCodec
import moe.svr.psvrp.headset.protocol.VisibleAnchor
import moe.svr.psvrp.headset.protocol.stereoSplit
import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.EOFException
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketAddress
import java.net.SocketException
import java.net.SocketTimeoutException
import java.util.UUID
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.zip.DeflaterOutputStream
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
    private val prefix = Stream.Features().packet()
    private val hevcPrefix = Stream.Features(dualHevc = true).packet()
    private val spatialPeer = Stream.Features(spatialOptions = true, controls = true, hands = true)
    private val launcher = spatialPeer.copy(dualHevc = true, setup = true, face = true, floor = true, telemetry = true)
    private val quiet = "AUD1".toByteArray() + ByteArray(36)

    private fun video(w: Int, h: Int) =
        hello.copyOf().also { ByteBuffer.wrap(it).putShort(4, w.toShort()).putShort(6, h.toShort()) }

    private fun vid4(height: Int = 3136, width: Int = 2176, render: Int = 5184, outer: Int = 400, flags: Int = 1) =
        video(width, height) + ByteBuffer.allocate(16).put("VID4".toByteArray())
            .putShort(render.toShort()).putShort(render.toShort()).putShort(1000).putShort(outer.toShort())
            .putInt(flags).array() + quiet
    private fun resize(next: ByteArray) = "CFG1".toByteArray() + next.copyOf(40)
    private fun ready(render: Int) = ByteBuffer.allocate(8).put("RDY1".toByteArray()).putInt(render).array()
    private val avcLeft = byteArrayOf(0, 0, 0, 1, 0x67, 3, 0, 0, 1, 0x68, 7, 0, 0, 1, 0x65, 5)
    private val avcRight = byteArrayOf(0, 0, 1, 0x41, 9)
    // Synthetic HEVC NAL headers. Alternate 3-byte and 4-byte Annex B start codes.
    private fun hevc(vararg kinds: Int) = ByteArrayOutputStream().apply {
        for ((i, kind) in kinds.withIndex()) {
            if (i % 2 == 0) write(0)
            write(byteArrayOf(0, 0, 1, (kind shl 1).toByte(), 1, 42))
        }
    }.toByteArray()
    private val hevcLeft = hevc(35, 32, 33, 34, 39, 19)
    private val hevcRight = hevc(32, 33, 34, 20)
    private fun stereoPayload(left: ByteArray = avcLeft, right: ByteArray = avcLeft) =
        left + right + ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(left.size).array()
    private fun stereoFrame(id: Long = 1, payload: ByteArray = stereoPayload()): ByteArray {
        val oldSize = ByteBuffer.wrap(frame).getInt(28)
        val header = frame.copyOf(frame.size - oldSize)
        ByteBuffer.wrap(header).putLong(4, id).putInt(28, payload.size)
            .putInt(80, 1527).putInt(84, 3652).putInt(88, 2577).putInt(92, 2602).putInt(116, 8)
        return header + payload
    }

    @Test fun retryUsesTheReplacementAudioSession() {
        fun audio(port: Int) = vid4().also {
            ByteBuffer.wrap(it).put(44, 3).put(45, 1).putShort(46, port.toShort())
        }
        val peers = ArrayDeque(listOf(Peer(audio(50001)), Peer(audio(50002) + eyes)))
        Startup(request) { peers.removeFirst() }.use {
            assertEquals(50001, it.negotiate(Stream.Features()).audio?.port)
            val replacement = requireNotNull(it.accept(Probe.optics).audio)
            assertEquals(50002, replacement.port)
            assertTrue(replacement.microphone)
            assertEquals(1, replacement.source.code)
        }
    }
    private fun negotiate(bytes: ByteArray) =
        request.negotiate(DataInputStream(bytes.inputStream()), output, Stream.Features())
    private fun negotiateHevc(bytes: ByteArray) =
        request.negotiate(DataInputStream(bytes.inputStream()), output, Stream.Features(dualHevc = true))
    private fun open(bytes: ByteArray) = negotiate(bytes).accept(Probe.optics)

    /** A deterministic socket double, including the wake-up error before our first XRF2 write. */
    private inner class Peer(reply: ByteArray, abortWrite: Boolean = false, readFailure: IOException? = null) : Socket() {
        private val bytes = if (reply.take(4) == hello.take(4)) resume + sessionId + reply else reply
        private val source = if (readFailure == null) bytes.inputStream() else object : InputStream() {
            override fun read(): Int = throw readFailure
        }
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

    private val newSession = "NEW1".toByteArray()
    private val resume = "RSM1".toByteArray()
    private val resumed = "OKR1".toByteArray()
    private val sessionId = ByteArray(16) { (it * 17).toByte() }

    @Test fun oneHandshakeAndNoDowngradeOnDisconnect() {
        val full = launcher.copy(dualAv1=true, tenBit=true, expandedPlanar=true)
        assertArrayEquals("PSV1".toByteArray() + byteArrayOf(0,0,7,-1), full.packet())
        for (bytes in listOf(byteArrayOf(), resume + sessionId)) {
            val peer = Peer(bytes)
            val peers = ArrayDeque(listOf(peer))
            Startup(request) { peers.removeFirst() }.use {
                assertThrows(EOFException::class.java) { it.negotiate(full) }
                assertArrayEquals(if (bytes.isEmpty()) newSession else newSession + full.packet(),peer.sent.toByteArray())
            }
        }
    }

    @Test fun failedOrStoppedSessionHandshakeNeverSendsTrackingOrFallsBack() {
        fun rejected(bytes: ByteArray, id: ByteArray?, error: Class<out Exception>) {
            val peer = Peer(bytes)
            val only = ArrayDeque(listOf(peer))
            Startup(request) { only.removeFirst() }.use {
                assertThrows(error) { it.negotiate(Stream.Features(hands = true, controls = true), id) }
                assertArrayEquals(if (id == null) newSession else resume + id, peer.sent.toByteArray())
                assertNull(it.resumeId)
            }
        }
        for (id in listOf(null, sessionId)) {
            rejected("END1".toByteArray(), id, Stream.HostStopped::class.java)
            rejected("BAD1".toByteArray(), id, IllegalArgumentException::class.java)
            rejected("R".toByteArray(), id, EOFException::class.java)
        }
        rejected(resume + sessionId.copyOf(15), null, EOFException::class.java)
        rejected(resume + ByteArray(16), null, IllegalArgumentException::class.java)
        rejected(resumed, null, IllegalArgumentException::class.java)
        rejected(byteArrayOf(), sessionId, EOFException::class.java)
        rejected(resume + sessionId, sessionId, IllegalArgumentException::class.java)
        for (invalid in listOf(ByteArray(16), sessionId.copyOf(15), sessionId.copyOf(17))) {
            val peer = Peer(resumed)
            Startup(request) { peer }.use {
                assertThrows(IllegalArgumentException::class.java) { it.negotiate(Stream.Features(hands = true, controls = true), invalid) }
                assertEquals(0, peer.sent.size())
            }
        }
    }

    @Test fun wakeUpAbortsIfTheHostStopsBeforeTheReplacementProjection() {
        val first = Peer(resumed + vid4() + spatial(1))
        val stopped = Peer("END1".toByteArray())
        val peers = ArrayDeque(listOf(first, stopped))
        Startup(request) { peers.removeFirst() }.use {
            assertTrue(it.negotiate(Stream.Features(hands = true, controls = true, spatialOptions = true), sessionId).anchors)
            assertThrows(Stream.HostStopped::class.java) { it.accept(Probe.optics) }
            assertArrayEquals(resume + sessionId, stopped.sent.toByteArray())
            assertNull(it.resumeId)
        }
    }

    private fun ctl(mask: Int, pass: Float = 1f, alpha: Float = .4f, volume: Float = .25f,
                    brightness: Float = .8f, mute: Float = 0f) =
        ByteBuffer.allocate(28).put("CTL1".toByteArray()).order(ByteOrder.LITTLE_ENDIAN)
            .putInt(mask).putFloat(pass).putFloat(alpha).putFloat(volume).putFloat(brightness)
            .putFloat(mute).array()

    @Test fun sessionControlsWorkBeforeResizeWithOrWithoutHandPermission() {
        for (dual in listOf(false, true)) for (hands in listOf(false, true)) {
            val idr = if (dual) stereoPayload(hevcLeft, hevcRight) else stereoPayload(avcLeft, avcLeft)
            val small = stereoFrame(2, idr).also {
                ByteBuffer.wrap(it).putInt(80, 504).putInt(84, 1224).putInt(88, 859).putInt(92, 869)
            }
            val flags = if (dual) 3 else 1
            val peer = Peer(vid4(flags = flags) + eyes + ctl(31) + stereoFrame(1, idr) +
                ctl(16, mute = 1f) + resize(vid4(1408, 896, 1728, 600, flags)) + ctl(1, pass = 0f) + small)
            Startup(request) { peer }.use { startup ->
                val offer = startup.negotiate(Stream.Features(hands = true, controls = true, dualHevc = dual))
                val stream = startup.accept(Probe.optics, peripheralVrs = dual, handsReady = hands)
                val tag = (if (hands) "XRH" else "XRD") + if (dual) "1" else "0"
                assertArrayEquals(newSession + offer.features!!.packet() + tag.toByteArray(), peer.sent.toByteArray().copyOf(16))
                val changes = mutableListOf<Controls>()
                val update: (Controls) -> Unit = { changes.add(it) }
                assertEquals(1L, stream.readLiveFrame(update).id)
                assertEquals(listOf(Controls(true, .4f, .25f, .8f, false)), changes)
                val next = stream.readLiveFrame(update) { _, layout ->
                    assertEquals(1728, layout.renderWidth)
                    assertEquals(Controls(null, null, null, null, true), changes.last())
                }
                assertEquals(2L, next.id)
                assertEquals(Controls(false, null, null, null, null), changes.last())
                assertEquals(3, changes.size)
                assertArrayEquals(ready(1728), peer.sent.toByteArray().takeLast(8).toByteArray())
            }
        }
    }

    @Test fun anchorConsentIsIndependentAndSingleUseForTheChosenComputer() {
        val host = "192.168.2.2"
        val first = AnchorConsent.grant(host, 9944)
        assertFalse(MicConsent.consume(host, 9944, first))
        assertTrue(AnchorConsent.consume(host, 9944, first))
        assertFalse(AnchorConsent.consume(host, 9944, first))
        assertFalse(AnchorConsent.consume("192.168.2.3", 9944, AnchorConsent.grant(host, 9944)))
        assertFalse(AnchorConsent.consume(host, 9945, AnchorConsent.grant(host, 9944)))
    }

    @Test fun untrackedAnchorNeverCarriesThePreviousLocation() {
        val installation = UUID.randomUUID()
        val pose = floatArrayOf(0f, 0f, 0f, 0f, 0f, 0f, 1f).transform()
        val visible = VisibleAnchor(UUID.randomUUID(), pose)
        val located = AnchorReport(1, 3, installation, listOf(visible))
        assertTrue(located.canPreview(visible.id))
        assertFalse(located.canPreview(UUID.randomUUID()))
        assertFalse(AnchorReport(1, 3, installation, listOf(visible), 1, 1).canPreview(visible.id))
        for (state in listOf(0, 2, 4)) {
            assertFalse(AnchorReport(state, 3, installation).canPreview(visible.id))
            val bytes = AnchorReport(state, 3, installation).bytes()
            assertEquals(state, ByteBuffer.wrap(bytes).getInt(4))
            assertEquals(56, bytes.size)
            assertArrayEquals(ByteArray(28), bytes.copyOfRange(28, 56))
            assertThrows(IllegalArgumentException::class.java) {
                AnchorReport(state, 3, installation, listOf(visible))
            }
        }
        assertThrows(IllegalArgumentException::class.java) { AnchorReport(3, 3, installation) }
        assertThrows(IllegalArgumentException::class.java) { AnchorReport(1, 3, installation) }
        assertThrows(IllegalArgumentException::class.java) { AnchorReport(0, 0, installation) }
        assertThrows(IllegalArgumentException::class.java) { AnchorReport(0, 1, UUID(0, 0)) }
        assertThrows(IllegalArgumentException::class.java) { AnchorReport(1, 3, installation, listOf(visible, visible)) }
        val many = List(129) { VisibleAnchor(UUID(1, it.toLong()), pose) }
        assertEquals(56 + 128 * 44, AnchorReport(1, 3, installation, many.take(128)).bytes().size)
        assertThrows(IllegalArgumentException::class.java) { AnchorReport(1, 3, installation, many) }
    }

    @Test fun persistenceIsIndependentOfTracking() {
        val installation = UUID.randomUUID()
        val id = UUID.randomUUID()
        for (result in 1..4) {
            val created = if (result == 2) id else null
            val packet = AnchorReport(0, 1, installation, emptyList(), 9, result, created).bytes()
            assertEquals(9, ByteBuffer.wrap(packet).getInt(28))
            assertEquals(result, ByteBuffer.wrap(packet).getInt(32))
            assertEquals(created ?: UUID(0, 0), packet.anchorId(36))
            assertEquals(0, ByteBuffer.wrap(packet).getInt(52))
            assertThrows(IllegalArgumentException::class.java) {
                AnchorReport(0, 1, installation, emptyList(), 0, result, created)
            }
            assertThrows(IllegalArgumentException::class.java) {
                AnchorReport(0, 1, installation, emptyList(), 9, result, if (created == null) id else null)
            }
        }
    }

    private fun spatial(flag: Int) = ByteBuffer.allocate(8).put("XAS1".toByteArray()).putInt(flag).array()
    private fun faceSwitch(flag: Int) = ByteBuffer.allocate(8).put("XFS1".toByteArray()).putInt(flag).array()
    private fun facePolicy(v: Stream.Features) = if (v.face) faceSwitch(0) else byteArrayOf()

    @Test fun faceHandshakeAndCaptureAcknowledgementFollowPoseAndOptionalHands() {
        val live = faceSwitch(1) + stereoFrame(1, stereoPayload(avcLeft, avcLeft)) +
            faceSwitch(0) + stereoFrame(2) + faceSwitch(1) + stereoFrame(3)
        val input = DataInputStream((vid4() + spatial(2) + faceSwitch(0) + eyes + live).inputStream())
        val offer = request.negotiate(input, output, spatialPeer.copy(setup=true,face=true))
        val stream = offer.accept(Probe.optics, handsReady = true)
        val hands = Hands.snapshot(0, 0, FloatArray(366))
        val initial = fixture("xhi2")
        output.reset()
        stream.sendPose(Probe.pose, hands = hands, initial = initial, face = Face.snapshot(stream.faceEpoch, 0, null))
        assertArrayEquals(Probe.pose.packet(true) + initial, output.toByteArray())

        val values = FloatArray(54) { it / 54f }.also { it[0] = -17f; it[1] = 28f }
        fun checkPose(id: Long, captured: Face?, expected: Int?, withHands: Boolean = false) {
            val pose = Probe.pose.copy(id = id, sampleNs = 1_000_000_000 + id)
            output.reset()
            stream.sendPose(pose, hands = hands, face = captured)
            val packet = pose.packet(true, hands = if (withHands) hands else null)
            val report = if (expected == null) byteArrayOf() else ByteBuffer.allocate(232).apply {
                put("XFC2".toByteArray()).putInt(expected).putLong(pose.sampleNs)
                if (expected == 15) values.forEach { putFloat(it) }
            }.array()
            assertArrayEquals(packet + report, output.toByteArray())
        }
        val disabled = Face.snapshot(stream.faceEpoch, 7, values)
        checkPose(2, disabled, 0, withHands = true)
        checkPose(3, disabled, null)
        stream.readLiveFrame()
        val jni = values.copyOf()
        val first = Face.snapshot(stream.faceEpoch, 7, jni)
        jni.fill(0f)
        checkPose(4, first, 15)
        for ((id, status) in listOf(16, 32, 64).withIndex()) {
            checkPose(id + 5L, Face.snapshot(stream.faceEpoch, status or 7, values), status or 8)
        }
        stream.readLiveFrame()
        checkPose(8, first, null) // stale in-flight frame
        checkPose(9, Face.snapshot(stream.faceEpoch, 0, null), 0)
        stream.readLiveFrame()
        checkPose(10, first, null) // re-enabled, but the old generation is still invalid
        checkPose(11, Face.snapshot(stream.faceEpoch, 7, values), 15)
    }

    @Test fun faceRejectsInvalidOrPartialControlsAndRespectsProjectionRetry() {
        val offer = vid4() + spatial(2)
        val truncated = faceSwitch(1).copyOf(7)
        for (invalid in listOf(truncated, faceSwitch(-1), faceSwitch(2))) {
            val reason = if (invalid.size == 7) EOFException::class.java else IllegalArgumentException::class.java
            fun negotiate(tail: ByteArray) = request.negotiate(DataInputStream((offer + tail).inputStream()),
                output, spatialPeer.copy(setup=true,face=true,dualHevc=true))
            assertThrows(reason) { negotiate(invalid) }
            val stream = negotiate(faceSwitch(1) + eyes + invalid).accept(Probe.optics)
            stream.sendPose(Probe.pose, initial = fixture("xhi2"))
            assertThrows(reason) { stream.readLiveFrame() }
        }
        val first = Peer(resumed + offer + faceSwitch(1))
        val second = Peer(resumed + offer + faceSwitch(0) + eyes)
        val peers = ArrayDeque(listOf(first, second))
        Startup(request) { peers.removeFirst() }.use {
            it.negotiate(Stream.Features(hands = true, controls = true, dualHevc = true, spatialOptions = true, setup = true, face = true), sessionId)
            assertEquals(2, it.accept(Probe.optics).faceEpoch)
            assertArrayEquals(first.sent.toByteArray(), second.sent.toByteArray())
        }
    }

    @Test fun headsetRequiresCurrentSnapshotAndCommand() {
        val peer = Peer(vid4() + eyes + fixture("xhc2") + stereoFrame())
        Startup(request) { peer }.use {
            it.negotiate(Stream.Features(setup = true))
            val stream = it.accept(Probe.optics)
            assertThrows(IllegalArgumentException::class.java) { stream.sendPose(Probe.pose) }
            stream.sendPose(Probe.pose, initial = fixture("xhi2"))
            var seen = false
            stream.readLiveFrame(onCrown = { _ -> seen = true })
            assertTrue(seen)
        }
    }

    @Test fun setupRejectsOldAndUnrecognizedCommandsEvenWhenInputIsAllowed() {
        for (invalid in listOf(fixture("xhc2").apply { this[3] = 49 }, ByteBuffer.wrap(fixture("xhc2")).putInt(4, 64 + 36).array())) {
            val peer = Peer(vid4() + spatial(0) + eyes + invalid)
            Startup(request) { peer }.use { startup ->
                startup.negotiate(Stream.Features(hands = true, controls = true, spatialOptions = true, setup = true))
                val stream = startup.accept(Probe.optics)
                assertThrows(IllegalArgumentException::class.java) { stream.readLiveFrame(onCrown = { fail() }) }
            }
        }
    }

    private fun create(id: Int) = ByteBuffer.allocate(8).put("XAC1".toByteArray()).putInt(id).array()
    private fun preview(id: UUID) = ByteBuffer.allocate(20).put("XAP1".toByteArray())
        .putLong(id.mostSignificantBits).putLong(id.leastSignificantBits).array()

    private fun xsp(left: Int, body: ByteArray): ByteArray =
        ByteBuffer.allocate(8).put("XSP1".toByteArray()).putInt(left).array() + body

    private fun pipelinePeer(tail: ByteArray, run: (Stream, Peer) -> Unit) {
        val first = stereoFrame(1, stereoPayload(avcLeft, avcLeft))
        val peer = Peer(resumed + vid4() + spatial(1) + facePolicy(launcher) + eyes +
            xsp(avcLeft.size, first) + tail)
        Startup(request) { peer }.use {
            it.negotiate(Stream.Features(hands = true, controls = true, dualHevc = true, spatialOptions = true, setup = true, face = true, floor = true, telemetry = true), sessionId)
            val stream = it.accept(Probe.optics)
            stream.sendPose(Probe.pose, initial = fixture("xhi2"))
            assertEquals(1L, stream.readLiveFrame(onLeft = { fail("startup IDR must be atomic") }).id)
            run(stream, peer)
        }
    }

    @Test fun xspEarlyLeftCanDrainBeforeRightArrivesAndSurvivesCodecSwitch() {
        val largeRight = avcRight + ByteArray(192 * 1024) { 42 }
        val payload = stereoPayload(avcRight, largeRight)
        val avc = xsp(avcRight.size, stereoFrame(2, payload))
        val hevcIdr = xsp(hevcLeft.size, stereoFrame(3, stereoPayload(hevcLeft, hevcRight)))
        val next = stereoPayload(hevc(1), hevc(0))
        val hevcPacket = xsp(hevc(1).size, stereoFrame(4, next))
        val tail = resize(vid4(flags = 3)) + hevcIdr + hevcPacket + stereoFrame(5, next)
        pipelinePeer(avc + tail) { stream, peer ->
            val frames = SurfaceFrames()
            val outputs = StereoOutputs(frames, null)
            val received = stream.readLiveFrame(onLeft = { partial ->
                // Even after 64 KiB socket read-ahead, right bytes are still on the wire.
                assertTrue(peer.getInputStream().available() > tail.size)
                assertArrayEquals(avcRight, partial.video.copyOf(partial.leftBytes))
                outputs.beginLeft(123, partial)
                outputs.entering(0, 123, 123_000)
                outputs.dequeued(0, 123, 200_000)
                assertEquals(0L, outputs.released(0, 123, 200_001, 200_002))
                assertEquals(0, frames.pendingCount())
            })
            assertArrayEquals(payload, received.video)
            val metadata = FrameMetadata(received, Probe.optics, receivedNs = 210_000)
            assertEquals(123L, outputs.finishLeft(received, metadata))
            outputs.entering(1, 123, 215_000)
            outputs.dequeued(1, 123, 235_000)
            assertEquals(1L, outputs.released(1, 123, 235_001, 235_002))
            assertSame(metadata, frames.latch(123))
            assertEquals(77, metadata.decodedLeftUs)
            assertEquals(20, metadata.decodedRightUs)
            assertEquals(35, metadata.outputSkewUs)

            assertEquals(3L, stream.readLiveFrame(onLeft = { fail("must validate both IDRs") }) { _, layout ->
                assertEquals(VideoCodec.HEVC, layout.codec)
            }.id)
            val second = stream.readLiveFrame(onLeft = { outputs.beginLeft(124, it) })
            assertArrayEquals(next, second.video)
            assertEquals(124L, outputs.finishLeft(second, FrameMetadata(second, Probe.optics)))
            outputs.dequeued(1, 124, 300_000)
            outputs.dequeued(0, 124, 301_000)
            assertEquals(4L, frames.latch(124).id)
            assertEquals(5L, stream.readLiveFrame(onLeft = { fail("plain FRM9") }).id)
        }
    }

    @Test fun xspPartialInputDoesNotCountAsANewerCompletePair() {
        val payload = stereoPayload(avcRight, avcRight)
        pipelinePeer(stereoFrame(2, payload) + xsp(avcRight.size, stereoFrame(3, payload))) { stream, _ ->
            val frames = SurfaceFrames()
            val outputs = StereoOutputs(frames, null)
            val first = FrameMetadata(stream.readLiveFrame(), Probe.optics, receivedNs = 99_000)
            outputs.queue(100, first)
            outputs.entering(0, 100, 100_000)
            outputs.entering(1, 100, 101_000)
            outputs.dequeued(0, 100, 120_000)
            stream.readLiveFrame(onLeft = {
                outputs.beginLeft(125, it)
                outputs.entering(0, 125, 125_000)
                outputs.dequeued(1, 100, 145_000)
                assertEquals(0, first.backlog)
                assertEquals(25, first.outputSkewUs)
            })
            assertEquals(44, first.decodedRightUs)
        }
    }

    @Test fun xspRejectsMalformedOrTruncatedPairsAndLegacySenders() {
        val second = stereoFrame(2)
        val packet = xsp(avcLeft.size, second)
        for (bad in listOf(xsp(-1, second), xsp(Int.MAX_VALUE, second), xsp(4, second),
            xsp(avcLeft.size, stereoFrame(2, stereoPayload(ByteArray(avcLeft.size), avcRight))))) {
            pipelinePeer(bad) { stream, _ ->
                assertThrows(IllegalArgumentException::class.java) {
                    stream.readLiveFrame(onLeft = { fail("bad left must not be queued") })
                }
            }
        }
        val malformed = packet.copyOf().also { it[it.lastIndex] = 1 }
        val truncated = packet.copyOf(packet.size - avcRight.size - 4)
        for (bad in listOf(malformed, truncated)) pipelinePeer(bad) { stream, _ ->
            val frames = SurfaceFrames()
            val outputs = StereoOutputs(frames, null)
            var started = false
            val failure = if (bad === truncated) EOFException::class.java else IllegalArgumentException::class.java
            assertThrows(failure) {
                stream.readLiveFrame(onLeft = {
                    outputs.beginLeft(123, it)
                    outputs.dequeued(0, 123, 123_000)
                    started = true
                })
            }
            assertTrue(started)
            assertEquals(0, frames.pendingCount())
        }
        val old = negotiateHevc(vid4() + eyes + packet).accept(Probe.optics)
        assertThrows(IllegalArgumentException::class.java) { old.readLiveFrame(onLeft = { fail() }) }
    }

    @Test(timeout = 5000) fun opaqueControlWaitsForInitialPosePublication() {
        val command = ByteBuffer.allocate(8).putInt(0x584c4231).putInt(1).array()
        val input = vid4() + spatial(1) + facePolicy(launcher) + eyes +
            command + stereoFrame(1, stereoPayload(avcLeft, avcLeft))
        val peer = Peer(resumed + input)
        Startup(request) { peer }.use {
            it.negotiate(Stream.Features(hands = true, controls = true, dualHevc = true, spatialOptions = true, setup = true, face = true, floor = true, telemetry = true), sessionId)
            val stream = it.accept(Probe.optics)
            // Hold the sender monitor while the reader handles a fast PC reply.
            val read = java.util.concurrent.FutureTask { stream.readLiveFrame() }
            val reader = Thread(read).apply { isDaemon = true }
            synchronized(stream) {
                reader.start()
                val deadline = System.nanoTime() + 2_000_000_000L
                while (reader.state != Thread.State.BLOCKED && !read.isDone && System.nanoTime() < deadline)
                    Thread.sleep(1)
                assertEquals(Thread.State.BLOCKED, reader.state)
                stream.sendPose(Probe.pose, initial = fixture("xhi2"))
            }
            assertNotNull(read.get(2, java.util.concurrent.TimeUnit.SECONDS))
        }
    }

    @Test fun opaqueControlFollowsLatchedPtsAndRejectsLegacyOrInvalidValues() {
        fun control(value: Int) = ByteBuffer.allocate(8).putInt(0x584c4231).putInt(value).array()
        fun run(version: Stream.Features, value: Int) {
            val input = vid4() + spatial(1) + facePolicy(version) + eyes + control(value) +
                stereoFrame(1, stereoPayload(avcLeft, avcLeft)) + control(0) + stereoFrame(2)
            val peer = Peer(resumed + input)
            Startup(request) { peer }.use {
                it.negotiate(Stream.Features(hands = true, controls = true, dualHevc = true, spatialOptions = true, setup = true, face = true, floor = true, telemetry = version.telemetry, dualAv1 = version.dualAv1, tenBit = version.tenBit, expandedPlanar = version.expandedPlanar), sessionId)
                val stream = it.accept(Probe.optics)
                stream.sendPose(Probe.pose, initial = fixture("xhi2"))
                val queue = SurfaceFrames()
                queue.submit(1, FrameMetadata(stream.readLiveFrame(), Probe.optics))
                queue.submit(2, FrameMetadata(stream.readLiveFrame(), Probe.optics))
                val native = FloatArray(38)
                queue.latch(1).publish(native)
                assertEquals(1f, native[37], 0f)
                queue.latch(2).publish(native)
                assertEquals(0f, native[37], 0f)
            }
        }
        run(launcher, 1)
        assertThrows(IllegalArgumentException::class.java) { run(launcher, 2) }
        assertThrows(IllegalArgumentException::class.java) { run(launcher.copy(telemetry=false), 1) }
    }

    @Test fun telemetryBindsDisplayToTheSelectedPairAndBoundsQueues() {
        val version = launcher
        val input = vid4() + spatial(1) + facePolicy(version) + eyes +
            stereoFrame(1, stereoPayload(avcLeft, avcLeft)) + stereoFrame(2)
        val peer = Peer(resumed + input)
        Startup(request) { peer }.use {
            it.negotiate(Stream.Features(hands = true, controls = true, dualHevc = true, spatialOptions = true, setup = true, face = true, floor = true, telemetry = true), sessionId)
            val stream = it.accept(Probe.optics)
            stream.sendPose(Probe.pose, initial = fixture("xhi2"))
            val frames = SurfaceFrames()
            val outputs = StereoOutputs(frames, null)
            val xr = XrTimings()
            outputs.queue(100, FrameMetadata(stream.readLiveFrame(), Probe.optics, receivedNs = 90_000))
            outputs.entering(0, 100, 100_000)
            outputs.entering(1, 100, 120_000)
            outputs.dequeued(1, 100, 200_000)
            outputs.queue(200, FrameMetadata(stream.readLiveFrame(), Probe.optics, receivedNs = 180_000))
            outputs.entering(0, 200, 200_000)
            outputs.entering(1, 200, 210_000)
            outputs.dequeued(0, 100, 250_000)
            xr.latched = frames.latch(100)
            repeat(5) { xr.submitted(500_000L + it, 300_000, 400_000, 275_000, 3) }
            peer.sent.reset()
            xr.drain(stream::sendTiming)
            val data = ByteBuffer.wrap(peer.sent.toByteArray())
            assertEquals(336, data.remaining())
            assertEquals(0x58544d31, data.int)
            assertEquals(3, data.int)
            assertEquals(1L, data.long)
            assertEquals(500_001L, data.getLong(24))
            assertEquals(90_000L, data.getLong(56))
            assertEquals(150, data.getInt(64))
            assertEquals(80, data.getInt(68))
            assertEquals(1, data.getInt(72))
            assertEquals(2, data.getInt(76))
            assertEquals(50, data.getInt(80))
        }
    }

    @Test fun tenBitAndPlanarOffersRequireMatchingCapabilityAndGeometry() {
        fun offer(bytes: ByteArray, high: Boolean = true, expanded: Boolean = false): VideoCodec? {
            val peer = Peer(bytes + eyes)
            return Startup(request) { peer }.use {
                it.negotiate(Stream.Features(hands = true, controls = true, dualHevc = true, dualAv1 = true, telemetry = true, tenBit = high, expandedPlanar = expanded)).layout?.codec
            }
        }
        val packed = vid4(height = 1984, width = 4032, render = 2592, outer = 600, flags = 11)
        assertEquals(VideoCodec.HEVC444, offer(packed))
        for ((flag, expected) in listOf(13 to VideoCodec.HEVC444_8, 15 to VideoCodec.AV1_444_8, 17 to VideoCodec.AV1_444_10)) {
            val sample = vid4(height = 1984, width = 4032, render = 2592, outer = 600, flags = flag)
            assertEquals(expected, offer(sample, expanded = true))
            assertThrows(IllegalArgumentException::class.java) { offer(sample) }
            assertThrows(IllegalArgumentException::class.java) { offer(vid4(flags = flag), expanded = true) }
        }
        assertEquals(VideoCodec.HEVC10, offer(vid4(flags = 7)))
        assertEquals(VideoCodec.AV1_TEN, offer(vid4(flags = 9)))
        for (bytes in listOf(vid4(flags = 7), vid4(flags = 9), packed)) {
            assertThrows(IllegalArgumentException::class.java) { offer(bytes, false) }
        }
        assertThrows(IllegalArgumentException::class.java) { offer(vid4(flags = 11)) }
        assertThrows(IllegalArgumentException::class.java) {
            offer(vid4(height = 1984, width = 4032, render = 2592, outer = 600, flags = 7))
        }
    }

    @Test fun directAv1UsesVideoAndTimingWithoutLauncherOptions() {
        for (fallback in listOf(false, true)) {
            val peer = Peer(vid4(flags = if (fallback) 3 else 5) + eyes)
            val peers = ArrayDeque<Peer>()
            peers.add(peer)
            Startup(request) { peers.removeFirst() }.use {
                val offer = it.negotiate(Stream.Features(hands = true, controls = true, dualHevc = true, dualAv1 = true, telemetry = true))
                assertEquals(if (fallback) VideoCodec.HEVC else VideoCodec.AV1, offer.layout?.codec)
                assertFalse(offer.anchors)
                it.accept(Probe.optics)
            }
        }
    }

    @Test fun av1RequiresNegotiationAndTwoCompleteVisibleKeys() {
        val key = byteArrayOf(18, 0, 10, 4, 0, 0, 0, 0, 26, 2, 16, 0, 34, 1, 42)
        val pred = byteArrayOf(50, 3, 48, 0, 1)
        val peer = Peer(resumed + vid4(flags = 5) + spatial(1) + facePolicy(launcher.copy(dualAv1=true)) +
            eyes + stereoFrame(1, stereoPayload(key, key)) + stereoFrame(2, stereoPayload(pred, pred)) +
            resize(vid4(flags = 3)) + stereoFrame(3, stereoPayload(hevcLeft, hevcRight)) +
            resize(vid4(flags = 5)) + stereoFrame(4, stereoPayload(key, pred)))
        Startup(request) { peer }.use {
            val offer = it.negotiate(Stream.Features(hands = true, controls = true, dualHevc = true, spatialOptions = true, setup = true, face = true, floor = true, telemetry = true, dualAv1 = true), sessionId)
            assertEquals(launcher.copy(dualAv1=true), offer.features)
            assertEquals(VideoCodec.AV1, offer.layout?.codec)
            val stream = it.accept(Probe.optics)
            assertEquals(1L, stream.readLiveFrame().id)
            assertEquals(2L, stream.readLiveFrame().id)
            assertEquals(3L, stream.readLiveFrame { _, layout -> assertEquals(VideoCodec.HEVC, layout.codec) }.id)
            assertThrows(IllegalArgumentException::class.java) { stream.readLiveFrame { _, _ -> } }
        }
        for (bad in listOf(key.copyOf(12), key.copyOfRange(8, key.size), byteArrayOf(50, -1, -1, -1, -1))) {
            assertThrows(IllegalArgumentException::class.java) {
                stereoSplit(stereoPayload(key, bad), VideoCodec.AV1, true)
            }
        }
    }

    @Test fun previewReturnsUsingTheSameSession() {
        val target = UUID.randomUUID()
        val peer = Peer(vid4() + spatial(1) + eyes + preview(target) + stereoFrame())
        Startup(request) { peer }.use {
            it.negotiate(spatialPeer)
            val stream = it.accept(Probe.optics)
            stream.sendPose(Probe.pose)
            stream.sendCatalog(AnchorCatalog(UUID.randomUUID(), mapOf(target to AnchorProfile())).bytes())
            var called = false
            stream.readLiveFrame(onPreview = { called = true })
            assertTrue(called)
            assertArrayEquals(sessionId, it.resumeId)
        }
    }

    @Test fun projectionRetryCanChangeAlignmentButCannotChangeConsent() {
        for ((initial, retry) in listOf(1 to 2, 2 to 1, 0 to 1, 2 to 0)) {
            val first = Peer(resumed + vid4() + spatial(initial))
            val second = Peer(resumed + vid4() + spatial(retry) + eyes)
            val peers = ArrayDeque(listOf(first, second))
            Startup(request) { peers.removeFirst() }.use {
                val offer = it.negotiate(Stream.Features(hands = true, controls = true, spatialOptions = true), sessionId)
                assertEquals(initial == 1, offer.anchors)
                if (initial == 0 || retry == 0) {
                    assertThrows(IllegalArgumentException::class.java) { it.accept(Probe.optics) }
                } else {
                    val stream = it.accept(Probe.optics)
                    assertEquals(retry == 1, stream.activeAnchorEpoch != 0)
                    assertArrayEquals(first.sent.toByteArray(), second.sent.toByteArray())
                    assertArrayEquals(sessionId, it.resumeId)
                }
            }
        }
    }

    private fun confirmed(value: Int) = ByteBuffer.allocate(8).put("XAT1".toByteArray()).putInt(value).array()

    @Test fun lateEnableAndRapidTogglePreserveVideoAndSeparateOldObservations() {
        val installation = UUID.randomUUID()
        val catalog = AnchorCatalog(installation, emptyMap()).bytes()
        val old = AnchorReport(2, 1, installation)
        // Pausing sync drops prior samples but leaves the LOCAL frame intact.
        val fresh = AnchorReport(0, 1, installation)
        val ack = AnchorAck(13, 1, 3)
        for (version in listOf(spatialPeer, launcher)) {
            val input = vid4() + spatial(2) + facePolicy(version) + eyes + spatial(1) + stereoFrame(1, stereoPayload(avcLeft, avcLeft)) +
                spatial(0) + stereoFrame(2) + spatial(1) + stereoFrame(3)
            val peer = Peer(resume + sessionId + input)
            Startup(request) { peer }.use { startup ->
                val offer = startup.negotiate(Stream.Features(hands = true, controls = true, dualHevc = version.dualHevc, spatialOptions = true, setup = version.setup, face = version.face))
                assertFalse(offer.anchors)
                assertTrue(offer.switchableAnchors)
                val stream = startup.accept(Probe.optics)
                stream.sendPose(Probe.pose, initial = if (version.setup) fixture("xhi2") else null)
                peer.sent.reset()
                stream.sendCatalog(catalog)
                assertFalse(stream.catalogSent)
                val transitions = mutableListOf<Boolean>()
                val changed: (Boolean) -> Unit = { transitions.add(it) }
                assertEquals(1L, stream.readLiveFrame(onAnchorSync = changed).id)
                assertArrayEquals(confirmed(1), peer.sent.toByteArray())
                stream.sendCatalog(catalog)
                val epoch = stream.activeAnchorEpoch
                stream.sendAnchor(old, epoch)
                assertEquals(2L, stream.readLiveFrame(onAnchorSync = changed).id)
                assertEquals(0, stream.activeAnchorEpoch)
                stream.sendAnchor(old, epoch)
                stream.sendAck(ack)
                assertEquals(3L, stream.readLiveFrame(onAnchorSync = changed).id)
                assertNotEquals(epoch, stream.activeAnchorEpoch)
                stream.sendAnchor(old, epoch)
                stream.sendAnchor(fresh)
                assertThrows(IllegalStateException::class.java) { stream.sendCatalog(catalog) }
                assertEquals(listOf(true, false, true), transitions)
                assertArrayEquals(confirmed(1) + catalog + old.bytes() + confirmed(0) + ack.bytes() +
                    confirmed(1) + fresh.bytes(), peer.sent.toByteArray())
            }
        }
    }

    @Test fun wakeWithoutSpatialGrantNeverOpensStorage() {
        fun connect(id: ByteArray?, policy: Int): ByteArray {
            val response = if (id == null) resume + sessionId else resumed
            val peer = Peer(response + vid4() + spatial(policy) + eyes)
            return Startup(request) { peer }.use { startup ->
                val offer = startup.negotiate(Stream.Features(hands = true, controls = true, spatialOptions = true), id)
                assertTrue(offer.switchableAnchors)
                val stream = startup.accept(Probe.optics)
                stream.sendPose(Probe.pose)
                val access = LiveAnchorAccess<ByteArray>(
                    ui = { it.run() },
                    wanted = { stream.activeAnchorEpoch != 0 },
                    allowed = { false },
                    open = { error("No permission to open storage") },
                    attach = stream::sendCatalog,
                    failed = { fail() },
                )
                access()
                assertFalse(stream.catalogSent)
                checkNotNull(startup.resumeId)
            }
        }
        val id = connect(null, 2)
        assertArrayEquals(id, connect(id, 1))
        assertArrayEquals(id, connect(id, 1))
    }

    @Test fun enableAfterExternalGrantRechecksAccess() {
        val ui = ArrayDeque<Runnable>()
        var enabled = true
        var granted = false
        var reads = 0
        var published = 0
        val access = LiveAnchorAccess(
            ui = { ui.addLast(it) },
            wanted = { enabled },
            allowed = { granted },
            open = { reads++; CompletableFuture.completedFuture(Unit) },
            attach = { published++ },
            failed = { fail() },
        )
        access()
        ui.removeFirst().run()
        enabled = false
        granted = true
        access() // Still disabled, even though access is now granted.
        ui.addLast { enabled = true }
        access()
        ui.removeFirst().run()
        assertEquals(0, reads)
        while (ui.isNotEmpty()) ui.removeFirst().run()
        assertEquals(1, reads)
        assertEquals(1, published)
    }

    @Test fun permissionAndDiskCannotHoldUpFramesOrPublishDataAfterCancellation() {
        val installation = UUID.randomUUID()
        val catalog = AnchorCatalog(installation, emptyMap()).bytes()
        val unavailable = AnchorReport(4, 1, installation)
        for (result in listOf("denied", "cancelled", "disabled", "revoked", "disk failure", "XR unavailable")) {
            val peer = Peer(resume + sessionId + vid4() + spatial(2) + eyes +
                spatial(1) + stereoFrame(1, stereoPayload(avcLeft, avcLeft)) + spatial(0) + stereoFrame(2) +
                spatial(1) + stereoFrame(3) + stereoFrame(4) + spatial(0) + stereoFrame(5))
            Startup(request) { peer }.use { startup ->
                startup.negotiate(Stream.Features(hands = true, controls = true, spatialOptions = true))
                val stream = startup.accept(Probe.optics)
                stream.sendPose(Probe.pose)
                peer.sent.reset()
                val disk = CompletableFuture<ByteArray>()
                var reads = 0
                var allowed = result != "denied"
                var failures = 0
                val access = LiveAnchorAccess(
                    ui = { it.run() },
                    wanted = { stream.activeAnchorEpoch != 0 && !stream.catalogSent },
                    allowed = { allowed },
                    open = { reads++; disk },
                    attach = stream::sendCatalog,
                    failed = { failures++ },
                )
                fun frame(id: Long) = assertEquals(id, stream.readLiveFrame(onAnchorSync = { if (it) access() }).id)
                frame(1)
                frame(2)
                frame(3)
                val switches = confirmed(1) + confirmed(0) + confirmed(1)
                assertArrayEquals(switches, peer.sent.toByteArray())
                assertEquals(if (allowed) 1 else 0, reads)
                frame(4)
                assertFalse(stream.catalogSent)
                if (result == "disabled") frame(5)
                if (result == "revoked") allowed = false
                when (result) {
                    "disk failure" -> disk.completeExceptionally(IOException())
                    "cancelled" -> disk.cancel(false)
                    else -> disk.complete(catalog)
                }
                assertEquals(if (result == "disk failure" || result == "cancelled") 1 else 0, failures)
                val shared = result == "XR unavailable"
                assertEquals(shared, stream.catalogSent)
                if (shared) stream.sendAnchor(unavailable)
                if (result != "disabled") frame(5)
                val sent = if (shared) catalog + unavailable.bytes() else byteArrayOf()
                assertArrayEquals(switches + sent + confirmed(0), peer.sent.toByteArray())
            }
        }
    }

    @Test fun unnegotiatedOrMalformedAnchorSwitchCannotStartDataSharing() {
        fun receive(version: Stream.Features, initial: Int, packet: ByteArray) {
            val wire = vid4() + spatial(initial) + eyes + packet
            val stream = request.negotiate(DataInputStream(wire.inputStream()), output, version).accept(Probe.optics)
            stream.sendPose(Probe.pose)
            stream.readLiveFrame(onAnchorSync = { fail() }, onAnchorRequest = { fail() })
        }
        for ((version, policy, packet) in listOf(
            Triple(spatialPeer, 0, spatial(1)), Triple(spatialPeer, 3, spatial(1)),
            Triple(spatialPeer, 2, spatial(2)), Triple(spatialPeer, 1, spatial(-1)),
            Triple(spatialPeer, 2, create(3)), Triple(spatialPeer, 1, create(3)),
        )) assertThrows(IllegalArgumentException::class.java) { receive(version, policy, packet) }
        assertThrows(EOFException::class.java) { receive(spatialPeer, 2, spatial(1).copyOf(7)) }
    }

    @Test fun previewRequiresNegotiationPermissionAndACompleteNonzeroUuid() {
        val target = UUID.randomUUID()
        fun receive(packet: ByteArray, version: Stream.Features = spatialPeer, catalog: Boolean = true) {
            val wire = vid4() + spatial(1) + eyes + packet
            val stream = request.negotiate(DataInputStream(wire.inputStream()), output, version).accept(Probe.optics)
            stream.sendPose(Probe.pose)
            if (catalog) stream.sendCatalog(AnchorCatalog(UUID.randomUUID(), mapOf(target to AnchorProfile())).bytes())
            stream.readLiveFrame(onPreview = { fail() })
        }
        assertThrows(IllegalArgumentException::class.java) { receive(preview(target), catalog = false) }
        assertThrows(IllegalArgumentException::class.java) { receive(preview(UUID(0, 0))) }
        assertThrows(EOFException::class.java) { receive(preview(target).copyOf(19)) }
    }

    private fun remove(id: Int, uid: UUID) = ByteBuffer.allocate(24).put("XAD1".toByteArray()).putInt(id)
        .putLong(uid.mostSignificantBits).putLong(uid.leastSignificantBits).array()

    private fun write(id: Int, uid: UUID, rev: Int, body: ByteArray) =
        ByteBuffer.allocate(32 + body.size).put("XAW1".toByteArray()).putInt(id)
            .putLong(uid.mostSignificantBits).putLong(uid.leastSignificantBits)
            .putInt(rev).putInt(body.size).put(body).array()

    @Test fun metadataWritesFollowCatalogAndInterleaveOnlyBetweenFrames() {
        val uid = UUID.randomUUID()
        val body = """{"name":"卧室"}""".toByteArray()
        val set = write(-2, uid, 12, body)
        val first = stereoFrame(1, stereoPayload(avcLeft, avcLeft))
        val peer = Peer(vid4() + spatial(1) + eyes + set + set + first + write(4, uid, 13, byteArrayOf()) + stereoFrame(2))
        Startup(request) { peer }.use { startup ->
            startup.negotiate(Stream.Features(hands = true, controls = true, spatialOptions = true))
            val stream = startup.accept(Probe.optics)
            stream.sendPose(Probe.pose)
            stream.sendCatalog(AnchorCatalog(UUID.randomUUID(), mapOf(uid to AnchorProfile(12))).bytes())
            val accepted = mutableListOf<AnchorWrite>()
            repeat(2) { stream.readLiveFrame(onAnchorWrite = { accepted.add(it) }) }
            assertEquals(listOf(-2, 4), accepted.map { it.request })
            assertEquals(listOf(12, 13), accepted.map { it.expected })
            assertEquals(listOf(uid, uid), accepted.map { it.id })
            assertArrayEquals(body, accepted[0].payload)
            assertEquals(0, accepted[1].payload.size)
            stream.sendAck(AnchorAck(-2, 1, 13))
            val ack = ByteBuffer.wrap(peer.sent.toByteArray().takeLast(16).toByteArray())
            assertEquals(0x58414b31, ack.int)
            assertEquals(-2, ack.int)
            assertEquals(1, ack.int)
            assertEquals(13, ack.int)
        }
    }

    @Test fun profileWritesRequirePermissionAndABoundedLength() {
        val uid = UUID.randomUUID()
        val clear = write(1, uid, 9, byteArrayOf())
        for (catalogSent in listOf(false, true)) {
            val packet = clear.copyOf()
            if (catalogSent) ByteBuffer.wrap(packet).putInt(28, 32769)
            val peer = Peer(vid4() + spatial(1) + eyes + packet)
            Startup(request) { peer }.use { startup ->
                startup.negotiate(Stream.Features(hands = true, controls = true, spatialOptions = true))
                val stream = startup.accept(Probe.optics)
                stream.sendPose(Probe.pose)
                if (catalogSent) stream.sendCatalog(AnchorCatalog(UUID.randomUUID(), emptyMap()).bytes())
                else assertThrows(IllegalStateException::class.java) { stream.sendAck(AnchorAck(1, 3, 0)) }
                assertThrows(IllegalArgumentException::class.java) {
                    stream.readLiveFrame(onAnchorWrite = { fail() })
                }
            }
        }
    }

    @Test fun spatialOptionsRequireTheCompleteFlagAndStayFixedDuringRetry() {
        for (option in listOf(spatial(3), spatial(-1), create(1))) {
            Startup(request) { Peer(vid4() + option) }.use { startup ->
                assertThrows(IllegalArgumentException::class.java) { startup.negotiate(Stream.Features(hands = true, controls = true, spatialOptions = true)) }
            }
        }
        Startup(request) { Peer(vid4() + spatial(1).copyOf(7)) }.use { startup ->
            assertThrows(EOFException::class.java) { startup.negotiate(Stream.Features(hands = true, controls = true, spatialOptions = true)) }
        }
        val peers = ArrayDeque(listOf(Peer(vid4() + spatial(0)), Peer(vid4() + spatial(1) + eyes)))
        Startup(request) { peers.removeFirst() }.use { startup ->
            assertFalse(startup.negotiate(Stream.Features(hands = true, controls = true, spatialOptions = true)).anchors)
            assertThrows(IllegalArgumentException::class.java) { startup.accept(Probe.optics) }
        }
    }

    @Test fun disabledSpatialDataStopsRequestsAndReportsButLeavesVideoAvailable() {
        for (command in listOf(create(7), remove(8, UUID.randomUUID()))) {
            val first = stereoFrame(1, stereoPayload(avcLeft, avcLeft))
            val peer = Peer(vid4() + spatial(0) + eyes + first + command)
            Startup(request) { peer }.use { startup ->
                assertFalse(startup.negotiate(Stream.Features(hands = true, controls = true, spatialOptions = true)).anchors)
                val stream = startup.accept(Probe.optics)
                stream.sendPose(Probe.pose)
                assertThrows(IllegalStateException::class.java) { stream.sendAnchor(AnchorReport(2, 1, UUID.randomUUID())) }
                assertEquals(1L, stream.readLiveFrame().id)
                assertThrows(IllegalArgumentException::class.java) { stream.readLiveFrame(onAnchorRequest = { fail() }) }
            }
        }
    }

    @Test fun anchorCreationIsOncePerRequestPerSessionBetweenFrames() {
        val first = stereoFrame(1, stereoPayload(avcLeft, avcLeft))
        val commands = create(123) + ctl(1) + create(123) + first + create(-1) + create(123) + stereoFrame(2)
        val ids = mutableListOf<Int>()
        repeat(2) {
            val peer = Peer(vid4() + spatial(1) + eyes + commands)
            Startup(request) { peer }.use { startup ->
                startup.negotiate(Stream.Features(hands = true, controls = true, spatialOptions = true))
                val stream = startup.accept(Probe.optics)
                stream.sendPose(Probe.pose)
                stream.sendCatalog(AnchorCatalog(UUID.randomUUID(), emptyMap()).bytes())
                assertEquals(1L, stream.readLiveFrame({}, { ids.add(it.id) }).id)
                assertEquals(2L, stream.readLiveFrame(onAnchorRequest = { ids.add(it.id) }).id)
            }
        }
        assertEquals(listOf(123, -1, 123, -1), ids)
    }

    @Test fun anchorCreationRequiresNegotiationAndNonzeroRequest() {
        for (anchors in listOf(false, true)) {
            val options = if (anchors) spatial(1) else byteArrayOf()
            val peer = Peer(vid4() + options + eyes + create(if (anchors) 0 else 123) + stereoFrame())
            Startup(request) { peer }.use { startup ->
                startup.negotiate(Stream.Features(hands = true, controls = true, spatialOptions = anchors))
                val stream = startup.accept(Probe.optics)
                assertThrows(IllegalArgumentException::class.java) { stream.readLiveFrame(onAnchorRequest = { fail() }) }
            }
        }
    }

    @Test fun deleteRequestsRetainAllUuidBytesAndShareTheSessionSequenceWithCreate() {
        val id = UUID.fromString("fedcba98-7654-3210-abcd-ef0123456789")
        val command = remove(-123, id)
        val first = stereoFrame(1, stereoPayload(avcLeft, avcLeft))
        val peer = Peer(vid4() + spatial(1) + eyes + command + command + first +
            create(-123) + create(2) + remove(2, id) + stereoFrame(2))
        Startup(request) { peer }.use { startup ->
            startup.negotiate(Stream.Features(hands = true, controls = true, spatialOptions = true))
            val stream = startup.accept(Probe.optics)
                stream.sendPose(Probe.pose)
                stream.sendCatalog(AnchorCatalog(UUID.randomUUID(), emptyMap()).bytes())
            val accepted = mutableListOf<AnchorRequest>()
            repeat(2) { stream.readLiveFrame(onAnchorRequest = { accepted.add(it) }) }
            assertEquals(listOf(AnchorRequest(-123, id), AnchorRequest(2)), accepted)
            assertArrayEquals(command.copyOfRange(4, 24), accepted.first().bytes())
            assertArrayEquals(create(2).copyOfRange(4, 8), accepted.last().bytes())
        }
    }

    @Test fun deleteRejectsMalformedCommands() {
        val id = UUID.randomUUID()
        for (command in listOf(remove(0, id), remove(3, UUID(0, 0)), remove(1, id).copyOf(23))) {
            val peer = Peer(vid4() + spatial(1) + eyes + command)
            Startup(request) { peer }.use { startup ->
                startup.negotiate(Stream.Features(hands = true, controls = true, spatialOptions = true))
                val stream = startup.accept(Probe.optics)
                stream.sendPose(Probe.pose)
                stream.sendCatalog(AnchorCatalog(UUID.randomUUID(), emptyMap()).bytes())
                val error = assertThrows(Exception::class.java) { stream.readLiveFrame(onAnchorRequest = { fail() }) }
                if (command.size == 24) assertTrue(error is IllegalArgumentException) else assertTrue(error is EOFException)
            }
        }
    }

    @Test fun displayControlsRequireSetupAndDoNotChangeVideoGain() {
        val display = DisplayBrightness()
        val mix = VideoMix()
        var saved = 130
        var allowed = false
        var writes = 0
        fun refresh() = display.refresh(0, { saved }, { allowed }, { saved = it; writes++; true })
        fun send(mask: Int, value: Float, setup: Boolean = true) {
            val input = DataInputStream(ctl(mask, brightness = value).drop(4).toByteArray().inputStream())
            val change = moe.svr.psvrp.headset.protocol.Controls.read(input, setup)
            mix.apply(change)
            display.offer(checkNotNull(change.display))
        }
        assertEquals(0, refresh())
        assertThrows(IllegalArgumentException::class.java) { send(0x400, .5f, false) }
        assertThrows(IllegalArgumentException::class.java) { send(0x400, Float.NaN) }
        assertThrows(IllegalArgumentException::class.java) { send(0x200, -1.1f) }
        send(0x100, 0f)
        assertEquals(151, refresh())
        send(0x400, .6f)
        assertEquals(151, refresh())
        assertEquals(0, writes)
        allowed = true
        send(0x200, -.1f)
        send(0x200, -.1f)
        assertEquals(31, refresh())
        send(0x400, .75f)
        assertEquals(75, refresh())
        assertEquals(191, saved)
        send(0x200, -1f)
        assertEquals(4, refresh())
        assertEquals(10, saved)
        assertThrows(IllegalArgumentException::class.java) { send(0x400, 0f) }
        saved = 153
        send(0x200, .1f)
        assertEquals(70, refresh())
        send(0x400, .9f)
        assertEquals(70, display.refresh(1, { saved }, { true }, { true }))
        assertTrue(display.rejected)
        assertEquals(170, display.refresh(2000, { saved }, { false }, { fail(); false }))
        assertFalse(display.rejected)
        assertNull(mix.take())
    }

    @Test fun malformedControlsNeverReachTheirTargets() {
        fun stream(packet: ByteArray) = request.negotiate(
            DataInputStream((vid4() + eyes + packet).inputStream()), output, Stream.Features(controls = true)).accept(Probe.optics)
        for (bad in listOf(ctl(0), ctl(32), ctl(1, pass = .5f), ctl(2, alpha = Float.NaN),
            ctl(4, volume = 1.1f), ctl(8, brightness = -1f), ctl(31, mute = .99f))) {
            assertThrows(IllegalArgumentException::class.java) { stream(bad).readLiveFrame({ fail() }) }
        }
        assertThrows(EOFException::class.java) { stream(ctl(31).copyOf(27)).readLiveFrame({ fail() }) }
        assertThrows(IllegalArgumentException::class.java) { stream(ctl(1)).readLiveFrame() }
    }

    @Test fun armAndOverlayOptionsRequireSetupAndAnExplicitExtendedUpdate() {
        fun stream(version: Stream.Features, body: ByteArray): Stream {
            val bytes = vid4() + spatial(0) + eyes + body + stereoFrame(1, stereoPayload(avcLeft, avcLeft))
            return request.negotiate(DataInputStream(bytes.inputStream()), output, version).accept(Probe.optics)
        }
        for (version in listOf(spatialPeer.copy(setup = true), spatialPeer.copy(setup = true, dualHevc = true))) {
            val mix = VideoMix()
            val changes = mutableListOf<FloatArray>()
            val commands = ctl(0xe3, alpha = 0f) + ctl(8, brightness = .7f) + ctl(1, pass = 0f) +
                ctl(2, alpha = .25f) + ctl(1, pass = 1f) + ctl(0x60) + ctl(0xa0) + ctl(0x20)
            assertEquals(1L, stream(version, commands).readLiveFrame({
                mix.apply(it)
                changes.add(checkNotNull(mix.take()))
            }).id)
            val expected = listOf(
                floatArrayOf(0f, 1f, 1f, 1f),   // Arms alone over the virtual scene.
                floatArrayOf(0f, .7f, 1f, 1f),
                floatArrayOf(0f, .7f, 0f, 1f),  // Master off suppresses both layers.
                floatArrayOf(0f, .7f, 0f, 1f),
                floatArrayOf(.25f, .7f, 1f, 1f),
                floatArrayOf(.25f, .7f, 1f, 0f),
                floatArrayOf(.25f, .7f, 0f, 1f),
                floatArrayOf(.25f, .7f, 0f, 0f),
            )
            assertEquals(expected.size, changes.size)
            expected.indices.forEach { assertArrayEquals(expected[it], changes[it], 0f) }
            for (invalid in listOf(0, 0x40, 0x83, 0xc0, 0x120, -1)) {
                assertThrows(IllegalArgumentException::class.java) {
                    stream(version, ctl(invalid)).readLiveFrame({ fail() })
                }
            }
        }
    }

    @Test fun visualControlsMergeChangesWithoutResettingAnUnrelatedSettingOrAnotherSession() {
        val mix = VideoMix()
        fun update(visible: Boolean? = null, opacity: Float? = null, brightness: Float? = null) =
            mix.apply(Controls(visible, opacity, .5f, brightness, false))
        assertNull(mix.take())
        update()
        assertNull(mix.take())
        update(brightness = .5f)
        assertArrayEquals(floatArrayOf(0f, .5f, 0f, 0f), mix.take(), 0f)
        update(opacity = .25f)
        assertArrayEquals(floatArrayOf(.25f, .5f, 0f, 0f), mix.take(), 0f)
        update(false)
        update(opacity = .7f)
        assertArrayEquals(floatArrayOf(0f, .5f, 0f, 0f), mix.take(), 0f)
        update(true)
        assertArrayEquals(floatArrayOf(.7f, .5f, 0f, 0f), mix.take(), 0f)
        assertNull(mix.take())
        val clean = VideoMix()
        clean.apply(Controls(true, null, null, null, null))
        assertArrayEquals(floatArrayOf(1f, 1f, 0f, 0f), clean.take(), 0f)
    }

    @Test fun handsFollowMatchingPoseAfterHandshakeAndClearOnceWhenTrackingIsLost() {
        for (dual in listOf(false, true)) {
            val peer = Peer(vid4(flags = if (dual) 3 else 1) + eyes)
            Startup(request) { peer }.use { startup ->
                val offer = startup.negotiate(Stream.Features(hands = true, controls = true, dualHevc = dual))
                val stream = startup.accept(Probe.optics, peripheralVrs = dual, handsReady = true)
                val raw = FloatArray(366)
                raw[0] = .75f
                raw[1 + 7 * 5] = -.25f
                raw[1 + 7 * 5 + 6] = 1f
                raw[1 + 7 * 10 + 6] = 1f
                raw[183 + 1 + 7 * 25 + 6] = 1f
                val sample = Hands.snapshot(1056, 1 shl 25, raw)
                val inactive = Hands.snapshot(0, 0, raw)
                val expected = raw.copyOf()
                raw.fill(Float.NaN) // Reused JNI values cannot alter a queued sample.
                val first = Probe.pose
                val active = first.copy(id = 3, sampleNs = first.sampleNs + 80)
                val lost = active.copy(id = 5, sampleNs = first.sampleNs + 160)
                val idle = lost.copy(id = 6, sampleNs = first.sampleNs + 240)
                stream.sendPose(first, hands = sample)
                stream.sendPose(active, hands = sample)
                stream.sendPose(lost, hands = inactive)
                stream.sendPose(idle, hands = inactive)
                val wire = ByteBuffer.wrap(peer.sent.toByteArray())
                fun take(n: Int) = ByteArray(n).also { wire.get(it) }
                assertArrayEquals(newSession + offer.features!!.packet() + (if (dual) "XRH1" else "XRH0").toByteArray(), take(16))
                assertArrayEquals(Probe.optics.packet().copyOfRange(4, 92), take(88))
                assertArrayEquals(first.packet(true), take(80))
                assertArrayEquals(active.packet(true), take(80))
                assertEquals("HND1", String(take(4)))
                assertEquals(active.id, wire.long)
                assertEquals(active.sampleNs, wire.long)
                for (side in 0..1) {
                    assertEquals(if (side == 0) 1056 else 1 shl 25, wire.int)
                    for (i in 0 until 183) assertEquals(expected[side * 183 + i], wire.float, 0f)
                }
                assertArrayEquals(lost.packet(true), take(80))
                assertEquals("HND1", String(take(4)))
                assertEquals(lost.id, wire.long)
                assertEquals(lost.sampleNs, wire.long)
                assertArrayEquals(ByteArray(1472), take(1472))
                assertArrayEquals(idle.packet(true), take(80))
                assertFalse(wire.hasRemaining())
            }
        }
    }

    @Test fun hevcPrefixKeepsDynamicHandshakeAndCodecOnProjectionRetry() {
        val first = Peer(vid4(flags = 3))
        val second = Peer(vid4(flags = 3) + eyes + stereoFrame(1, stereoPayload(hevcLeft, hevcRight)))
        val peers = ArrayDeque(listOf(first, second))
        Startup(request) { peers.removeFirst() }.use {
            val offer = it.negotiate(Stream.Features(dualHevc = true))
            assertEquals(VideoCodec.HEVC, offer.layout?.codec)
            val stream = it.accept(Probe.optics)
            for (p in listOf(first, second)) {
                assertArrayEquals(newSession + hevcPrefix + "XRD0".toByteArray() + eyes.copyOfRange(4, 92), p.sent.toByteArray())
            }
            assertEquals(hevcLeft.size, stream.readLiveFrame().leftBytes)
        }
        val changed = ArrayDeque(listOf(Peer(vid4()), Peer(vid4(flags = 3) + eyes)))
        Startup(request) { changed.removeFirst() }.use {
            it.negotiate(Stream.Features(dualHevc = true))
            assertThrows(IllegalArgumentException::class.java) { it.accept(Probe.optics) }
        }
    }

    @Test fun hevcPrefixCanSwitchCodecWithoutResizingAndChangeBothAtOnce() {
        val avcKey = stereoPayload(avcLeft, avcLeft)
        val hevcKey = stereoPayload(hevcLeft, hevcRight)
        val predicted = stereoPayload(hevc(1), hevc(0))
        val small = stereoFrame(5, hevcKey).also {
            for (offset in 80..92 step 4) ByteBuffer.wrap(it).putInt(offset, 869)
            ByteBuffer.wrap(it).putInt(116, 24)
        }
        val offer = negotiateHevc(vid4() + eyes + stereoFrame(1, avcKey) +
            resize(vid4(flags = 3)) + stereoFrame(2, hevcKey) + stereoFrame(3, predicted) +
            resize(vid4()) + stereoFrame(4, avcKey) +
            resize(vid4(1408, 896, 1728, 600, flags = 3)) + small)
        assertEquals(VideoCodec.AVC, offer.layout?.codec)
        val stream = offer.accept(Probe.optics, peripheralVrs = true)
        assertEquals(avcLeft.size, stream.readLiveFrame().leftBytes)
        val changed = stream.readLiveFrame { config, layout ->
            assertEquals(2176, config.width)
            assertEquals(VideoCodec.HEVC, layout.codec)
        }
        assertEquals(hevcLeft.size, changed.leftBytes)
        assertEquals(hevcRight.size, changed.rightBytes)
        assertEquals(3L, stream.readLiveFrame().id)
        assertEquals(4L, stream.readLiveFrame { _, layout -> assertEquals(VideoCodec.AVC, layout.codec) }.id)
        val last = stream.readLiveFrame { config, layout ->
            assertEquals(896, config.width)
            assertEquals(VideoCodec.HEVC, layout.codec)
        }
        assertTrue(last.peripheralVrs)
        assertEquals(869, last.left.x)
        assertArrayEquals(hevcPrefix + "XRD1".toByteArray() + eyes.copyOfRange(4, 92) +
            ready(5184) + ready(5184) + ready(1728), output.toByteArray())
    }

    @Test fun hevcRequiresValidVpsSpsPpsAndIdrOnBothEyesWhenDecodersStart() {
        val key = stereoPayload(hevcLeft, hevcRight)
        assertEquals(hevcLeft.size, stereoSplit(key, VideoCodec.HEVC, requireIdr = true))
        assertThrows(IllegalArgumentException::class.java) { stereoSplit(key, VideoCodec.AVC) }
        for (bad in listOf(avcLeft, hevc(33, 34, 19), hevc(32, 34, 20), hevc(32, 33, 19),
            hevc(32, 33, 34, 1), hevc(32, 33, 34, 21), hevc(32, 33, 34), hevc(36, 19),
            hevcLeft.copyOf().also { it[4] = 1 }, hevcRight.copyOf().also { it[5] = 0 },
            hevcRight.copyOf().also { it[5] = 9 }, hevcRight.copyOf(hevcRight.size - 1))) {
            for (payload in listOf(stereoPayload(bad, hevcRight), stereoPayload(hevcLeft, bad))) {
                assertThrows(IllegalArgumentException::class.java) {
                    stereoSplit(payload, VideoCodec.HEVC, requireIdr = true)
                }
            }
        }
        val predictive = stereoFrame(1, stereoPayload(hevc(1), hevc(1)))
        val init = negotiateHevc(vid4(flags = 3) + eyes + predictive).accept(Probe.optics)
        assertThrows(IllegalArgumentException::class.java) { init.readLiveFrame() }
        val switched = negotiateHevc(vid4() + eyes + stereoFrame(1, stereoPayload(avcLeft, avcLeft)) +
            resize(vid4(flags = 3)) + stereoFrame(2, stereoPayload(hevcLeft, hevc(33, 34, 20)))).accept(Probe.optics)
        switched.readLiveFrame()
        assertThrows(IllegalArgumentException::class.java) { switched.readLiveFrame { _, _ -> } }
    }

    @Test fun rejectsRetiredVideoBeforeOptics() {
        for (tag in listOf("VID1","VID2","VID3")) {
            val bytes = vid4().also { tag.toByteArray().copyInto(it,24) }
            assertThrows(IllegalArgumentException::class.java) { negotiate(bytes) }
        }
        assertArrayEquals(prefix + prefix + prefix, output.toByteArray())
    }

    @Test fun vid4RequiresVid4AndSupportedPerEyeCanvas() {
        for ((offset, value) in listOf(4 to 4352, 6 to 2160, 6 to 2880, 28 to 5176, 30 to 5168, 32 to 999, 34 to 401)) {
            val bad = vid4().also { ByteBuffer.wrap(it).putShort(offset, value.toShort()) }
            assertThrows(IllegalArgumentException::class.java) { negotiate(bad) }
        }
        for (flags in listOf(0, 2, 3, -1)) {
            val bad = vid4().also { ByteBuffer.wrap(it).putInt(36, flags) }
            assertThrows(IllegalArgumentException::class.java) { negotiate(bad) }
        }
        assertThrows(EOFException::class.java) { negotiate(vid4().copyOf(39)) }
        for (height in listOf(2176, 3136)) {
            val offer = negotiate(vid4(height))
            val layout = requireNotNull(offer.layout)
            assertEquals(height, offer.config.height)
        }
    }

    @Test fun vid4UsesEachNegotiatedGridForBothCanvasesAndEyes() {
        data class Tier(val render: Int, val width: Int, val height: Int, val outer: Int,
                        val step: Int, val first: Int, val last: Int)
        for ((render, width, height, outer, step, first, last) in listOf(
            Tier(1728, 896, 1408, 600, 5, 504, 1224),
            Tier(1920, 960, 1536, 600, 5, 560, 1360),
            Tier(2208, 1152, 1728, 600, 5, 644, 1564),
            Tier(2592, 1344, 1984, 600, 5, 756, 1836),
            Tier(3120, 1344, 2048, 400, 25, 925, 2200),
            Tier(3480, 1472, 2240, 400, 25, 1025, 2450),
            Tier(4320, 1856, 2688, 400, 25, 1275, 3050),
            Tier(5184, 2176, 3136, 400, 25, 1527, 3652),
        )) {
            val frame = stereoFrame().also {
                ByteBuffer.wrap(it).putInt(80, first).putInt(84, last).putInt(88, last).putInt(92, first)
                    .putInt(96, 128).putInt(116, 24)
            }
            for (h in listOf(width, height)) {
                val offer = negotiate(vid4(h, width, render, outer) + eyes + frame)
                val layout = requireNotNull(offer.layout)
                assertEquals(render, layout.renderWidth)
                assertEquals(render, layout.renderHeight)
                val profile = requireNotNull(layout.aadt)
                for (x in 0..render) {
                    assertEquals(x in first..last && (x - first) % step == 0, profile.validFocus(x))
                }
                val stream = offer.accept(Probe.optics, peripheralVrs = true)
                val metadata = FloatArray(38)
                FrameMetadata(stream.readLiveFrame(), requireNotNull(stream.optics)).publish(metadata)
                assertArrayEquals(floatArrayOf(first.toFloat(), last.toFloat(), last.toFloat(), first.toFloat(),
                    0f, 1f, .5f, 1f), metadata.copyOfRange(29, 37), 0f)
            }
            for (bad in listOf(vid4(height, width + 64, render, outer), vid4(height + 64, width, render, outer),
                vid4(height, width, render, 1000 - outer))) {
                assertThrows(IllegalArgumentException::class.java) { negotiate(bad) }
            }
            val badFocus = frame.copyOf().also { ByteBuffer.wrap(it).putInt(92, first + 1).putInt(116, 8) }
            assertThrows(IllegalArgumentException::class.java) {
                open(vid4(height, width, render, outer) + eyes + badFocus).readLiveFrame()
            }
        }
    }

    @Test(timeout = 10_000) fun twoLiveResizesKeepOneSocketAndPoseSequenceAndWaitForTheNewDecoders() {
        ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { server ->
            server.soTimeout = 3_000
            val second = Probe.pose.copy(id = 2, sampleNs = Probe.pose.sampleNs + 1)
            val third = second.copy(id = 3, sampleNs = second.sampleNs + 1)
            val idr = stereoPayload(avcLeft, avcLeft)
            val small = stereoFrame(2, idr).also {
                ByteBuffer.wrap(it).putInt(80, 504).putInt(84, 1224).putInt(88, 869).putInt(92, 869).putInt(116, 24)
            }
            val peer = CompletableFuture.runAsync {
                server.accept().use { socket ->
                    socket.soTimeout = 3_000
                    val input = socket.getInputStream()
                    val output = socket.getOutputStream()
                    assertArrayEquals(newSession, input.readNBytes(4))
                    output.write(resume + sessionId)
                    assertArrayEquals(prefix, input.readNBytes(8))
                    output.write(vid4())
                    assertArrayEquals("XRD1".toByteArray() + eyes.copyOfRange(4, 92), input.readNBytes(92))
                    output.write(eyes)
                    assertArrayEquals(Probe.pose.packet(true), input.readNBytes(80))
                    output.write(stereoFrame(1, idr) + resize(vid4(1408, 896, 1728, 600)))
                    assertArrayEquals(second.packet(true), input.readNBytes(80))
                    assertArrayEquals(ready(1728), input.readNBytes(8))
                    output.write(small + resize(vid4()))
                    assertArrayEquals(ready(5184), input.readNBytes(8))
                    output.write(stereoFrame(3, idr))
                    assertArrayEquals(third.packet(true), input.readNBytes(80))
                    output.write("END1".toByteArray())
                }
            }
            Startup(Connection("127.0.0.1", server.localPort)).use { startup ->
                startup.negotiate(Stream.Features())
                val original = startup.socket
                val stream = startup.accept(Probe.optics, peripheralVrs = true)
                val audio = stream.audio
                stream.sendPose(Probe.pose)
                val old = stream.readLiveFrame()
                val queue = SurfaceFrames()
                queue.submit(1, FrameMetadata(old, requireNotNull(stream.optics)))
                val changed = stream.readLiveFrame { config, layout ->
                    assertEquals(896, config.width)
                    assertEquals(1728, layout.renderWidth)
                    CompletableFuture.runAsync { stream.sendPose(second) }.get(1, TimeUnit.SECONDS)
                    queue.discardPending()
                }
                assertEquals(0, queue.pendingCount())
                assertThrows(IllegalStateException::class.java) { queue.latch(1) }
                assertEquals(504, changed.left.x)
                assertTrue(changed.peripheralVrs)
                assertEquals(1408, stream.config.height)
                val restored = stream.readLiveFrame { config, layout ->
                    assertEquals(2176, config.width)
                    assertEquals(5184, layout.renderWidth)
                }
                assertEquals(3L, restored.id)
                assertEquals(1527, restored.left.x)
                assertSame(audio, stream.audio)
                assertSame(original, startup.socket)
                assertThrows(IllegalArgumentException::class.java) { stream.sendPose(second) }
                stream.sendPose(third)
                assertThrows(Stream.HostStopped::class.java) { stream.readLiveFrame() }
            }
            peer.get(4, TimeUnit.SECONDS)
        }
    }

    @Test fun liveResizeRequiresNegotiationAndAValidConfigAndReadyDecoders() {
        val next = vid4(1408, 896, 1728, 600)
        val update = resize(next)
        val start = vid4() + eyes
        for (bad in listOf(vid4(), vid4().also { it[27] = 51 }, vid4(896, 896, 1728, 600),
            next.copyOf().also { ByteBuffer.wrap(it).putShort(8, 45) },
            next.copyOf().also { ByteBuffer.wrap(it).putShort(10, 1) },
            next.copyOf().also { ByteBuffer.wrap(it).putFloat(16, .066f) },
            next.copyOf().also { ByteBuffer.wrap(it).putShort(34, 400) })) {
            output.reset()
            val stream = negotiate(start + resize(bad)).accept(Probe.optics)
            assertThrows(IllegalArgumentException::class.java) { stream.readLiveFrame { _, _ -> fail() } }
            assertArrayEquals(prefix + "XRD0".toByteArray() + eyes.copyOfRange(4, 92), output.toByteArray())
        }
        output.reset()
        val failed = negotiate(start + update).accept(Probe.optics)
        assertThrows(IllegalStateException::class.java) { failed.readLiveFrame { _, _ -> error("decoder failed") } }
        assertEquals(prefix.size + 92, output.size())
        assertEquals(2176, failed.config.width)
    }

    @Test fun liveResizeRejectsStaleIdsOldFocusAndNonIdrInEitherEye() {
        val intro = vid4() + eyes + stereoFrame() + resize(vid4(1408, 896, 1728, 600))
        fun changed(id: Long, left: ByteArray, right: ByteArray) = stereoFrame(id, stereoPayload(left, right)).also {
            for (offset in 80..92 step 4) ByteBuffer.wrap(it).putInt(offset, 869)
        }
        val noSps = avcLeft.copyOfRange(6, avcLeft.size)
        val noPps = avcLeft.copyOf(6) + avcLeft.copyOfRange(11, avcLeft.size)
        for (bad in listOf(stereoFrame(2, stereoPayload(avcLeft, avcLeft)), changed(1, avcLeft, avcLeft),
            changed(2, noSps, avcLeft), changed(2, avcLeft, noPps),
            changed(2, avcRight, avcLeft), changed(2, avcLeft, avcRight))) {
            val stream = negotiate(intro + bad).accept(Probe.optics)
            stream.readLiveFrame()
            assertThrows(IllegalArgumentException::class.java) { stream.readLiveFrame { _, _ -> } }
        }
    }

    @Test fun interruptBeforeSendingProjectionRetainsLiveResize() {
        for (vrs in listOf(false, true)) {
            // A truncated pre-projection packet forces checkStop to see EOF.
            val first = Peer(vid4() + byteArrayOf(1))
            val next = Peer(vid4() + eyes)
            val peers = ArrayDeque(listOf(first, next))
            Startup(request) { peers.removeFirst() }.use {
                it.negotiate(Stream.Features())
                it.accept(Probe.optics, peripheralVrs = vrs)
                assertArrayEquals(newSession + prefix, first.sent.toByteArray())
                assertArrayEquals(newSession + prefix + Probe.optics.packet(vrs, true), next.sent.toByteArray())
            }
        }
    }

    @Test fun vid4OpacityFollowsDecodedTimestampForBothCanvases() {
        for (height in listOf(2176, 3136)) {
            val half = stereoFrame().also { ByteBuffer.wrap(it).putInt(96, 128) }
            val stream = open(vid4(height) + eyes + half + stereoFrame(2))
            val queue = SurfaceFrames()
            val optics = requireNotNull(stream.optics)
            queue.submit(1, FrameMetadata(stream.readFrame(), optics))
            queue.submit(2, FrameMetadata(stream.readFrame(), optics))
            val dest = FloatArray(38)
            queue.latch(1).publish(dest)
            assertEquals(.5f, dest[35], 0f)
            queue.latch(2).publish(dest)
            assertEquals(1f, dest[35], 0f)
        }
    }

    @Test fun liveMaskIsSeparateFromMutableRg8AndChangesOnTheCorrectPair() {
        val rgba = ByteArray(AUX_SIZE) { if (it % 2 == 0) -1 else 41 }
        fun compressed(): ByteArray {
            val bytes = ByteArrayOutputStream()
            DeflaterOutputStream(bytes).use { it.write(rgba) }
            return bytes.toByteArray()
        }
        fun packet(id: Long, plane: ByteArray): ByteArray {
            val header = stereoFrame(id).copyOf(124)
            ByteBuffer.wrap(header).putInt(120, plane.size)
            return header + plane + stereoPayload()
        }
        val opaque = compressed()
        rgba[0] = 16
        rgba[2 * 960] = 32
        rgba[AUX_SIZE - 2] = 47
        val first = compressed()
        rgba[0] = 22
        val second = compressed()
        val corrupted = second.clone().also { it[it.lastIndex] = (it.last() + 1).toByte() }
        for (height in listOf(2176, 3136)) {
            val stream = open(vid4(height) + eyes + packet(1, opaque) + packet(2, opaque) +
                packet(3, first) + packet(4, first) + packet(5, second) + packet(6, opaque) +
                packet(7, second) + packet(8, corrupted))
            assertNull(stream.readLiveFrame().mask)
            assertNull(stream.readLiveFrame().mask)
            val one = stream.readLiveFrame()
            val metadata = FrameMetadata(one, requireNotNull(stream.optics))
            val two = stream.readLiveFrame()
            val three = stream.readLiveFrame()
            assertNull(stream.readLiveFrame().mask)
            assertSame(one.auxiliary, three.auxiliary)
            assertSame(metadata.mask, two.mask)
            val mask = requireNotNull(metadata.mask)
            assertEquals(AUX_SIZE / 2, mask.size)
            assertEquals(16, mask[0].toInt())
            assertEquals(32, mask[960].toInt())
            assertEquals(47, mask.last().toInt())
            assertEquals(22, requireNotNull(three.mask)[0].toInt())
            assertEquals(22, requireNotNull(stream.readLiveFrame().mask)[0].toInt())
            assertThrows(IllegalArgumentException::class.java) { stream.readLiveFrame() }
        }
    }

    @Test fun vrsFollowsTheSelectedStereoPairAndPreservesAlphaAndRotation() {
        val on = stereoFrame(2).also { ByteBuffer.wrap(it).putInt(96, 128).putInt(116, 24) }
        val stream = negotiate(vid4() + eyes + stereoFrame() + on + stereoFrame(3))
            .accept(Probe.optics, peripheralVrs = true)
        assertArrayEquals(prefix + "XRD1".toByteArray() + eyes.copyOfRange(4, 92), output.toByteArray())
        val queue = SurfaceFrames()
        for (pts in 1L..3L) {
            queue.submit(pts, FrameMetadata(stream.readLiveFrame(), requireNotNull(stream.optics)))
        }
        val native = FloatArray(38)
        for (pts in 1L..3L) {
            queue.latch(pts).publish(native)
            assertEquals(1f, native[34], 0f)
            assertEquals(if (pts == 2L) .5f else 1f, native[35], 0f)
            assertEquals(if (pts == 2L) 1f else 0f, native[36], 0f)
        }
    }

    @Test fun vrsRequiresAnExplicitOptInAndOnlyPermitsVid4Controls() {
        fun flagged(flags: Int) = stereoFrame().also { ByteBuffer.wrap(it).putInt(116, flags) }
        assertThrows(IllegalArgumentException::class.java) { open(vid4() + eyes + flagged(24)).readLiveFrame() }
        for (flags in listOf(0, 9, 16, 25, 26, 28, 40, -1)) {
            assertThrows(IllegalArgumentException::class.java) {
                negotiate(vid4() + eyes + flagged(flags)).accept(Probe.optics, peripheralVrs = true).readLiveFrame()
            }
        }
    }

    @Test fun vid4KeepsTheEyeRangesAndDirectFocusCoordinates() {
        val stream = open(vid4() + eyes + stereoFrame() + stereoFrame(2))
        stream.sendPose(Probe.pose)
        assertArrayEquals(prefix + Probe.optics.packet(false,true) + Probe.pose.packet(true), output.toByteArray())
        val f = stream.readFrame()
        assertEquals(avcLeft.size, f.leftBytes)
        assertEquals(avcLeft.size, f.rightBytes)
        assertArrayEquals(avcLeft, f.video.copyOfRange(0, f.leftBytes))
        assertArrayEquals(avcLeft, f.video.copyOfRange(f.leftBytes, f.leftBytes + f.rightBytes))
        val native = FloatArray(38)
        FrameMetadata(f, requireNotNull(stream.optics)).publish(native)
        assertArrayEquals(floatArrayOf(1527f, 3652f, 2577f, 2602f, 0f, 1f), native.copyOfRange(29, 35), 0f)
        assertEquals(2L, stream.readFrame().id)
        for ((offset, value) in listOf(80 to 1502, 84 to 3651, 88 to 3677, 92 to 1440, 116 to 0, 116 to 2, 116 to 9)) {
            val bad = stereoFrame().also { ByteBuffer.wrap(it).putInt(offset, value) }
            assertThrows(IllegalArgumentException::class.java) { open(vid4() + eyes + bad).readFrame() }
        }
        assertThrows(IllegalArgumentException::class.java) { open(vid4() + eyes + frame).readFrame() }
    }

    @Test fun vid4ValidatesSplitBoundsAndBothAnnexBHeadersBeforeDecode() {
        val valid = stereoPayload()
        for (n in listOf(Int.MIN_VALUE, -1, 0, 3, 4, 8, valid.size - 7, valid.size, Int.MAX_VALUE)) {
            val bad = valid.copyOf()
            ByteBuffer.wrap(bad).order(ByteOrder.LITTLE_ENDIAN).putInt(bad.size - 4, n)
            assertThrows(IllegalArgumentException::class.java) { stereoSplit(bad, VideoCodec.AVC) }
        }
        for (bad in listOf(byteArrayOf(), byteArrayOf(0, 0, 1), byteArrayOf(0, 0, 0, 1),
                byteArrayOf(0, 0, 2, 1, 0x65), byteArrayOf(0, 0, 1, -1, 5), byteArrayOf(0, 0, 1, 0, 5),
                byteArrayOf(0, 0, 1, 0x67, 0x42), byteArrayOf(0, 0, 0, 1, 0x41))) {
            assertThrows(IllegalArgumentException::class.java) { stereoSplit(stereoPayload(left = bad), VideoCodec.AVC) }
            assertThrows(IllegalArgumentException::class.java) { stereoSplit(stereoPayload(right = bad), VideoCodec.AVC) }
        }
        val oversized = stereoFrame().also { ByteBuffer.wrap(it).putInt(28, MAX_VIDEO + 1) }
        assertThrows(IllegalArgumentException::class.java) { open(vid4() + eyes + oversized).readFrame() }
        assertThrows(EOFException::class.java) {
            open(vid4() + eyes + stereoFrame().dropLast(1).toByteArray()).readFrame()
        }
    }

    @Test fun stereoOutputsPublishOnceRegardlessOfEyeOrderAndImageDrops() {
        val stream = open(vid4() + eyes + stereoFrame() + stereoFrame(2) + stereoFrame(3))
        val frames = SurfaceFrames()
        val outputs = StereoOutputs(frames, null)
        val plane = ByteArray(AUX_SIZE)
        for (pts in listOf(10L, 20L, 30L))
            outputs.queue(pts, FrameMetadata(stream.readFrame(plane), requireNotNull(stream.optics)))
        outputs.dequeued(1, 10, 12_000)
        assertEquals(1, frames.pendingCount()) // Registered before either surface release.
        assertEquals(0L, outputs.released(1, 10, 13_000, 14_000))
        outputs.dequeued(0, 10, 15_000)
        assertEquals(1, frames.pendingCount())
        assertEquals(1L, outputs.released(0, 10, 16_000, 17_000))
        assertEquals(1L, frames.latch(10).id)
        outputs.dequeued(0, 20, 21_000)
        assertEquals(0L, outputs.released(0, 20, 22_000, 23_000))
        outputs.dequeued(0, 30, 31_000)
        outputs.dequeued(1, 30, 33_000) // Right decoder skipped 20.
        assertEquals(0L, outputs.released(1, 30, 34_000, 35_000))
        assertEquals(2L, outputs.released(0, 30, 32_000, 36_000))
        assertEquals(3L, frames.latch(30).id)
        assertEquals(0, frames.pendingCount())
        assertThrows(IllegalStateException::class.java) { frames.latch(20) }
        assertThrows(IllegalStateException::class.java) { outputs.dequeued(1, 30, 38_000) }
        assertThrows(IllegalStateException::class.java) { outputs.dequeued(0, 40, 40_000) }
        assertTrue(outputs.stats().contains("decodedLeft=3 decodedRight=2 paired=2"))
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
        val stream = open(vid4() + eyes)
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
        assertArrayEquals(prefix + Probe.optics.packet(false,true) + fixture("pos1") + eye(ns, 1f, 0f) +
            next.packet() + eye(0, 0f, 1f) + last.packet() + eye(0, 0f, 1f), output.toByteArray())
    }

    @Test fun decodeTimingFollowsPtsAndStopsAtTheCaptureLimits() {
        val f = open(vid4() + eyes + stereoFrame()).readFrame()
        val file = File.createTempFile("decode-", ".csv")
        try {
            DecodeTiming(file).use { timing ->
                timing.input(f, 1_000, 1) // Never released by the decoder.
                val row = timing.input(f, 3_000, 4)
                timing.released(row, 5_000, 6_000, 7_000)
                assertEquals(-1, timing.input(f, 150_000_001_000L, 8))
                val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(3)
                while (file.readLines().size < 2 && System.nanoTime() < deadline) Thread.sleep(20)
                assertEquals(listOf(
                    "id,pose,pcUs,encodeUs,bytes,received,pts,output,before,after",
                    "${f.id},${f.pose.sampleNs},${f.totalUs},${f.encodeUs},${f.video.size},3000,4,5000,6000,7000",
                ), file.readLines())
            }
            DecodeTiming(file).use { timing ->
                repeat(15_000) { assertTrue(timing.input(f, it.toLong(), it.toLong()) >= 0) }
                assertEquals(-1, timing.input(f, 15_000, 15_000))
            }
        } finally {
            file.delete()
        }
    }

    @Test fun intentionalStopIsDistinctFromTruncatedVideo() {
        val end = "END1".toByteArray()
        val stream = open(vid4() + eyes + stereoFrame() + end)
        stream.readFrame()
        assertThrows(Stream.HostStopped::class.java) { stream.readFrame() }
        assertThrows(EOFException::class.java) {
            open(vid4() + eyes + stereoFrame().dropLast(10).toByteArray() + end).readFrame()
        }
    }

}
