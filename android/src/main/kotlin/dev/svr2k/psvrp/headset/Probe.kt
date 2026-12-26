package dev.svr2k.psvrp.headset

import dev.svr2k.psvrp.headset.protocol.Config
import dev.svr2k.psvrp.headset.protocol.Eye
import dev.svr2k.psvrp.headset.protocol.Frame
import dev.svr2k.psvrp.headset.protocol.Optics
import dev.svr2k.psvrp.headset.protocol.Pose
import dev.svr2k.psvrp.headset.protocol.Stream
import dev.svr2k.psvrp.headset.protocol.Transform
import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.OutputStream
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Socket

internal data class ProbeResult(val config: Config, val frame: Frame)

/** One diagnostic frame only. Never substitutes for headset tracking in a real session. */
internal object Probe {
    private fun transform(x: Float, y: Float = 0f) = Transform(x, y, 0f, 0f, 0f, 0f, 1f)
    private fun eye(offset: Float) = Eye(-1f, 1f, 1f, -1f, transform(offset))

    val optics = Optics(eye(-.032f), eye(.032f))
    val pose = Pose(1, 1_000_000_000, transform(0f, 1.6f), .064f)

    private fun exchange(input: DataInputStream, output: OutputStream): ProbeResult {
        val stream = Stream.open(input, output, optics)
        require(stream.optics == optics) { "Unexpected diagnostic projection" }
        stream.sendPose(pose)
        val frame = stream.readFrame()
        require(frame.pose == pose) { "Frame does not match the diagnostic sample" }
        return ProbeResult(stream.config, frame)
    }

    fun offline(read: (String) -> String): ProbeResult {
        fun fixture(file: String) = read("$file.hex").filterNot(Char::isWhitespace)
            .chunked(2) { pair ->
                require(pair.length == 2)
                pair.toString().toInt(16).toByte()
            }
            .toByteArray()

        val ack = fixture("xrf2")
        val before = fixture("pvs9") + ack + fixture("frm9")
        val output = ByteArrayOutputStream()
        val input = DataInputStream(before.inputStream())
        val result = exchange(input, output)
        require(input.read() == -1 && output.toByteArray().contentEquals(ack + fixture("pos1"))) {
            "PVS9 sample mismatch"
        }
        return result
    }

    fun address(host: String, port: Int): InetSocketAddress {
        require(port in 1..65535)
        val parts = host.split('.')
        require(parts.size == 4)
        val bytes = parts.map {
            require(it.length in 1..3)
            val value = it.toInt()
            require(value in 0..255 && value.toString() == it)
            value.toByte()
        }.toByteArray()
        val ip = InetAddress.getByAddress(bytes)
        require(ip.isSiteLocalAddress || ip.isLoopbackAddress)
        return InetSocketAddress(ip, port)
    }

    /** The caller owns the socket so it can cancel an in-flight read by closing it. */
    fun connect(socket: Socket, address: InetSocketAddress): ProbeResult {
        socket.tcpNoDelay = true
        socket.soTimeout = 5_000
        socket.connect(address, 3_000)
        val input = DataInputStream(socket.getInputStream().buffered(32 * 1024))
        return exchange(input, socket.getOutputStream())
    }
}
