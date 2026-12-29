package moe.svr.psvrp.headset

import android.content.Context
import android.util.Log
import moe.svr.psvrp.headset.protocol.AnchorAck
import moe.svr.psvrp.headset.protocol.AnchorCatalog
import moe.svr.psvrp.headset.protocol.AnchorProfile
import moe.svr.psvrp.headset.protocol.AnchorWrite
import moe.svr.psvrp.headset.protocol.MAX_CATALOG
import java.io.DataInputStream
import java.io.File
import java.io.FileOutputStream
import java.nio.ByteBuffer
import java.nio.file.Files
import java.nio.file.NoSuchFileException
import java.nio.file.StandardCopyOption
import java.util.UUID
import java.util.concurrent.CompletableFuture
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.zip.CRC32

/** Big-endian byte length, versioned XAL1 inventory, and CRC32 over that inventory. */
internal class AnchorFile(private val file: File) {
    private fun checksum(bytes: ByteArray) = CRC32().apply { update(bytes) }.value.toInt()

    fun open(): AnchorCatalog = read() ?: AnchorCatalog(UUID.randomUUID(), emptyMap()).also(::save)

    fun read(): AnchorCatalog? {
        val source = try {
            Files.newInputStream(file.toPath())
        } catch (_: NoSuchFileException) {
            return null
        }
        return DataInputStream(source.buffered()).use { input ->
            val size = input.readInt()
            require(size in 24..MAX_CATALOG)
            val bytes = ByteArray(size).also { input.readFully(it) }
            require(input.readInt() == checksum(bytes) && input.read() == -1)
            val data = DataInputStream(bytes.inputStream())
            AnchorCatalog.read(data).also { require(data.read() == -1) }
        }
    }

    fun save(catalog: AnchorCatalog) {
        val bytes = catalog.bytes()
        val temp = File(file.parentFile, file.name + ".new")
        FileOutputStream(temp).use { output ->
            output.write(ByteBuffer.allocate(4).putInt(bytes.size).array())
            output.write(bytes)
            output.write(ByteBuffer.allocate(4).putInt(checksum(bytes)).array())
            output.fd.sync()
        }
        // Never delete the previous complete snapshot or fall back to a partial copy.
        Files.move(temp.toPath(), file.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
    }
}

/** Confined to the single disk worker across activity restarts and reconnects. */
internal class AnchorRecords(initial: AnchorCatalog, private val save: (AnchorCatalog) -> Unit) {
    var current = initial
        private set

    private fun replace(id: UUID, value: AnchorProfile?) {
        val next = current.profiles.toMutableMap()
        if (value == null) next.remove(id) else next[id] = value
        val snapshot = AnchorCatalog(current.installation, next)
        save(snapshot)
        current = snapshot
    }

    fun updateKey(id: UUID, add: Boolean) {
        require(add != (id in current.profiles))
        replace(id, if (add) AnchorProfile() else null)
    }

    fun write(command: AnchorWrite): AnchorAck {
        val old = current.profiles[command.id] ?: return AnchorAck(command.request, 3, 0)
        val revision = old.revision
        if (command.expected != revision) return AnchorAck(command.request, 2, revision)
        if (revision == -1) return AnchorAck(command.request, 3, revision)
        return try {
            replace(command.id, AnchorProfile(revision + 1, command.payload))
            AnchorAck(command.request, 1, revision + 1)
        } catch (_: Exception) {
            AnchorAck(command.request, 3, revision)
        }
    }
}

internal class AnchorStore private constructor(
    private val records: AnchorRecords, private val allowed: () -> Boolean,
) {
    // Prepare both buffers on the disk worker, before starting the XR frame loop.
    val installation = records.current.installation
    val catalog = records.current.bytes()
    val ids = ByteBuffer.allocate(16 * records.current.profiles.size).apply {
        for (id in records.current.profiles.keys) putLong(id.mostSignificantBits).putLong(id.leastSignificantBits)
    }.array()
    private var keyCommit: CompletableFuture<Int>? = null

    @Volatile private var revoked = false

    fun hasAccess(): Boolean {
        if (!revoked && !allowed()) revoked = true
        return !revoked
    }

    /** PICO has completed its operation. XR polls the durable result without waiting for storage. */
    fun updateKey(id: UUID, add: Boolean) {
        check(keyCommit == null)
        keyCommit = CompletableFuture.supplyAsync({
            try {
                records.updateKey(id, add)
                1
            } catch (_: Exception) {
                Log.w(TAG, "Failed to persist the local anchor index")
                -1
            }
        }, disk)
    }

    fun keyResult(): Int {
        val result = checkNotNull(keyCommit).getNow(0)
        if (result != 0) keyCommit = null
        return result
    }

    fun write(command: AnchorWrite, acknowledge: (AnchorAck) -> Unit) {
        disk.execute {
            if (hasAccess()) acknowledge(records.write(command))
        }
    }

    companion object {
        private val disk = Executors.newSingleThreadExecutor { Thread(it, "PVS anchor storage") }
        private var records: AnchorRecords? = null
        private fun file(context: Context) = AnchorFile(File(context.filesDir, "spatial-anchors-v1.bin"))

        /** The launcher never creates an installation ID, writes or shares this snapshot. */
        fun readLocal(context: Context): AnchorCatalog? {
            val app = context.applicationContext
            return CompletableFuture.supplyAsync({ records?.current ?: file(app).read() }, disk)
                .get(5, TimeUnit.SECONDS)
        }

        fun open(context: Context, allowed: () -> Boolean): AnchorStore {
            val app = context.applicationContext
            // This runs during preflight alongside permission setup, before the OpenXR instance exists.
            return CompletableFuture.supplyAsync({
                val mounted = records ?: run {
                    val file = file(app)
                    AnchorRecords(file.open(), file::save).also { records = it }
                }
                AnchorStore(mounted, allowed)
            }, disk).get(5, TimeUnit.SECONDS)
        }
    }
}

internal fun ByteArray.anchorId(offset: Int = 0): UUID = ByteBuffer.wrap(this, offset, 16).let { UUID(it.long, it.long) }
