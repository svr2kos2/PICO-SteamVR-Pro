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
    private val prefix = "PSP4".toByteArray(Charsets.US_ASCII)
    private val psp5 = "PSP5".toByteArray(Charsets.US_ASCII)
    private val legacy = "PSP3".toByteArray(Charsets.US_ASCII)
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
    private fun vid3() = video(4448, 2056) + ByteBuffer.allocate(16).put("VID3".toByteArray())
        .putShort(7680).putShort(7104).putShort(1000).putShort(250).putInt(3).array() + quiet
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
    private fun stereoPayload(left: ByteArray = avcLeft, right: ByteArray = avcRight) =
        left + right + ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(left.size).array()
    private fun stereoFrame(id: Long = 1, payload: ByteArray = stereoPayload()): ByteArray {
        val oldSize = ByteBuffer.wrap(frame).getInt(28)
        val header = frame.copyOf(frame.size - oldSize)
        ByteBuffer.wrap(header).putLong(4, id).putInt(28, payload.size)
            .putInt(80, 1527).putInt(84, 3652).putInt(88, 2577).putInt(92, 2602).putInt(116, 8)
        return header + payload
    }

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
    private fun negotiate(bytes: ByteArray) =
        request.negotiate(DataInputStream(bytes.inputStream()), output, Stream.Version.PSP4)
    private fun negotiate5(bytes: ByteArray) =
        request.negotiate(DataInputStream(bytes.inputStream()), output, Stream.Version.PSP5)
    private fun open(bytes: ByteArray) = negotiate(bytes).accept(Probe.optics)

    /** A deterministic socket double, including the wake-up error before our first XRF2 write. */
    private class Peer(bytes: ByteArray, abortWrite: Boolean = false, readFailure: IOException? = null) : Socket() {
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

    @Test fun everyVersionAndProjectionRetryRepeatsTheCorrectSessionHandshake() {
        for (wake in listOf(false, true)) {
            fun reply(n: Int) = if (wake) resumed else resume + ByteArray(16) { n.toByte() }
            val dynamic = Peer(reply(1))
            val preview = Peer(reply(1))
            val unsupported = Peer(reply(1))
            val interrupted = Peer(reply(2) + vid4())
            val accepted = Peer(reply(3) + vid4() + eyes)
            val peers = ArrayDeque(listOf(dynamic, preview, unsupported, interrupted, accepted))
            Startup(request) { peers.removeFirst() }.use { startup ->
                val id = sessionId.copyOf().takeIf { wake }
                val offer = startup.negotiate(hevc = true, anchors = true, resumable = true, resumeId = id)
                assertEquals(Stream.Version.PSP9, offer.version)
                val header = if (wake) resume + sessionId else newSession
                assertArrayEquals(header + "PSPR".toByteArray(), dynamic.sent.toByteArray())
                assertArrayEquals(header + "PSPN".toByteArray(), preview.sent.toByteArray())
                assertArrayEquals(header + "PSPH".toByteArray(), unsupported.sent.toByteArray())
                assertArrayEquals(id ?: ByteArray(16) { 2 }, startup.resumeId)
                id?.fill(0)
                startup.resumeId?.fill(0)
                startup.accept(Probe.optics, handsReady = true)
                assertArrayEquals(if (wake) sessionId else ByteArray(16) { 3 }, startup.resumeId)
                val wire = header + "PSP9XRH0".toByteArray() + eyes.copyOfRange(4, 92)
                assertArrayEquals(wire, interrupted.sent.toByteArray())
                assertArrayEquals(wire, accepted.sent.toByteArray())
            }
        }
    }

    @Test fun legacyCoreMaySkipNewSessionOnlyBeforeTheFirstByte() {
        for (failure in listOf(null, SocketException("Connection reset by peer"))) {
            val rejected = Peer(byteArrayOf(), readFailure = failure)
            val old = Peer(byteArrayOf())
            val accepted = Peer(vid4() + eyes)
            val peers = ArrayDeque(listOf(rejected, old, accepted))
            Startup(request) { peers.removeFirst() }.use {
                assertEquals(Stream.Version.PSP8, it.negotiate(anchors = true, resumable = true).version)
                assertNull(it.resumeId)
                it.accept(Probe.optics)
                assertArrayEquals(newSession, rejected.sent.toByteArray())
                assertArrayEquals("PSPG".toByteArray(), old.sent.toByteArray())
                assertArrayEquals("PSP8XRD0".toByteArray(), accepted.sent.toByteArray().copyOf(8))
            }
        }
        for (failure in listOf(SocketTimeoutException(), SocketException("Network is unreachable"))) {
            val peers = ArrayDeque(listOf(Peer(byteArrayOf(), readFailure = failure)))
            Startup(request) { peers.removeFirst() }.use {
                assertSame(failure, assertThrows(IOException::class.java) { it.negotiate(resumable = true) })
            }
        }
    }

    @Test fun failedOrStoppedSessionHandshakeNeverSendsTrackingOrFallsBack() {
        fun rejected(bytes: ByteArray, id: ByteArray?, error: Class<out Exception>) {
            val peer = Peer(bytes)
            val only = ArrayDeque(listOf(peer))
            Startup(request) { only.removeFirst() }.use {
                assertThrows(error) { it.negotiate(resumable = true, resumeId = id) }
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
                assertThrows(IllegalArgumentException::class.java) { it.negotiate(resumeId = invalid) }
                assertEquals(0, peer.sent.size())
            }
        }
    }

    @Test fun wakeUpAbortsIfTheHostStopsBeforeTheReplacementProjection() {
        val first = Peer(resumed + vid4() + spatial(1))
        val stopped = Peer("END1".toByteArray())
        val peers = ArrayDeque(listOf(first, stopped))
        Startup(request) { peers.removeFirst() }.use {
            assertTrue(it.negotiate(anchors = true, resumeId = sessionId).anchors)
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
                val version = if (dual) "PSP9" else "PSP8"
                val offer = startup.negotiate(hevc = dual, hands = true, controls = true)
                assertEquals(version, offer.version?.name)
                val stream = startup.accept(Probe.optics, peripheralVrs = dual, handsReady = hands)
                val tag = (if (hands) "XRH" else "XRD") + if (dual) "1" else "0"
                assertEquals(version + tag, String(peer.sent.toByteArray().copyOf(8)))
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

    @Test fun anchorNegotiationPreservesTrackingHandshakeAndDoesNotLeakOnFallback() {
        val key = UUID.fromString("00112233-4455-6677-8899-aabbccddeeff")
        val uuid = ByteArray(16) { (255 - it).toByte() }
        val values = floatArrayOf(.125f, 1.75f, -1.5f, 0f, .6f, 0f, .8f)
        val second = ByteArray(16) { it.toByte() }
        val ids = uuid + second
        val other = floatArrayOf(2f, .5f, 0f, 0f, 0f, 0f, 1f)
        val visible = listOf(VisibleAnchor(ids.anchorId(0), values.transform()),
            VisibleAnchor(ids.anchorId(16), other.transform()))
        val report = AnchorReport(1, 19, key, visible, -1, 2, second.anchorId())
        val catalog = AnchorCatalog(key, mapOf(uuid.anchorId() to AnchorProfile())).bytes()
        for (dual in listOf(false, true)) for (fallback in listOf(false, true)) {
            val rejected = Peer(byteArrayOf())
            val options = if (fallback) byteArrayOf() else spatial(1)
            val peer = Peer(vid4(flags = if (dual) 3 else 1) + options + eyes)
            val peers = ArrayDeque(if (fallback) listOf(rejected, peer) else listOf(peer))
            Startup(request) { peers.removeFirst() }.use { startup ->
                val offer = startup.negotiate(hevc = dual, hands = true, controls = true, anchors = true)
                val version = if (dual) "PSPH" else "PSPG"
                if (fallback) assertEquals(version, String(rejected.sent.toByteArray()))
                val hello = if (!fallback) version else if (dual) "PSP9" else "PSP8"
                assertEquals(hello, offer.version?.name)
                assertEquals(!fallback, offer.anchors)
                val stream = startup.accept(Probe.optics, handsReady = true)
                assertThrows(IllegalStateException::class.java) { stream.sendAnchor(report) }
                assertThrows(IllegalStateException::class.java) { stream.sendCatalog(catalog) }
                stream.sendPose(Probe.pose)
                assertThrows(IllegalStateException::class.java) { stream.sendAnchor(report) }
                if (fallback) assertThrows(IllegalStateException::class.java) { stream.sendCatalog(catalog) }
                else {
                    stream.sendCatalog(catalog)
                    assertThrows(IllegalStateException::class.java) { stream.sendCatalog(catalog) }
                    stream.sendAnchor(report)
                }
                val wire = ByteBuffer.wrap(peer.sent.toByteArray())
                fun take(n: Int) = ByteArray(n).also { wire.get(it) }
                assertEquals(hello + "XRH0", String(take(8)))
                assertArrayEquals(Probe.optics.packet().copyOfRange(4, 92), take(88))
                assertArrayEquals(Probe.pose.packet(true), take(80))
                if (!fallback) {
                    assertArrayEquals(catalog, take(catalog.size))
                    assertEquals(56 + 2 * 44, wire.remaining())
                    assertEquals("XRA3", String(take(4)))
                    assertEquals(1, wire.int)
                    assertEquals(19, wire.int)
                    assertArrayEquals(ByteArray(16) { (it * 17).toByte() }, take(16))
                    assertEquals(-1, wire.int)
                    assertEquals(2, wire.int)
                    assertArrayEquals(second, take(16))
                    assertEquals(2, wire.int)
                    assertArrayEquals(uuid, take(16))
                    values.forEach { assertEquals(it, wire.float, 0f) }
                    assertArrayEquals(second, take(16))
                    other.forEach { assertEquals(it, wire.float, 0f) }
                }
                assertFalse(wire.hasRemaining())
            }
        }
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
    private fun facePolicy(v: Stream.Version) = if (v.face) faceSwitch(0) else byteArrayOf()

    @Test fun floorUpdatesFollowTheInitialPoseAndDowngradeWithoutExtraPackets() {
        for (dual in listOf(false, true)) {
            val unsupported = Peer(resume + sessionId)
            val left = if (dual) hevcLeft else avcLeft
            val payload = stereoPayload(left, if (dual) hevcRight else avcLeft)
            val reply = resume + sessionId + vid4(flags = if (dual) 3 else 1) + spatial(2) +
                faceSwitch(0) + eyes + stereoFrame(1, payload)
            for (old in listOf(false, true)) {
                val peer = Peer(reply)
                val peers = ArrayDeque(if (old) listOf(unsupported, peer) else listOf(peer))
                Startup(request) { peers.removeFirst() }.use {
                    val version = it.negotiate(hevc = dual, anchors = true, resumable = true,
                        crown = true, setup = true, face = true, floor = true).version!!
                    assertEquals(!old, version.floor)
                    assertEquals(dual, version.dualHevc)
                    assertTrue(version.face && version.setup && version.liveAnchors)
                    val stream = it.accept(Probe.optics)
                    assertThrows(IllegalStateException::class.java) { stream.sendFloor(1, 1, 0f) }
                    stream.sendPose(Probe.pose, initial = fixture("xhi2"))
                    peer.sent.reset()
                    if (old) {
                        assertThrows(IllegalStateException::class.java) { stream.sendFloor(2, 2, .125f) }
                        assertEquals(0, peer.sent.size())
                    } else {
                        assertThrows(IllegalArgumentException::class.java) { stream.sendFloor(1, 1, Float.NaN) }
                        stream.sendFloor(2, 2, .125f)
                        val expected = ByteBuffer.allocate(16).put("XFL1".toByteArray())
                            .putInt(2).putInt(2).putFloat(.125f).array()
                        assertArrayEquals(expected, peer.sent.toByteArray())
                    }
                    assertEquals(left.size, stream.readLiveFrame().leftBytes)
                }
            }
        }
    }

    @Test fun consecutiveConnectionsNegotiateFaceWithIndependentSessionTokens() {
        val ip = "192.168.2.2"
        for (flag in listOf(0, 1)) {
            val token = FaceConsent.grant(ip, STREAM_PORT)
            assertFalse(MicConsent.consume(ip, STREAM_PORT, token))
            val allowed = FaceConsent.consume(ip, STREAM_PORT, token)
            assertTrue(allowed)
            assertFalse(FaceConsent.consume(ip, STREAM_PORT, token))
            val peer = Peer(resume + sessionId + vid4() + spatial(2) + faceSwitch(flag) + eyes)
            Startup(request) { peer }.use {
                val offer = it.negotiate(hevc = false, anchors = true, resumable = true,
                    crown = true, setup = true, face = allowed)
                assertEquals(Stream.Version.PSPU, offer.version)
                assertEquals(flag, it.accept(Probe.optics).faceEpoch and 1)
            }
        }
        assertFalse(FaceConsent.consume(ip, STREAM_PORT + 1, FaceConsent.grant(ip, STREAM_PORT)))
        assertFalse(FaceConsent.consume(ip, STREAM_PORT, null))
    }

    @Test fun olderHostFallsBackWithoutSendingFaceSamples() {
        for (dual in listOf(false, true)) {
            val unsupported = Peer(resume + sessionId)
            val previous = Peer(resume + sessionId + vid4() + spatial(2) + eyes + faceSwitch(1))
            val peers = ArrayDeque(listOf(unsupported, previous))
            Startup(request) { peers.removeFirst() }.use {
                val offer = it.negotiate(hevc = dual, anchors = true, resumable = true,
                    crown = true, setup = true, face = true)
                assertArrayEquals(newSession + (if (dual) "PSPV" else "PSPU").toByteArray(),
                    unsupported.sent.toByteArray())
                assertEquals(if (dual) Stream.Version.PSPT else Stream.Version.PSPS, offer.version)
                val stream = it.accept(Probe.optics)
                assertEquals(0, stream.faceEpoch)
                stream.sendPose(Probe.pose, initial = fixture("xhi2"))
                previous.sent.reset()
                val pose = Probe.pose.copy(id = 2)
                stream.sendPose(pose, face = Face.snapshot(3, 7, FloatArray(54)))
                assertArrayEquals(pose.packet(true), previous.sent.toByteArray())
                assertThrows(IllegalArgumentException::class.java) { stream.readLiveFrame() }
            }
        }
    }

    @Test fun faceHandshakeAndCaptureAcknowledgementFollowPoseAndOptionalHands() {
        val live = faceSwitch(1) + stereoFrame(1, stereoPayload(avcLeft, avcLeft)) +
            faceSwitch(0) + stereoFrame(2) + faceSwitch(1) + stereoFrame(3)
        val input = DataInputStream((vid4() + spatial(2) + faceSwitch(0) + eyes + live).inputStream())
        val offer = request.negotiate(input, output, Stream.Version.PSPU)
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
                output, Stream.Version.PSPV)
            assertThrows(reason) { negotiate(invalid) }
            val stream = negotiate(faceSwitch(1) + eyes + invalid).accept(Probe.optics)
            stream.sendPose(Probe.pose, initial = fixture("xhi2"))
            assertThrows(reason) { stream.readLiveFrame() }
        }
        val first = Peer(resumed + offer + faceSwitch(1))
        val second = Peer(resumed + offer + faceSwitch(0) + eyes)
        val peers = ArrayDeque(listOf(first, second))
        Startup(request) { peers.removeFirst() }.use {
            it.negotiate(hevc = true, anchors = true, resumeId = sessionId, crown = true, setup = true, face = true)
            assertEquals(2, it.accept(Probe.optics).faceEpoch)
            assertArrayEquals(first.sent.toByteArray(), second.sent.toByteArray())
        }
    }

    @Test fun crownUsesSharedWireExamplesOnlyAfterTheFirstPose() {
        for (modern in listOf(false, true)) for (dual in listOf(false, true)) {
            val command = fixture(if (modern) "xhc2" else "xhc1")
            val report = fixture(if (modern) "xhi2" else "xhi1")
            val idr = if (dual) stereoPayload(hevcLeft, hevcRight) else stereoPayload(avcLeft, avcLeft)
            val peer = Peer(vid4(flags = if (dual) 3 else 1) + spatial(1) + eyes + command + command +
                stereoFrame(1, idr))
            Startup(request) { peer }.use { startup ->
                val offer = startup.negotiate(hevc = dual, anchors = true, crown = true, setup = modern)
                val version = if (modern) (if (dual) "PSPL" else "PSPK") else if (dual) "PSPJ" else "PSPI"
                assertEquals(version, offer.version?.name)
                assertTrue(offer.anchors)
                val stream = startup.accept(Probe.optics, handsReady = true)
                assertThrows(IllegalStateException::class.java) { stream.sendCrown(report) }
                val state = CrownState(if (modern) 19 else 0)
                val setup = SetupSnapshot(true, true, 10)
                val nonce = ByteArray(16) { (it + 1).toByte() }
                state.configure(false, false)
                val initial = if (modern) setup.packet(state, false, null, nonce) else null
                if (modern) assertThrows(IllegalArgumentException::class.java) { stream.sendPose(Probe.pose) }
                stream.sendPose(Probe.pose, initial = initial)
                val catalog = AnchorCatalog(UUID.randomUUID(), emptyMap()).bytes()
                stream.sendCatalog(catalog)
                var accepted = 0
                stream.readLiveFrame(onCrown = { word ->
                    assertEquals((7 shl 6) or (if (modern) 35 else 19), word)
                    if (state.accepts(word, true)) {
                        accepted++
                        state.accept(word)
                    }
                })
                assertEquals(1, accepted)
                state.configure(true, false)
                state.configure(true, true, navigating = modern)
                repeat(if (modern) 9 else 10) { state.packet(true, true, true) }
                repeat(41) { state.turn(-30) }
                state.turn(-27)
                for (scan in listOf(212, 172)) {
                    state.key(scan, true, false, 0)
                    state.key(scan, false, false, 1)
                }
                state.key(172, true, false, 2)
                stream.sendCrown(if (modern) setup.packet(state, true, PassthroughReport(true, true, false), nonce)
                    else state.packet(true, true, true))
                val hello = (version + "XRH0").toByteArray()
                assertArrayEquals(hello + eyes.copyOfRange(4, 92) + Probe.pose.packet(true) +
                    (initial ?: byteArrayOf()) + catalog + report,
                    peer.sent.toByteArray())
            }
        }
    }

    @Test fun setupFallsBackToTheLegacyInputVersionWithoutSendingExtendedPackets() {
        for (dual in listOf(false, true)) {
            val old = Peer(byteArrayOf())
            val next = Peer(vid4() + spatial(0) + eyes + fixture("xhc2"))
            val peers = ArrayDeque(listOf(old, next))
            Startup(request) { peers.removeFirst() }.use { startup ->
                val offer = startup.negotiate(hevc = dual, anchors = true, crown = true, setup = true)
                assertEquals(if (dual) "PSPL" else "PSPK", old.sent.toString())
                assertEquals(if (dual) "PSPJ" else "PSPI", offer.version?.name)
                val stream = startup.accept(Probe.optics)
                stream.sendPose(Probe.pose)
                assertThrows(IllegalArgumentException::class.java) { stream.sendCrown(fixture("xhi2")) }
                assertThrows(IllegalArgumentException::class.java) { stream.readLiveFrame(onCrown = { fail() }) }
            }
        }
    }

    @Test fun setupRejectsOldAndUnrecognizedCommandsEvenWhenInputIsAllowed() {
        for (invalid in listOf(fixture("xhc1"), ByteBuffer.wrap(fixture("xhc2")).putInt(4, 64 + 36).array())) {
            val peer = Peer(vid4() + spatial(0) + eyes + invalid)
            Startup(request) { peer }.use { startup ->
                startup.negotiate(anchors = true, setup = true)
                val stream = startup.accept(Probe.optics)
                assertThrows(IllegalArgumentException::class.java) { stream.readLiveFrame(onCrown = { fail() }) }
            }
        }
    }

    @Test fun crownFallsBackInPairsWithoutSendingOrAcceptingInput() {
        for (dual in listOf(false, true)) for (spatial in listOf(false, true)) {
            val first = Peer(byteArrayOf())
            val video = vid4() + (if (spatial) spatial(1) else byteArrayOf()) + eyes + fixture("xhc1")
            val second = Peer(if (spatial) video else byteArrayOf())
            val peers = ArrayDeque(listOf(first, second, Peer(video)))
            Startup(request) { peers.removeFirst() }.use { startup ->
                val offer = startup.negotiate(hevc = dual, anchors = true, crown = true)
                assertEquals(if (dual) "PSPJ" else "PSPI", first.sent.toString())
                assertEquals(if (dual) "PSPH" else "PSPG", second.sent.toString())
                assertEquals(spatial, offer.anchors)
                if (!spatial) assertEquals(if (dual) Stream.Version.PSP9 else Stream.Version.PSP8, offer.version)
                val stream = startup.accept(Probe.optics)
                stream.sendPose(Probe.pose)
                assertThrows(IllegalStateException::class.java) { stream.sendCrown(fixture("xhi1")) }
                assertThrows(IllegalArgumentException::class.java) { stream.readLiveFrame(onCrown = { fail() }) }
            }
        }
    }

    @Test fun crownRejectsTruncatedReservedOrUnnegotiatedCommands() {
        val valid = fixture("xhc1")
        fun read(command: ByteArray, receiver: ((Int) -> Unit)? = { fail() }) {
            val bytes = vid4() + spatial(0) + eyes + command
            val offer = request.negotiate(DataInputStream(bytes.inputStream()), output, Stream.Version.PSPI)
            offer.accept(Probe.optics).readLiveFrame(onCrown = receiver)
        }
        assertThrows(EOFException::class.java) { read(valid.copyOf(7)) }
        assertThrows(IllegalArgumentException::class.java) { read(valid, null) }
        for (bad in listOf(0, 19, 64 + 34, 65536 shl 6, -1)) {
            assertThrows(IllegalArgumentException::class.java) { read(ByteBuffer.wrap(valid).putInt(4, bad).array()) }
        }
    }
    private fun create(id: Int) = ByteBuffer.allocate(8).put("XAC1".toByteArray()).putInt(id).array()
    private fun preview(id: UUID) = ByteBuffer.allocate(20).put("XAP1".toByteArray())
        .putLong(id.mostSignificantBits).putLong(id.leastSignificantBits).array()

    private fun xsp(left: Int, body: ByteArray): ByteArray =
        ByteBuffer.allocate(8).put("XSP1".toByteArray()).putInt(left).array() + body

    private fun pipelinePeer(tail: ByteArray, run: (Stream, Peer) -> Unit) {
        val first = stereoFrame(1, stereoPayload(avcLeft, avcLeft))
        val peer = Peer(resumed + vid4() + spatial(1) + facePolicy(Stream.Version.PSPZ) + eyes +
            xsp(avcLeft.size, first) + tail)
        Startup(request) { peer }.use {
            it.negotiate(hevc = true, anchors = true, resumeId = sessionId,
                crown = true, setup = true, face = true, floor = true, telemetry = true)
            val stream = it.accept(Probe.optics, dynamic = true)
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
        val old = negotiate5(vid4() + eyes + packet).accept(Probe.optics)
        assertThrows(IllegalArgumentException::class.java) { old.readLiveFrame(onLeft = { fail() }) }
    }

    @Test(timeout = 5000) fun opaqueControlWaitsForInitialPosePublication() {
        val command = ByteBuffer.allocate(8).putInt(0x584c4231).putInt(1).array()
        val input = vid4() + spatial(1) + facePolicy(Stream.Version.PSPZ) + eyes +
            command + stereoFrame(1, stereoPayload(avcLeft, avcLeft))
        val peer = Peer(resumed + input)
        Startup(request) { peer }.use {
            it.negotiate(hevc = true, anchors = true, resumeId = sessionId,
                crown = true, setup = true, face = true, floor = true, telemetry = true)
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
        fun run(version: Stream.Version, value: Int) {
            val input = vid4() + spatial(1) + facePolicy(version) + eyes + control(value) +
                stereoFrame(1, stereoPayload(avcLeft, avcLeft)) + control(0) + stereoFrame(2)
            val peer = Peer(resumed + input)
            Startup(request) { peer }.use {
                it.negotiate(hevc = true, anchors = true, resumeId = sessionId,
                    crown = true, setup = true, face = true, floor = true, telemetry = version.telemetry, av1 = version.dualAv1, tenBit = version.tenBit, expandedPlanar = version.expandedPlanar)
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
        run(Stream.Version.PSPZ, 1)
        assertThrows(IllegalArgumentException::class.java) { run(Stream.Version.PSPZ, 2) }
        assertThrows(IllegalArgumentException::class.java) { run(Stream.Version.PSPX, 1) }
    }

    @Test fun telemetryBindsDisplayToTheSelectedPairAndBoundsQueues() {
        val version = Stream.Version.PSPZ
        val input = vid4() + spatial(1) + facePolicy(version) + eyes +
            stereoFrame(1, stereoPayload(avcLeft, avcLeft)) + stereoFrame(2)
        val peer = Peer(resumed + input)
        Startup(request) { peer }.use {
            it.negotiate(hevc = true, anchors = true, resumeId = sessionId,
                crown = true, setup = true, face = true, floor = true, telemetry = true)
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
                it.negotiate(hevc = true, controls = true, av1 = true, telemetry = true, tenBit = high, expandedPlanar = expanded).layout?.codec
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
        val peers = ArrayDeque(listOf(Peer(byteArrayOf()), Peer(vid4(flags = 5) + eyes)))
        Startup(request) { peers.removeFirst() }.use {
            assertEquals(Stream.Version.PSQ9,
                it.negotiate(hevc = true, controls = true, av1 = true, telemetry = true, tenBit = true).version)
        }
    }

    @Test fun directAv1UsesVideoAndTimingWithoutLauncherOptions() {
        for (fallback in listOf(false, true)) {
            val peer = Peer(vid4(flags = if (fallback) 3 else 5) + eyes)
            val peers = ArrayDeque<Peer>()
            if (fallback) peers.add(Peer(byteArrayOf()))
            peers.add(peer)
            Startup(request) { peers.removeFirst() }.use {
                val offer = it.negotiate(hevc = true, controls = true, av1 = true, telemetry = true)
                assertEquals(if (fallback) Stream.Version.PSP9 else Stream.Version.PSQ9, offer.version)
                assertEquals(if (fallback) VideoCodec.HEVC else VideoCodec.AV1, offer.layout?.codec)
                assertFalse(offer.anchors)
                it.accept(Probe.optics)
            }
        }
    }

    @Test fun av1RequiresNegotiationAndTwoCompleteVisibleKeys() {
        val key = byteArrayOf(18, 0, 10, 4, 0, 0, 0, 0, 26, 2, 16, 0, 34, 1, 42)
        val pred = byteArrayOf(50, 3, 48, 0, 1)
        val peer = Peer(resumed + vid4(flags = 5) + spatial(1) + facePolicy(Stream.Version.PSQ1) +
            eyes + stereoFrame(1, stereoPayload(key, key)) + stereoFrame(2, stereoPayload(pred, pred)) +
            resize(vid4(flags = 3)) + stereoFrame(3, stereoPayload(hevcLeft, hevcRight)) +
            resize(vid4(flags = 5)) + stereoFrame(4, stereoPayload(key, pred)))
        Startup(request) { peer }.use {
            val offer = it.negotiate(hevc = true, anchors = true, resumeId = sessionId,
                crown = true, setup = true, face = true, floor = true, telemetry = true, av1 = true)
            assertEquals(Stream.Version.PSQ1, offer.version)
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
        val old = ArrayDeque(listOf(Peer(resumed), Peer(resumed + vid4(flags = 3) + spatial(1) +
            facePolicy(Stream.Version.PSPZ) + eyes)))
        Startup(request) { old.removeFirst() }.use {
            assertEquals(Stream.Version.PSPZ, it.negotiate(hevc = true, anchors = true, resumeId = sessionId,
                crown = true, setup = true, face = true, floor = true, telemetry = true, av1 = true).version)
        }
    }

    @Test fun telemetryFallsBackWithoutLeakingReports() {
        for ((latest, previous) in mapOf(Stream.Version.PSPY to Stream.Version.PSPW,
                Stream.Version.PSPZ to Stream.Version.PSPX)) {
            val unsupported = Peer(resumed)
            val accepted = Peer(resumed + vid4() + spatial(1) + facePolicy(previous) + eyes)
            val peers = ArrayDeque(listOf(unsupported, accepted))
            Startup(request) { peers.removeFirst() }.use {
                val offer = it.negotiate(hevc = latest.dualHevc, anchors = true, resumeId = sessionId,
                    crown = true, setup = true, face = true, floor = true, telemetry = true)
                assertEquals(previous, offer.version)
                assertArrayEquals(resume + sessionId + latest.name.toByteArray(), unsupported.sent.toByteArray())
                val stream = it.accept(Probe.optics)
                stream.sendPose(Probe.pose, initial = fixture("xhi2"))
                assertThrows(IllegalStateException::class.java) { stream.sendTiming(ByteArray(84)) }
            }
        }
    }

    @Test fun previewCommandFollowsCatalogAndReturnsToTheSameSession() {
        val target = UUID.randomUUID()
        val catalog = AnchorCatalog(UUID.randomUUID(), mapOf(target to AnchorProfile())).bytes()
        for (version in Stream.Version.entries.filter { it.preview }) {
            val offer = vid4() + spatial(1) + facePolicy(version) + eyes
            val active = Peer(resume + sessionId + offer + preview(target) + stereoFrame(1, stereoPayload(avcLeft, avcLeft)))
            val id = Startup(request) { active }.use { startup ->
                val negotiated = startup.negotiate(hevc = version.dualHevc, anchors = true, resumable = true,
                    crown = version.crown, setup = version.setup, liveAnchors = version.liveAnchors, face = version.face,
                    floor = version.floor, telemetry = version.telemetry, av1 = version.dualAv1, tenBit = version.tenBit, expandedPlanar = version.expandedPlanar)
                assertEquals(version, negotiated.version)
                val stream = startup.accept(Probe.optics)
                stream.sendPose(Probe.pose, initial = if (version.setup) fixture("xhi2") else null)
                stream.sendCatalog(catalog)
                val requested = mutableListOf<UUID>()
                assertEquals(1L, stream.readLiveFrame(onPreview = { requested.add(it) }).id)
                assertEquals(listOf(target), requested)
                startup.resumeId
            }
            val back = Peer(resumed + offer)
            Startup(request) { back }.use {
                it.negotiate(hevc = version.dualHevc, anchors = true, resumable = true, resumeId = id,
                    crown = version.crown, setup = version.setup, liveAnchors = version.liveAnchors, face = version.face,
                    floor = version.floor, telemetry = version.telemetry, av1 = version.dualAv1, tenBit = version.tenBit, expandedPlanar = version.expandedPlanar)
                assertArrayEquals(resume + sessionId + version.name.toByteArray(), back.sent.toByteArray())
            }
        }
    }

    @Test fun liveAnchorNegotiationFallsBackToMatchingPreviewAndRetainsResumeId() {
        val versions = mapOf(Stream.Version.PSPQ to Stream.Version.PSPM, Stream.Version.PSPR to Stream.Version.PSPN,
            Stream.Version.PSPS to Stream.Version.PSPO, Stream.Version.PSPT to Stream.Version.PSPP)
        for ((first, previous) in versions) {
            val unsupported = Peer(resumed)
            val accepted = Peer(resumed + vid4() + spatial(1) + eyes)
            val peers = ArrayDeque(listOf(unsupported, accepted))
            Startup(request) { peers.removeFirst() }.use {
                val offer = it.negotiate(hevc = first.dualHevc, anchors = true, resumeId = sessionId,
                    crown = first.crown, setup = first.setup)
                assertArrayEquals(resume + sessionId + first.name.toByteArray(), unsupported.sent.toByteArray())
                assertArrayEquals(resume + sessionId + previous.name.toByteArray(), accepted.sent.toByteArray())
                assertEquals(previous, offer.version)
                assertTrue(offer.anchors)
                assertFalse(offer.switchableAnchors)
                assertArrayEquals(sessionId, it.resumeId)
            }
        }
    }

    @Test fun projectionRetryCanChangeAlignmentButCannotChangeConsent() {
        for ((initial, retry) in listOf(1 to 2, 2 to 1, 0 to 1, 2 to 0)) {
            val first = Peer(resumed + vid4() + spatial(initial))
            val second = Peer(resumed + vid4() + spatial(retry) + eyes)
            val peers = ArrayDeque(listOf(first, second))
            Startup(request) { peers.removeFirst() }.use {
                val offer = it.negotiate(anchors = true, resumeId = sessionId)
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
        for (version in Stream.Version.entries.filter { it.liveAnchors }) {
            val input = vid4() + spatial(2) + facePolicy(version) + eyes + spatial(1) + stereoFrame(1, stereoPayload(avcLeft, avcLeft)) +
                spatial(0) + stereoFrame(2) + spatial(1) + stereoFrame(3)
            val peer = Peer(resume + sessionId + input)
            Startup(request) { peer }.use { startup ->
                val offer = startup.negotiate(hevc = version.dualHevc, anchors = true, resumable = true,
                    crown = version.crown, setup = version.setup, face = version.face)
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

    @Test fun wakeAfterDesktopEnablesAlignmentRequestsPermissionOnceForTheSelectedPC() {
        var prompts = 0
        val permission = AnchorPermission { prompts++ }
        fun connect(id: ByteArray?, policy: Int): ByteArray {
            val response = if (id == null) resume + sessionId else resumed
            val peer = Peer(response + vid4() + spatial(policy) + eyes)
            return Startup(request) { peer }.use { startup ->
                val offer = startup.negotiate(anchors = true, resumable = true, resumeId = id)
                assertTrue(offer.switchableAnchors)
                val stream = startup.accept(Probe.optics)
                stream.sendPose(Probe.pose)
                val access = LiveAnchorAccess<ByteArray>(
                    ui = { it.run() },
                    wanted = { stream.activeAnchorEpoch != 0 },
                    allowed = { false },
                    permission = permission,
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
        assertEquals(0, prompts)
        assertArrayEquals(id, connect(id, 1))
        assertEquals(1, prompts)
        permission.decision.complete(false)
        assertArrayEquals(id, connect(id, 1))
        assertEquals(1, prompts)
    }

    @Test fun queuedEnableAfterPermissionCompletesWhileOffIsNotLost() {
        val ui = ArrayDeque<Runnable>()
        val permission = AnchorPermission {}
        var enabled = true
        var granted = false
        var reads = 0
        var published = 0
        val access = LiveAnchorAccess(
            ui = { ui.addLast(it) },
            wanted = { enabled },
            allowed = { granted },
            permission = permission,
            open = { reads++; CompletableFuture.completedFuture(Unit) },
            attach = { published++ },
            failed = { fail() },
        )
        access()
        ui.removeFirst().run()
        enabled = false
        granted = true
        permission.decision.complete(true)
        // The switch task is already queued when the permission callback observes OFF.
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
                startup.negotiate(anchors = true, resumable = true)
                val stream = startup.accept(Probe.optics)
                stream.sendPose(Probe.pose)
                peer.sent.reset()
                val disk = CompletableFuture<ByteArray>()
                var requests = 0
                val permission = AnchorPermission { requests++ }
                var reads = 0
                var allowed = false
                var failures = 0
                val access = LiveAnchorAccess(
                    ui = { it.run() },
                    wanted = { stream.activeAnchorEpoch != 0 && !stream.catalogSent },
                    allowed = { allowed },
                    permission = permission,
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
                assertEquals(1, requests)
                assertEquals(0, reads)
                allowed = result != "denied" && result != "cancelled"
                if (result == "cancelled") permission.decision.cancel(false) else permission.decision.complete(allowed)
                assertEquals(if (allowed) 1 else 0, reads)
                frame(4)
                assertFalse(stream.catalogSent)
                if (result == "disabled") frame(5)
                if (result == "revoked") allowed = false
                if (result == "disk failure") disk.completeExceptionally(IOException()) else disk.complete(catalog)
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
        fun receive(version: Stream.Version, initial: Int, packet: ByteArray) {
            val wire = vid4() + spatial(initial) + eyes + packet
            val stream = request.negotiate(DataInputStream(wire.inputStream()), output, version).accept(Probe.optics)
            stream.sendPose(Probe.pose)
            stream.readLiveFrame(onAnchorSync = { fail() }, onAnchorRequest = { fail() })
        }
        for ((version, policy, packet) in listOf(
            Triple(Stream.Version.PSPM, 1, spatial(1)), Triple(Stream.Version.PSPM, 2, spatial(1)),
            Triple(Stream.Version.PSPQ, 0, spatial(1)), Triple(Stream.Version.PSPQ, 3, spatial(1)),
            Triple(Stream.Version.PSPQ, 2, spatial(2)), Triple(Stream.Version.PSPQ, 1, spatial(-1)),
            Triple(Stream.Version.PSPQ, 2, create(3)), Triple(Stream.Version.PSPQ, 1, create(3)),
        )) assertThrows(IllegalArgumentException::class.java) { receive(version, policy, packet) }
        assertThrows(EOFException::class.java) { receive(Stream.Version.PSPQ, 2, spatial(1).copyOf(7)) }
    }

    @Test fun previewRequiresNegotiationPermissionAndACompleteNonzeroUuid() {
        val target = UUID.randomUUID()
        fun receive(packet: ByteArray, version: Stream.Version = Stream.Version.PSPM, catalog: Boolean = true) {
            val wire = vid4() + spatial(1) + eyes + packet
            val stream = request.negotiate(DataInputStream(wire.inputStream()), output, version).accept(Probe.optics)
            stream.sendPose(Probe.pose)
            if (catalog) stream.sendCatalog(AnchorCatalog(UUID.randomUUID(), mapOf(target to AnchorProfile())).bytes())
            stream.readLiveFrame(onPreview = { fail() })
        }
        assertThrows(IllegalArgumentException::class.java) { receive(preview(target), Stream.Version.PSPG) }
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
            startup.negotiate(anchors = true)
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
                startup.negotiate(anchors = true)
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
        for (option in listOf(spatial(2), spatial(-1), create(1))) {
            Startup(request) { Peer(vid4() + option) }.use { startup ->
                assertThrows(IllegalArgumentException::class.java) { startup.negotiate(anchors = true) }
            }
        }
        Startup(request) { Peer(vid4() + spatial(1).copyOf(7)) }.use { startup ->
            assertThrows(EOFException::class.java) { startup.negotiate(anchors = true) }
        }
        val peers = ArrayDeque(listOf(Peer(vid4() + spatial(0)), Peer(vid4() + spatial(1) + eyes)))
        Startup(request) { peers.removeFirst() }.use { startup ->
            assertFalse(startup.negotiate(anchors = true).anchors)
            assertThrows(IllegalArgumentException::class.java) { startup.accept(Probe.optics) }
        }
    }

    @Test fun disabledSpatialDataStopsRequestsAndReportsButLeavesVideoAvailable() {
        for (command in listOf(create(7), remove(8, UUID.randomUUID()))) {
            val first = stereoFrame(1, stereoPayload(avcLeft, avcLeft))
            val peer = Peer(vid4() + spatial(0) + eyes + first + command)
            Startup(request) { peer }.use { startup ->
                assertFalse(startup.negotiate(anchors = true).anchors)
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
                startup.negotiate(anchors = true)
                val stream = startup.accept(Probe.optics)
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
                startup.negotiate(controls = true, anchors = anchors)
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
            startup.negotiate(anchors = true)
            val stream = startup.accept(Probe.optics)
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
                startup.negotiate(anchors = true)
                val stream = startup.accept(Probe.optics)
                val error = assertThrows(Exception::class.java) { stream.readLiveFrame(onAnchorRequest = { fail() }) }
                if (command.size == 24) assertTrue(error is IllegalArgumentException) else assertTrue(error is EOFException)
            }
        }
    }

    @Test fun controlFallbackRetainsHandsButForbidsUnnegotiatedCommands() {
        for (dual in listOf(false, true)) {
            val rejected = Peer(byteArrayOf())
            val old = Peer(vid4() + eyes + ctl(1) + stereoFrame())
            val peers = ArrayDeque(listOf(rejected, old))
            Startup(request) { peers.removeFirst() }.use { startup ->
                val reply = startup.negotiate(hevc = dual, hands = true, controls = true)
                assertEquals(if (dual) "PSP9" else "PSP8", String(rejected.sent.toByteArray()))
                val expected = if (dual) "PSP7" else "PSP6"
                assertEquals(expected, reply.version?.name)
                val stream = startup.accept(Probe.optics, handsReady = true)
                assertEquals(expected + "XRH0", String(old.sent.toByteArray().copyOf(8)))
                assertThrows(IllegalArgumentException::class.java) { stream.readLiveFrame({ fail() }) }
            }
            val truncated = Peer("PVS".toByteArray())
            Startup(request) { truncated }.use {
                assertThrows(EOFException::class.java) { it.negotiate(hevc = dual, hands = true, controls = true) }
                assertEquals(1, truncated.connections)
            }
        }
    }

    @Test fun malformedControlsNeverReachTheirTargets() {
        fun stream(packet: ByteArray) = request.negotiate(
            DataInputStream((vid4() + eyes + packet).inputStream()), output, Stream.Version.PSP8).accept(Probe.optics)
        for (bad in listOf(ctl(0), ctl(32), ctl(1, pass = .5f), ctl(2, alpha = Float.NaN),
            ctl(4, volume = 1.1f), ctl(8, brightness = -1f), ctl(31, mute = .99f))) {
            assertThrows(IllegalArgumentException::class.java) { stream(bad).readLiveFrame({ fail() }) }
        }
        assertThrows(EOFException::class.java) { stream(ctl(31).copyOf(27)).readLiveFrame({ fail() }) }
        assertThrows(IllegalArgumentException::class.java) { stream(ctl(1)).readLiveFrame() }
    }

    @Test fun armAndOverlayOptionsRequireSetupAndAnExplicitExtendedUpdate() {
        fun stream(version: Stream.Version, body: ByteArray): Stream {
            val bytes = vid4() + spatial(0) + eyes + body + stereoFrame(1, stereoPayload(avcLeft, avcLeft))
            return request.negotiate(DataInputStream(bytes.inputStream()), output, version).accept(Probe.optics)
        }
        for (version in listOf(Stream.Version.PSPK, Stream.Version.PSPL)) {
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
        for (legacy in listOf(Stream.Version.PSPI, Stream.Version.PSPJ)) {
            assertThrows(IllegalArgumentException::class.java) {
                stream(legacy, ctl(0xe3)).readLiveFrame({ fail() })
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
                val offer = startup.negotiate(hevc = dual, hands = true)
                val version = if (dual) "PSP7" else "PSP6"
                assertEquals(version, offer.version?.name)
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
                assertArrayEquals((version + if (dual) "XRH1" else "XRH0").toByteArray(), take(8))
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

    @Test fun noHandTrafficWithoutTrackersOrAfterLegacyFallback() {
        for (dual in listOf(false, true)) for (fallback in listOf(false, true)) {
            val host = Peer(vid4() + eyes)
            val rejected = Peer(byteArrayOf())
            val peers = ArrayDeque(if (fallback) listOf(rejected, host) else listOf(host))
            Startup(request) { peers.removeFirst() }.use { startup ->
                val offer = startup.negotiate(hevc = dual, hands = true)
                val modern = if (dual) "PSP7" else "PSP6"
                if (fallback) assertEquals(modern, String(rejected.sent.toByteArray()))
                val expected = if (!fallback) modern else if (dual) "PSP5" else "PSP4"
                assertEquals(expected, offer.version?.name)
                // Even if a caller reports ready after fallback, stay on XRD.
                val stream = startup.accept(Probe.optics, dynamic = true, handsReady = fallback)
                val next = Probe.pose.copy(id = 2)
                stream.sendPose(Probe.pose)
                stream.sendPose(next, hands = Hands.snapshot(0, 0, FloatArray(366)))
                assertArrayEquals((expected + "XRD0").toByteArray() + Probe.optics.packet().copyOfRange(4, 92) +
                    Probe.pose.packet(true) + next.packet(true), host.sent.toByteArray())
            }
        }
        assertThrows(IllegalArgumentException::class.java) {
            request.negotiate(DataInputStream(vid4(flags = 3).inputStream()), output, Stream.Version.PSP6)
        }
    }

    @Test fun handProjectionRetryPreservesCapabilityAndCodecChange() {
        val interrupted = Peer(vid4())
        val replacement = Peer(vid4() + eyes + resize(vid4(flags = 3)) +
            stereoFrame(payload = stereoPayload(hevcLeft, hevcRight)))
        val peers = ArrayDeque(listOf(interrupted, replacement))
        Startup(request) { peers.removeFirst() }.use { startup ->
            startup.negotiate(hevc = true, hands = true)
            val stream = startup.accept(Probe.optics, handsReady = true)
            assertEquals("PSP7XRH0", String(interrupted.sent.toByteArray().copyOf(8)))
            assertArrayEquals(interrupted.sent.toByteArray(), replacement.sent.toByteArray())
            stream.readLiveFrame { _, layout -> assertEquals(VideoCodec.HEVC, layout.codec) }
            assertArrayEquals(interrupted.sent.toByteArray() + ready(5184), replacement.sent.toByteArray())
        }
    }

    @Test fun psp5FallbackOnlyOnNoReplyAndPsp4CannotReceiveDualHevc() {
        val reject5 = Peer(byteArrayOf())
        val old = Peer(vid4() + eyes + resize(vid4(flags = 3)))
        val peers = ArrayDeque(listOf(reject5, old))
        Startup(request) { peers.removeFirst() }.use {
            assertEquals(Stream.Version.PSP4, it.negotiate(hevc = true).version)
            assertArrayEquals(psp5, reject5.sent.toByteArray())
            assertArrayEquals(prefix, old.sent.toByteArray())
            val stream = it.accept(Probe.optics, dynamic = true)
            assertThrows(IllegalArgumentException::class.java) { stream.readLiveFrame { _, _ -> fail() } }
        }
        val fallback = Peer(packed)
        val all = ArrayDeque(listOf(Peer(byteArrayOf()), Peer(byteArrayOf()), fallback))
        Startup(request) { all.removeFirst() }.use {
            assertEquals(Stream.Version.PSP3, it.negotiate(hevc = true).version)
            assertArrayEquals(legacy, fallback.sent.toByteArray())
        }
        for (reply in listOf(vid4().copyOf(1), "END1".toByteArray())) {
            val only = ArrayDeque(listOf(Peer(reply)))
            Startup(request) { only.removeFirst() }.use {
                assertThrows(if (reply.size == 1) EOFException::class.java else Stream.HostStopped::class.java) {
                    it.negotiate(hevc = true)
                }
            }
        }
        for (flags in listOf(0, 2, 4, 5, 7, -1)) {
            assertThrows(IllegalArgumentException::class.java) { negotiate5(vid4(flags = flags)) }
        }
        assertThrows(IllegalArgumentException::class.java) { negotiate5(vid3()) }
    }

    @Test fun psp5KeepsDynamicHandshakeAndCodecOnProjectionRetry() {
        val first = Peer(vid4(flags = 3))
        val second = Peer(vid4(flags = 3) + eyes + stereoFrame(1, stereoPayload(hevcLeft, hevcRight)))
        val peers = ArrayDeque(listOf(first, second))
        Startup(request) { peers.removeFirst() }.use {
            val offer = it.negotiate(hevc = true)
            assertEquals(VideoCodec.HEVC, offer.layout?.codec)
            val stream = it.accept(Probe.optics, dynamic = true)
            for (p in listOf(first, second)) {
                assertArrayEquals(psp5 + "XRD0".toByteArray() + eyes.copyOfRange(4, 92), p.sent.toByteArray())
            }
            assertEquals(hevcLeft.size, stream.readLiveFrame().leftBytes)
        }
        val changed = ArrayDeque(listOf(Peer(vid4()), Peer(vid4(flags = 3) + eyes)))
        Startup(request) { changed.removeFirst() }.use {
            it.negotiate(hevc = true)
            assertThrows(IllegalArgumentException::class.java) { it.accept(Probe.optics, dynamic = true) }
        }
    }

    @Test fun psp5CanSwitchCodecWithoutResizingAndChangeBothAtOnce() {
        val avcKey = stereoPayload(avcLeft, avcLeft)
        val hevcKey = stereoPayload(hevcLeft, hevcRight)
        val predicted = stereoPayload(hevc(1), hevc(0))
        val small = stereoFrame(5, hevcKey).also {
            for (offset in 80..92 step 4) ByteBuffer.wrap(it).putInt(offset, 869)
            ByteBuffer.wrap(it).putInt(116, 24)
        }
        val offer = negotiate5(vid4() + eyes + stereoFrame(1, avcKey) +
            resize(vid4(flags = 3)) + stereoFrame(2, hevcKey) + stereoFrame(3, predicted) +
            resize(vid4()) + stereoFrame(4, avcKey) +
            resize(vid4(1408, 896, 1728, 600, flags = 3)) + small)
        assertEquals(VideoCodec.AVC, offer.layout?.codec)
        val stream = offer.accept(Probe.optics, peripheralVrs = true, dynamic = true)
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
        assertArrayEquals(psp5 + "XRD1".toByteArray() + eyes.copyOfRange(4, 92) +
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
        val init = negotiate5(vid4(flags = 3) + eyes + predictive).accept(Probe.optics)
        assertThrows(IllegalArgumentException::class.java) { init.readLiveFrame() }
        val switched = negotiate5(vid4() + eyes + stereoFrame(1, stereoPayload(avcLeft, avcLeft)) +
            resize(vid4(flags = 3)) + stereoFrame(2, stereoPayload(hevcLeft, hevc(33, 34, 20)))).accept(Probe.optics)
        switched.readLiveFrame()
        assertThrows(IllegalArgumentException::class.java) { switched.readLiveFrame { _, _ -> } }
    }

    @Test fun olderCoreFallsBackOnceAndRetainsPsp3OnProjectionRetry() {
        val rejected = Peer(byteArrayOf())
        val accepted = Peer(packed)
        val rotation = frame.copyOf().also { ByteBuffer.wrap(it).putLong(4, 2).putInt(116, 8) }
        val retry = Peer(packed + eyes + frame + rotation)
        val peers = ArrayDeque(listOf(rejected, accepted, retry))
        Startup(request) { peers.removeFirst() }.use {
            assertEquals(Stream.Version.PSP3, it.negotiate().version)
            assertTrue(rejected.isClosed)
            assertArrayEquals(prefix, rejected.sent.toByteArray())
            assertArrayEquals(legacy, accepted.sent.toByteArray())
            val stream = it.accept(Probe.optics)
            assertTrue(accepted.isClosed)
            assertArrayEquals(legacy + eyes, retry.sent.toByteArray())
            assertFalse(stream.readFrame().openXrRotation)
            assertThrows(IllegalArgumentException::class.java) { stream.readFrame() }
        }
    }

    @Test fun versionFallbackNeverLoopsOrMasksTruncatedOffersAndStops() {
        val last = Peer(byteArrayOf())
        val peers = ArrayDeque(listOf(Peer(byteArrayOf()), last))
        Startup(request) { peers.removeFirst() }.use {
            assertThrows(EOFException::class.java) { it.negotiate() }
            assertArrayEquals(legacy, last.sent.toByteArray())
        }
        for (reply in listOf(packed.copyOf(1), packed.copyOf(20), "END1".toByteArray())) {
            val only = ArrayDeque(listOf(Peer(reply)))
            Startup(request) { only.removeFirst() }.use {
                if (reply.size == 4) {
                    assertThrows(Stream.HostStopped::class.java) { it.negotiate() }
                } else {
                    assertThrows(EOFException::class.java) { it.negotiate() }
                }
            }
        }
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

    @Test fun vid3DistinguishesNarrowAtlasFromSameSizeLegacyVideoAndPreservesRotation() {
        val reference = video(4448, 2056) + layout(5088, 4704, 1000, 250)
        for (bytes in listOf(reference, vid2(reference, 1))) {
            assertFalse(requireNotNull(negotiate(bytes).layout).narrowAtlas)
        }
        val rotated = frame.copyOf().also { ByteBuffer.wrap(it).putLong(4, 2).putInt(116, 8) }
        output.reset()
        val offer = negotiate(vid3() + eyes + frame + rotated)
        val layout = requireNotNull(offer.layout)
        assertTrue(layout.narrowAtlas && layout.foveated && layout.eyeTracking)
        assertEquals(7680, layout.renderWidth)
        assertEquals(7104, layout.renderHeight)
        val stream = offer.accept(Probe.optics)
        stream.sendPose(Probe.pose)
        assertArrayEquals(prefix + eyes + Probe.pose.packet(true), output.toByteArray())
        assertFalse(stream.readFrame().openXrRotation)
        assertTrue(stream.readFrame().openXrRotation)
        val flat = frame.copyOf().also { ByteBuffer.wrap(it).putInt(116, 2) }
        assertThrows(IllegalArgumentException::class.java) { open(vid3() + eyes + flat).readFrame() }
    }

    @Test fun vid3RequiresPsp4AndExactNegotiatedProfile() {
        assertThrows(IllegalArgumentException::class.java) {
            request.negotiate(DataInputStream(vid3().inputStream()), output, Stream.Version.PSP3)
        }
        for ((offset, value) in listOf(4 to 4464, 6 to 2048, 28 to 7672, 30 to 7096, 32 to 999, 34 to 251)) {
            val bad = vid3().also { ByteBuffer.wrap(it).putShort(offset, value.toShort()) }
            assertThrows(IllegalArgumentException::class.java) { negotiate(bad) }
        }
        for (flags in listOf(0, 1, 2, 7, -1)) {
            val bad = vid3().also { ByteBuffer.wrap(it).putInt(36, flags) }
            assertThrows(IllegalArgumentException::class.java) { negotiate(bad) }
        }
        assertThrows(EOFException::class.java) { negotiate(vid3().copyOf(39)) }
        assertArrayEquals(legacy + prefix.repeatBytes(12), output.toByteArray())
    }

    @Test fun vid4RequiresPsp4AndSupportedPerEyeCanvas() {
        assertThrows(IllegalArgumentException::class.java) {
            request.negotiate(DataInputStream(vid4().inputStream()), output, Stream.Version.PSP3)
        }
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
            assertTrue(layout.legend && layout.foveated && layout.eyeTracking)
            assertFalse(layout.narrowAtlas)
        }
        assertFalse(requireNotNull(negotiate(vid3()).layout).legend)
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
                    assertArrayEquals(prefix, input.readNBytes(4))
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
                startup.negotiate()
                val original = startup.socket
                val stream = startup.accept(Probe.optics, peripheralVrs = true, dynamic = true)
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
        for (bad in listOf(vid4(), vid3(), vid4(896, 896, 1728, 600),
            next.copyOf().also { ByteBuffer.wrap(it).putShort(8, 45) },
            next.copyOf().also { ByteBuffer.wrap(it).putShort(10, 1) },
            next.copyOf().also { ByteBuffer.wrap(it).putFloat(16, .066f) },
            next.copyOf().also { ByteBuffer.wrap(it).putShort(34, 400) })) {
            output.reset()
            val stream = negotiate(start + resize(bad)).accept(Probe.optics, dynamic = true)
            assertThrows(IllegalArgumentException::class.java) { stream.readLiveFrame { _, _ -> fail() } }
            assertArrayEquals(prefix + "XRD0".toByteArray() + eyes.copyOfRange(4, 92), output.toByteArray())
        }
        val old = open(start + update)
        assertThrows(IllegalArgumentException::class.java) { old.readLiveFrame { _, _ -> fail() } }
        output.reset()
        val failed = negotiate(start + update).accept(Probe.optics, dynamic = true)
        assertThrows(IllegalStateException::class.java) { failed.readLiveFrame { _, _ -> error("decoder failed") } }
        assertEquals(4 + 92, output.size())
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
            val stream = negotiate(intro + bad).accept(Probe.optics, dynamic = true)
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
                it.negotiate()
                it.accept(Probe.optics, peripheralVrs = vrs, dynamic = true)
                assertArrayEquals(prefix, first.sent.toByteArray())
                assertArrayEquals(prefix + Probe.optics.packet(vrs, true), next.sent.toByteArray())
            }
        }
    }

    @Test fun xrdFallsBackOnlyBeforeTrackingAndOnlyToOlderProjectionRequests() {
        for (vrs in listOf(false, true)) {
            val first = Peer(vid4())
            val fallback = Peer(vid4() + eyes + resize(vid4(1408, 896, 1728, 600)))
            val peers = ArrayDeque(listOf(first, fallback))
            Startup(request) { peers.removeFirst() }.use {
                it.negotiate()
                val stream = it.accept(Probe.optics, peripheralVrs = vrs, dynamic = true)
                assertArrayEquals(prefix + Probe.optics.packet(vrs, true), first.sent.toByteArray())
                assertArrayEquals(prefix + Probe.optics.packet(vrs), fallback.sent.toByteArray())
                assertThrows(IllegalArgumentException::class.java) { stream.readLiveFrame { _, _ -> fail() } }
            }
        }
        val classic = Peer(vid4() + eyes)
        val peers = ArrayDeque(listOf(Peer(vid4()), Peer(vid4()), classic))
        Startup(request) { peers.removeFirst() }.use {
            it.negotiate()
            it.accept(Probe.optics, peripheralVrs = true, dynamic = true)
            assertArrayEquals(prefix + eyes, classic.sent.toByteArray())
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
        assertArrayEquals(prefix + "XRV1".toByteArray() + eyes.copyOfRange(4, 92), output.toByteArray())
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
        output.reset()
        val bad = frame.copyOf().also { ByteBuffer.wrap(it).putInt(116, 24) }
        val old = negotiate(vid3() + eyes + bad).accept(Probe.optics, peripheralVrs = true)
        assertArrayEquals(prefix + eyes, output.toByteArray())
        assertThrows(IllegalArgumentException::class.java) { old.readLiveFrame() }
    }

    @Test fun aHostClosingOnXrv1CanRetryWithClassicOptics() {
        val first = Peer(vid4())
        val next = Peer(vid4() + eyes + stereoFrame())
        val peers = ArrayDeque(listOf(first, next))
        Startup(request) { peers.removeFirst() }.use {
            it.negotiate()
            val stream = it.accept(Probe.optics, peripheralVrs = true)
            assertArrayEquals(prefix + "XRV1".toByteArray() + eyes.copyOfRange(4, 92), first.sent.toByteArray())
            assertArrayEquals(prefix + eyes, next.sent.toByteArray())
            assertFalse(stream.readLiveFrame().peripheralVrs)
        }
    }

    @Test fun vid4KeepsTheEyeRangesAndDirectFocusCoordinates() {
        val stream = open(vid4() + eyes + stereoFrame() + stereoFrame(2))
        stream.sendPose(Probe.pose)
        assertArrayEquals(prefix + eyes + Probe.pose.packet(true), output.toByteArray())
        val f = stream.readFrame()
        assertEquals(avcLeft.size, f.leftBytes)
        assertEquals(avcRight.size, f.rightBytes)
        assertArrayEquals(avcLeft, f.video.copyOfRange(0, f.leftBytes))
        assertArrayEquals(avcRight, f.video.copyOfRange(f.leftBytes, f.leftBytes + f.rightBytes))
        val native = FloatArray(38)
        FrameMetadata(f, requireNotNull(stream.optics)).publish(native)
        assertArrayEquals(floatArrayOf(1527f, 3652f, 2577f, 2602f, 0f, 1f), native.copyOfRange(29, 35), 0f)
        assertEquals(2L, stream.readFrame().id)
        for ((offset, value) in listOf(80 to 1502, 84 to 3651, 88 to 3677, 92 to 1440, 116 to 0, 116 to 2, 116 to 9)) {
            val bad = stereoFrame().also { ByteBuffer.wrap(it).putInt(offset, value) }
            assertThrows(IllegalArgumentException::class.java) { open(vid4() + eyes + bad).readFrame() }
        }
        assertThrows(IllegalArgumentException::class.java) { open(packed + eyes + stereoFrame()).readFrame() }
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

    @Test fun rotationChangesFollowTheLatchedImageForPackedAndUniformFrames() {
        for ((header, base) in listOf(packed to 0, uniform to 2)) {
            fun packet(id: Long, flags: Int) = frame.copyOf().also {
                ByteBuffer.wrap(it).putLong(4, id).putInt(116, base or flags)
            }
            val stream = open(header + eyes + packet(1, 8) + packet(2, 0) + packet(3, 16))
            val applied = requireNotNull(stream.optics)
            val plane = ByteArray(AUX_SIZE)
            val queue = SurfaceFrames()
            queue.submit(210, FrameMetadata(stream.readFrame(plane), applied))
            queue.submit(220, FrameMetadata(stream.readFrame(plane), applied))
            val native = FloatArray(38)
            val enabled = queue.latch(210)
            enabled.publish(native)
            assertEquals(if (base == 2) 1f else 0f, native[33], 0f)
            assertEquals(1f, native[34], 0f)
            queue.latch(220).publish(native)
            assertEquals(0f, native[34], 0f)
            enabled.publish(native)
            assertEquals(1f, native[34], 0f)
            assertThrows(IllegalArgumentException::class.java) { stream.readFrame(plane) }
        }
    }

    @Test fun metadataFollowsTheSelectedImageAndAcknowledgedEyeOffsets() {
        val accepted = eyes.copyOf()
        ByteBuffer.wrap(accepted).putFloat(4, -1.15f)
        // Different frame, pose and focus coordinates for the next picture.
        val second = frame.copyOf()
        ByteBuffer.wrap(second).putLong(4, 2).putLong(12, 42).putFloat(32, .125f).putInt(80, 180).putInt(92, 216)
            .putInt(116, 8)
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
        assertEquals(2, queue.pendingCount())
        val chosen = queue.latch(220)
        assertEquals(0, queue.pendingCount())
        assertEquals(2L, chosen.id)
        assertEquals(42L, chosen.pose.id)
        val native = FloatArray(38)
        chosen.publish(native)
        assertEquals(.125f, native[0], 0f)
        assertEquals(-1.15f, native[7], 0f)
        assertEquals(applied, native.copyOfRange(7, 29).headsetOptics())
        assertArrayEquals(floatArrayOf(180f, 1332f, 1440f, 216f, 0f, 1f), native.copyOfRange(29, 35), 0f)
        assertThrows(IllegalStateException::class.java) { queue.latch(210) }
        assertThrows(IllegalStateException::class.java) { queue.latch(220) }
    }

    @Test fun decodeTimingFollowsPtsAndStopsAtTheCaptureLimits() {
        val f = open(packed + eyes + frame).readFrame()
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
        val native = FloatArray(38)
        FrameMetadata(received, requireNotNull(stream.optics)).publish(native)
        assertArrayEquals(floatArrayOf(1440f, 1332f, 900f, 1080f, 0f, 0f), native.copyOfRange(29, 35), 0f)
    }
}
