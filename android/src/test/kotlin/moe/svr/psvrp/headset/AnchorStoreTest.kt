package moe.svr.psvrp.headset

import moe.svr.psvrp.headset.protocol.AnchorAck
import moe.svr.psvrp.headset.protocol.AnchorCatalog
import moe.svr.psvrp.headset.protocol.AnchorProfile
import moe.svr.psvrp.headset.protocol.AnchorWrite
import moe.svr.psvrp.headset.protocol.MAX_PROFILE
import java.io.DataInputStream
import java.io.EOFException
import java.io.IOException
import java.nio.ByteBuffer
import java.util.UUID
import java.util.zip.CRC32
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class AnchorStoreTest {
    @get:Rule val tmp = TemporaryFolder()
    private val install = UUID.fromString("ff113355-7799-bbdd-0011-223344556677")
    private val one = UUID(12, 13)
    private val two = UUID(14, 15)
    private val name = """{"name":"书房"}""".toByteArray()
    private fun command(revision: Int, body: ByteArray = name) = AnchorWrite(123, one, revision, body)

    @Test fun catalogIncludesUnboundAndInvisibleEntriesInNetworkOrder() {
        val raw = AnchorCatalog(install, linkedMapOf(one to AnchorProfile(), two to AnchorProfile(4, name))).bytes()
        val data = ByteBuffer.wrap(raw)
        assertEquals(0x58414c31, data.int)
        assertEquals(install, UUID(data.long, data.long))
        assertEquals(2, data.int)
        assertEquals(one, UUID(data.long, data.long))
        assertEquals(0, data.int)
        assertEquals(0, data.int)
        assertEquals(two, UUID(data.long, data.long))
        assertEquals(4, data.int)
        assertEquals(name.size, data.int)
        assertArrayEquals(name, ByteArray(data.remaining()).also { data.get(it) })
        assertArrayEquals(raw, AnchorCatalog.read(DataInputStream(raw.inputStream())).bytes())
    }

    @Test fun firstOpenCreatesAnEmptyVersionedCatalogAndKeepsItsInstallationId() {
        val path = tmp.root.resolve("catalog")
        assertNull(AnchorFile(path).read())
        assertFalse(path.exists())
        val fresh = AnchorFile(path).open()
        assertNotEquals(UUID(0, 0), fresh.installation)
        assertTrue(fresh.profiles.isEmpty())
        val raw = ByteBuffer.wrap(path.readBytes())
        assertEquals(24, raw.int)
        assertEquals(0x58414c31, raw.int)
        assertEquals(fresh.installation, UUID(raw.long, raw.long))
        assertEquals(0, raw.int)
        assertEquals(CRC32().apply { update(fresh.bytes()) }.value.toInt(), raw.int)
        assertFalse(raw.hasRemaining())
        assertEquals(fresh.installation, AnchorFile(path).open().installation)
        assertNotEquals(fresh.installation, AnchorFile(tmp.root.resolve("other")).open().installation)
    }

    @Test fun writeClearAndDeleteSurviveReopen() {
        val path = tmp.root.resolve("catalog")
        fun open(): AnchorRecords {
            val file = AnchorFile(path)
            return AnchorRecords(file.open(), file::save)
        }
        val store = open()
        store.updateKey(one, add = true)
        store.updateKey(two, add = true)
        assertEquals(AnchorAck(123, 1, 1), store.write(command(0)))
        val reopened = open()
        assertArrayEquals(name, reopened.current.profiles.getValue(one).payload)
        assertEquals(AnchorAck(123, 2, 1), reopened.write(command(0, byteArrayOf())))
        assertEquals(AnchorAck(123, 1, 2), reopened.write(command(1, byteArrayOf())))
        val cleared = open()
        assertEquals(2, cleared.current.profiles.getValue(one).revision)
        assertEquals(0, cleared.current.profiles.getValue(one).payload.size)
        assertEquals(AnchorAck(123, 1, 3), cleared.write(command(2)))
        cleared.updateKey(one, add = false)
        val deleted = open()
        assertEquals(setOf(two), deleted.current.profiles.keys)
        assertEquals(AnchorAck(123, 3, 0), deleted.write(command(0)))
        deleted.updateKey(one, add = true)
        val entry = open().current.profiles.getValue(one)
        assertEquals(0, entry.revision)
        assertTrue(entry.payload.isEmpty())
    }

    @Test fun failedAtomicReplaceLeavesPreviousRevisionAndPayload() {
        val path = tmp.root.resolve("catalog")
        val file = AnchorFile(path)
        val store = AnchorRecords(file.open(), file::save)
        store.updateKey(one, add = true)
        assertEquals(AnchorAck(123, 1, 1), store.write(command(0)))
        val obstruction = tmp.root.resolve("catalog.new")
        assertTrue(obstruction.mkdir())
        assertEquals(AnchorAck(123, 3, 1), store.write(command(1, byteArrayOf())))
        assertThrows(IOException::class.java) { store.updateKey(one, add = false) }
        assertEquals(1, store.current.profiles.getValue(one).revision)
        assertArrayEquals(name, file.open().profiles.getValue(one).payload)
        assertTrue(obstruction.delete())
        assertEquals(AnchorAck(123, 1, 2), store.write(command(1)))
    }

    @Test fun partialTempNeverWinsAndDamagedFileIsNotOverwritten() {
        val path = tmp.root.resolve("catalog")
        val file = AnchorFile(path)
        val initial = file.open()
        tmp.root.resolve("catalog.new").writeBytes(byteArrayOf(1, 2, 3))
        assertArrayEquals(initial.bytes(), file.open().bytes())
        val corrupt = path.readBytes().also { it[15] = (it[15] + 1).toByte() }
        path.writeBytes(corrupt)
        assertThrows(IllegalArgumentException::class.java) { file.open() }
        assertArrayEquals(corrupt, path.readBytes())
        val truncated = corrupt.copyOf(10)
        path.writeBytes(truncated)
        assertThrows(EOFException::class.java) { file.open() }
        assertArrayEquals(truncated, path.readBytes())
    }

    @Test fun unsupportedCatalogVersionWithValidChecksumIsNeverOverwritten() {
        val path = tmp.root.resolve("catalog")
        val body = AnchorCatalog(install, mapOf(one to AnchorProfile(1, name))).bytes()
        ByteBuffer.wrap(body).putInt(0x58414c32) // XAL2
        val stored = ByteBuffer.allocate(body.size + 8).putInt(body.size).put(body)
            .putInt(CRC32().apply { update(body) }.value.toInt()).array()
        path.writeBytes(stored)
        val error = assertThrows(IllegalArgumentException::class.java) { AnchorFile(path).open() }
        assertEquals("Unsupported anchor catalog version", error.message)
        assertArrayEquals(stored, path.readBytes())
    }

    @Test fun respectsLimitsAndUnsignedRevisions() {
        val entries = (1L..128L).associate { UUID(it, 1) to AnchorProfile() }
        val store = AnchorRecords(AnchorCatalog(install, entries)) {}
        assertThrows(IllegalArgumentException::class.java) { store.updateKey(one, add = true) }
        assertThrows(IllegalArgumentException::class.java) { command(0, ByteArray(MAX_PROFILE + 1)) }
        val large = AnchorRecords(AnchorCatalog(install, mapOf(one to AnchorProfile(Int.MAX_VALUE)))) {}
        assertEquals(AnchorAck(123, 1, Int.MIN_VALUE), large.write(command(Int.MAX_VALUE, ByteArray(MAX_PROFILE))))
        assertEquals(AnchorAck(123, 3, Int.MIN_VALUE), large.write(command(Int.MIN_VALUE, byteArrayOf(-1))))
        val last = AnchorRecords(AnchorCatalog(install, mapOf(one to AnchorProfile(-1)))) {}
        assertEquals(AnchorAck(123, 3, -1), last.write(command(-1)))
    }
}
