package dev.svr2k.psvrp.headset.protocol

import java.io.DataInputStream
import java.nio.ByteBuffer
import java.util.UUID

private const val XAL1 = 0x58414c31
private const val XAK1 = 0x58414b31
internal const val MAX_ANCHORS = 128
internal const val MAX_PROFILE = 32768
internal const val MAX_CATALOG = 24 + MAX_ANCHORS * (24 + MAX_PROFILE)

private fun DataInputStream.uuid() = UUID(readLong(), readLong()).also { require(it != UUID(0, 0)) }
private fun DataInputStream.payload(): ByteArray {
    val size = readInt()
    require(size in 0..MAX_PROFILE) { "Invalid anchor profile length" }
    return ByteArray(size).also { readFully(it) }
}

/** Revision is an unsigned wire word. An empty newer record is an explicitly cleared binding. */
internal class AnchorProfile(val revision: Int = 0, val payload: ByteArray = byteArrayOf()) {
    init {
        require(payload.size <= MAX_PROFILE && (revision != 0 || payload.isEmpty()))
        // The PC owns the JSON schema. Never reserialize, normalize or log the contents.
        if (payload.isNotEmpty()) payload.decodeToString(throwOnInvalidSequence = true)
    }
}

internal class AnchorCatalog(val installation: UUID, val profiles: Map<UUID, AnchorProfile>) {
    init {
        require(installation != UUID(0, 0) && UUID(0, 0) !in profiles && profiles.size <= MAX_ANCHORS)
    }

    fun bytes(): ByteArray {
        val data = ByteBuffer.allocate(24 + profiles.values.sumOf { 24 + it.payload.size })
        data.putInt(XAL1).putLong(installation.mostSignificantBits).putLong(installation.leastSignificantBits)
        data.putInt(profiles.size)
        for ((id, profile) in profiles) {
            data.putLong(id.mostSignificantBits).putLong(id.leastSignificantBits)
            data.putInt(profile.revision).putInt(profile.payload.size).put(profile.payload)
        }
        return data.array()
    }

    companion object {
        fun read(input: DataInputStream): AnchorCatalog {
            require(input.readInt() == XAL1) { "Unsupported anchor catalog version" }
            val installation = input.uuid()
            val count = input.readInt()
            require(count in 0..MAX_ANCHORS)
            val profiles = linkedMapOf<UUID, AnchorProfile>()
            repeat(count) {
                val id = input.uuid()
                require(id !in profiles)
                profiles[id] = AnchorProfile(input.readInt(), input.payload())
            }
            return AnchorCatalog(installation, profiles)
        }
    }
}

internal class AnchorWrite(val request: Int, val id: UUID, val expected: Int, val payload: ByteArray) {
    init {
        require(request != 0 && id != UUID(0, 0) && payload.size <= MAX_PROFILE)
    }

    companion object {
        fun read(input: DataInputStream) =
            AnchorWrite(input.readInt(), input.uuid(), input.readInt(), input.payload())
    }
}

internal data class AnchorAck(val request: Int, val status: Int, val revision: Int) {
    fun bytes(): ByteArray = ByteBuffer.allocate(16).putInt(XAK1)
        .putInt(request).putInt(status).putInt(revision).array()
}
