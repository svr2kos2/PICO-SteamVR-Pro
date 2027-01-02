package moe.svr.psvrp.headset.protocol

import java.io.DataInputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder

internal sealed interface DisplayCommand {
    data object Query : DisplayCommand
    data class Set(val level: Float) : DisplayCommand
    data class Turn(val delta: Float) : DisplayCommand
}

/** A CTL1 changes only the specified fields for this video connection. */
internal data class Controls(
    val passthrough: Boolean?,
    val opacity: Float?,
    val volume: Float?,
    val brightness: Float?,
    val micMuted: Boolean?,
    val arms: Boolean? = null,
    val protectOverlay: Boolean? = null,
    val display: DisplayCommand? = null,
) {
    companion object {
        fun read(input: DataInputStream, setup: Boolean = false): Controls {
            val packet = ByteBuffer.wrap(ByteArray(24).also(input::readFully)).order(ByteOrder.LITTLE_ENDIAN)
            val mask = packet.int
            // Dedicated packets keep screen brightness independent of shader gain.
            if (setup && (mask == 0x100 || mask == 0x200 || mask == 0x400)) {
                val level = packet.getFloat(16)
                val command = when (mask) {
                    0x100 -> DisplayCommand.Query
                    0x200 -> DisplayCommand.Turn(level.also { require(it in -1f..1f) })
                    else -> DisplayCommand.Set(level.also { require(it in .04f..1f) })
                }
                return Controls(null, null, null, null, null, display = command)
            }
            val extended = mask and 0x20 != 0
            require(mask in 1..31 || (setup && extended && mask in 32..255)) { "Invalid CTL1 mask" }
            fun value(bit: Int): Float? {
                val sample = packet.float
                if (mask and (1 shl bit) == 0) return null
                require(sample in 0f..1f) { "Invalid CTL1 value" }
                return sample
            }
            fun toggle(bit: Int) = value(bit)?.let {
                require(it == 0f || it == 1f) { "Invalid CTL1 toggle" }
                it == 1f
            }
            return Controls(toggle(0), value(1), value(2), value(3), toggle(4),
                if (extended) mask and 0x40 != 0 else null,
                if (extended) mask and 0x80 != 0 else null)
        }
    }
}
