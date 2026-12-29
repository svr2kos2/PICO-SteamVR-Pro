package moe.svr.psvrp.headset.protocol

import java.nio.ByteBuffer
import java.util.UUID

private val emptyId = UUID(0, 0)

/** A 4-byte create or a 20-byte delete (request number plus UUID), in network byte order. */
internal data class AnchorRequest(val id: Int, val remove: UUID? = null) {
    init {
        require(id != 0 && remove != emptyId)
    }

    fun bytes(): ByteArray {
        val data = ByteBuffer.allocate(if (remove == null) 4 else 20).putInt(id)
        if (remove != null) data.putLong(remove.mostSignificantBits).putLong(remove.leastSignificantBits)
        return data.array()
    }
}

internal data class VisibleAnchor(val id: UUID, val pose: Transform)

/** Complete observation of a single world space. Persistence may finish before localization. */
internal class AnchorReport(
    val state: Int, val generation: Int, private val installation: UUID,
    private val visible: List<VisibleAnchor> = emptyList(),
    private val request: Int = 0, private val result: Int = 0, private val created: UUID? = null,
) {
    fun canPreview(id: UUID) = state == 1 && result != 1 && visible.any { it.id == id }

    init {
        require((state in 0..2 || state == 4) && generation > 0 && installation != emptyId)
        require((state == 1) == visible.isNotEmpty() && visible.size <= 128)
        val ids = HashSet<UUID>()
        require(visible.all { it.id != emptyId && ids.add(it.id) })
        require(result in 0..4 && (request == 0) == (result == 0))
        require((result == 2) == (created != null) && created != emptyId)
    }

    fun bytes(): ByteArray {
        val data = ByteBuffer.allocate(56 + 44 * visible.size)
        fun uuid(id: UUID) = data.putLong(id.mostSignificantBits).putLong(id.leastSignificantBits)
        data.putInt(0x58524133).putInt(state).putInt(generation)
        uuid(installation)
        data.putInt(request).putInt(result)
        uuid(created ?: emptyId)
        data.putInt(visible.size)
        for (anchor in visible) {
            uuid(anchor.id)
            anchor.pose.put(data)
        }
        return data.array()
    }
}
