package dev.svr2k.psvrp.headset

import dev.svr2k.psvrp.headset.protocol.END1
import dev.svr2k.psvrp.headset.protocol.Stream
import java.io.DataInputStream
import java.io.EOFException
import java.io.OutputStream
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.SocketException

internal const val STREAM_PORT = 9944
private const val RSM1 = 0x52534d31
private const val OKR1 = 0x4f4b5231
private const val RESUME_ID_BYTES = 16

/** Numeric private IPv4 or loopback only. Do not resolve user input using DNS. */
internal fun lanAddress(host: String, port: Int): InetSocketAddress {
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

/** The host selects the layout before the headset decides whether to request eye access. */
internal class Connection(host: String, port: Int) {
    val address = lanAddress(host, port)

    class NoReply : EOFException("Host closed before sending a video offer")

    /** Null is permitted only for a legacy host closing on NEW1 before the first reply byte. */
    fun session(input: DataInputStream, output: OutputStream, resumeId: ByteArray?): ByteArray? {
        if (resumeId == null) {
            output.write("NEW1".toByteArray(Charsets.US_ASCII))
            output.flush()
            input.mark(1)
            val first = try {
                input.read()
            } catch (error: SocketException) {
                // Android can report either ECONNRESET or "Connection reset".
                if (error.message?.contains("reset", ignoreCase = true) != true) throw error
                return null
            }
            if (first < 0) return null
            input.reset()
        } else {
            require(resumeId.size == RESUME_ID_BYTES && resumeId.any { it != 0.toByte() })
            output.write("RSM1".toByteArray(Charsets.US_ASCII) + resumeId)
            output.flush()
        }
        val tag = input.readInt()
        if (tag == END1) throw Stream.HostStopped()
        if (resumeId != null) {
            require(tag == OKR1) { "Expected OKR1" }
            return resumeId
        }
        require(tag == RSM1) { "Expected RSM1" }
        val issued = ByteArray(RESUME_ID_BYTES)
        input.readFully(issued)
        require(issued.any { it != 0.toByte() }) { "Empty resume ID" }
        return issued
    }

    fun negotiate(input: DataInputStream, output: OutputStream, version: Stream.Version): Stream.Offer {
        output.write(version.name.toByteArray(Charsets.US_ASCII))
        output.flush()
        // Older cores close on unknown requests. Never downgrade on a timeout,
        // an explicit END1, or a malformed or truncated response.
        if (version != Stream.Version.PSP3) {
            input.mark(1)
            val first = try { input.read() } catch (_: SocketException) { -1 }
            if (first < 0) throw NoReply()
            input.reset()
        }
        return Stream.Offer.live(input, output, version)
    }
}
