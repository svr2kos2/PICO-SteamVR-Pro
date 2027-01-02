package moe.svr.psvrp.headset.protocol

import java.io.DataInputStream

private const val VID4 = 0x56494434

internal enum class VideoCodec(val tenBit: Boolean = false, val planar: Boolean = false, val av1: Boolean = false) {
    AVC, HEVC, AV1(av1 = true), HEVC10(tenBit = true), AV1_TEN(tenBit = true, av1 = true),
    HEVC444(tenBit = true, planar = true), HEVC444_8(planar = true),
    AV1_444_8(planar = true, av1 = true), AV1_444_10(tenBit = true, planar = true, av1 = true)
}

/** VID4 reference grid, one-eye decoder surface and FRM9 focus lattice. */
internal enum class AadtProfile(val render: Int) {
    SMOOTH(1728), SD(1920), HD(2208), ULTRA(2592),
    UHD(3120), UHD_PLUS(3480), LEGEND(4320), LEGEND_PLUS(5184);

    private val small = render < 3000
    val outer = if (small) 600 else 400
    private val color = if (small) render / 2 else render * 5 / 12
    private fun align64(n: Int) = (n + 63) / 64 * 64
    val width = align64(color)
    val height = align64(color + (color + 2) / 3 + 256)
    private val step = if (small) 5 else 25
    private val bias = if (small) color % 5 else if (render == 5184) 2 else 0

    fun validCanvas(video: Config, planar: Boolean = false) = if (planar) {
        render <= 3120 && video.width == width * 3 && video.height == height
    } else video.width == width && (video.height == height || video.height == width)
    fun validFocus(x: Int) = x in 7 * render / 24..17 * render / 24 && x % step == bias
}

internal data class VideoLayout(
    val renderWidth: Int, val renderHeight: Int, val inner: Int, val outer: Int,
    val aadt: AadtProfile, val codec: VideoCodec,
) {

    companion object {
        fun read(input: DataInputStream, video: Config, peer: Stream.Features): VideoLayout = with(input) {
            require(readInt() == VID4) { "Expected VID4" }
            val w = readUnsignedShort()
            val h = readUnsignedShort()
            val inner = readUnsignedShort()
            val outer = readUnsignedShort()
            // PVS9 describes one decoder surface. Reject unadvertised codecs.
            val flags = readInt()
            val profile = AadtProfile.entries.firstOrNull { it.render == w }
            val codec = when (flags) {
                1 -> VideoCodec.AVC
                3 -> VideoCodec.HEVC.takeIf { peer.dualHevc }
                5 -> VideoCodec.AV1.takeIf { peer.dualAv1 }
                7 -> VideoCodec.HEVC10.takeIf { peer.tenBit && peer.dualHevc }
                9 -> VideoCodec.AV1_TEN.takeIf { peer.tenBit && peer.dualAv1 }
                11 -> VideoCodec.HEVC444.takeIf { peer.tenBit && peer.dualHevc }
                13 -> VideoCodec.HEVC444_8.takeIf { peer.dualHevc && peer.expandedPlanar }
                15 -> VideoCodec.AV1_444_8.takeIf { peer.dualAv1 && peer.expandedPlanar }
                17 -> VideoCodec.AV1_444_10.takeIf { peer.dualAv1 && peer.tenBit && peer.expandedPlanar }
                else -> null
            }
            require(codec != null &&
                profile != null && w == h && inner == 1000 && outer == profile.outer &&
                video.stereo && profile.validCanvas(video, codec.planar)) {
                "Unsupported VID4 stereo layout"
            }
            return VideoLayout(w, h, inner, outer, profile, codec)
        }
    }
}
