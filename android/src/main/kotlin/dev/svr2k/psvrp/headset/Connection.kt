package dev.svr2k.psvrp.headset

import dev.svr2k.psvrp.headset.protocol.Stream
import java.io.DataInputStream
import java.io.EOFException
import java.io.OutputStream
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.SocketException

internal const val STREAM_PORT = 9944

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
