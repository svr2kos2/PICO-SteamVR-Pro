package dev.svr2k.psvrp.headset

import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import java.net.SocketAddress
import java.net.SocketTimeoutException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class DiscoveryTest {
    // Never send a packet on a developer's LAN. The fake replies exercise the
    // old wire format and make it possible to assert incremental list updates.
    private class Replies(val displayed: MutableList<String>) : DatagramSocket(null as SocketAddress?) {
        private var step = 0
        override fun send(packet: DatagramPacket) {
            assertEquals("PSVRP_DISCOVER_1", packet.data.decodeToString())
            assertEquals("255.255.255.255", packet.address.hostAddress)
            assertEquals(9988, packet.port)
        }

        override fun receive(packet: DatagramPacket) {
            val next = ++step
            if (next == 1) throw SocketTimeoutException()
            if (next == 6) assertEquals(listOf("192.168.1.1"), displayed)
            val ip = when (next) {
                2 -> "203.0.113.1"
                3, 4, 5 -> "192.168.1.1"
                else -> "192.168.1.${next - 4}"
            }
            packet.address = InetAddress.getByName(ip)
            packet.data = (if (next == 3) "PSVRP_HOST_1!" else "PSVRP_HOST_1").encodeToByteArray()
            packet.port = 9988
        }
    }

    @Test fun listDistinctLanHostsAsTheyReply() {
        val displayed = mutableListOf<String>()
        Replies(displayed).use { socket ->
            val result = discover(socket, 9988) { displayed += it }
            assertEquals((1..8).map { "192.168.1.$it" }, result)
            assertEquals(result, displayed)
        }
    }

    @Test fun stopOnceInterrupted() {
        val displayed = mutableListOf<String>()
        Replies(displayed).use { socket ->
            try {
                val result = discover(socket, 9988) {
                    displayed += it
                    Thread.currentThread().interrupt()
                }
                assertEquals(listOf("192.168.1.1"), result)
                assertTrue(Thread.currentThread().isInterrupted)
            } finally {
                Thread.interrupted()
            }
        }
    }
}
