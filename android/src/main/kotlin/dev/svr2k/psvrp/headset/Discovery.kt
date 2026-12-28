package dev.svr2k.psvrp.headset

import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import java.net.SocketTimeoutException
import java.util.concurrent.TimeUnit

/** Discovery only supplies addresses. Streaming starts after the user selects a PC. */
internal fun discover(socket: DatagramSocket, port: Int, onPeer: (String) -> Unit = {}): List<String> {
    val query = "PSVRP_DISCOVER_1".toByteArray(Charsets.US_ASCII)
    val reply = "PSVRP_HOST_1".toByteArray(Charsets.US_ASCII)
    val peers = linkedSetOf<String>()
    socket.broadcast = true
    socket.send(DatagramPacket(query, query.size, InetAddress.getByName("255.255.255.255"), port))
    val deadline = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(1500)
    while (peers.size < 8 && !Thread.currentThread().isInterrupted) {
        val remaining = deadline - System.nanoTime()
        if (remaining <= 0) break
        // DatagramSocket.receive does not reliably wake on thread interruption.
        socket.soTimeout = (remaining / 1_000_000).toInt().coerceIn(1, 125)
        val packet = DatagramPacket(ByteArray(reply.size + 1), reply.size + 1)
        try {
            socket.receive(packet)
        } catch (_: SocketTimeoutException) {
            continue
        }
        if (packet.length != reply.size || !packet.data.copyOf(packet.length).contentEquals(reply)) continue
        val ip = packet.address.hostAddress ?: continue
        if (runCatching { lanAddress(ip, port) }.isSuccess && peers.add(ip)) onPeer(ip)
    }
    return peers.toList()
}
