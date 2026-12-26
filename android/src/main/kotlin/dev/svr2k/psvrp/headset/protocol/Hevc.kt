package dev.svr2k.psvrp.headset.protocol

/** Validate VPS/SPS/PPS before splitting a single Annex B IDR for MediaCodec. */
internal fun hevcPictureOffset(annexB: ByteArray): Int {
    var parameterSets = 0
    var i = 0
    while (i < annexB.size - 4) {
        val prefix = when {
            annexB[i] != 0.toByte() || annexB[i + 1] != 0.toByte() -> 0
            annexB[i + 2] == 1.toByte() -> 3
            annexB[i + 2] == 0.toByte() && annexB[i + 3] == 1.toByte() -> 4
            else -> 0
        }
        if (prefix == 0) {
            i++
            continue
        }
        require(i + prefix + 1 < annexB.size)
        val type = (annexB[i + prefix].toInt() ushr 1) and 63
        when (type) {
            in 32..34 -> parameterSets = parameterSets or (1 shl (type - 32))
            in 0..31 -> {
                require(type in 19..20 && parameterSets == 7) { "Expected IDR with VPS/SPS/PPS" }
                return i
            }
        }
        i += prefix + 2
    }
    throw IllegalArgumentException("Missing HEVC picture")
}
