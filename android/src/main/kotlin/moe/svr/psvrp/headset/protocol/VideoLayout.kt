package moe.svr.psvrp.headset.protocol

import java.io.DataInputStream

private const val VID1 = 0x56494431
private const val VID2 = 0x56494432
private const val VID3 = 0x56494433
private const val VID4 = 0x56494434

internal enum class VideoCodec { AVC, HEVC, AV1 }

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

    fun validCanvas(video: Config) = video.width == width && (video.height == height || video.height == width)
    fun validFocus(x: Int) = x in 7 * render / 24..17 * render / 24 && x % step == bias
}

/** VID2 adds input flags independent of the geometry and sampling of the compressed picture. */
internal data class VideoLayout(
    val renderWidth: Int, val renderHeight: Int, val inner: Int, val outer: Int,
    val eyeTracking: Boolean, val narrowAtlas: Boolean = false, val aadt: AadtProfile? = null,
    val codec: VideoCodec = VideoCodec.HEVC, // VID1–3 carry one side-by-side HEVC stream.
) {
    val legend get() = aadt != null
    val foveated get() = outer != 1000

    companion object {
        fun read(input: DataInputStream, video: Config, peer: Stream.Version): VideoLayout = with(input) {
            val version = readInt()
            require(version in VID1..VID4) { "Expected VID1, VID2, VID3 or VID4" }
            require(!peer.requiresVid4 || version == VID4) { "$peer requires VID4" }
            val w = readUnsignedShort()
            val h = readUnsignedShort()
            val inner = readUnsignedShort()
            val outer = readUnsignedShort()
            if (version == VID4) {
                // PVS9 describes one decoder surface. Reject unadvertised codecs.
                val flags = readInt()
                val profile = AadtProfile.entries.firstOrNull { it.render == w }
                require(peer != Stream.Version.PSP3 && (flags == 1 || (peer.dualHevc && flags == 3) ||
                    (peer.dualAv1 && flags == 5)) &&
                    profile != null && w == h && inner == 1000 && outer == profile.outer &&
                    video.stereo && profile.validCanvas(video)) {
                    "Unsupported VID4 stereo layout"
                }
                return VideoLayout(w, h, inner, outer, eyeTracking = true, aadt = profile,
                    codec = when (flags) {
                        5 -> VideoCodec.AV1
                        3 -> VideoCodec.HEVC
                        else -> VideoCodec.AVC
                    })
            }
            if (version == VID3) {
                // C retains B's panel parameters. The flags select the fixed mapping,
                // whose encoded dimensions also happen to be legal with VID1/VID2.
                val flags = readInt()
                require(peer == Stream.Version.PSP4 && flags == 3 &&
                    w == 7680 && h == 7104 && inner == 1000 && outer == 250 &&
                    video.stereo && video.width == 4448 && video.height == 2056) {
                    "Unsupported VID3 narrow atlas"
                }
                return VideoLayout(w, h, inner, outer, eyeTracking = true, narrowAtlas = true)
            }
            require((inner == 1000 && outer == 1000) ||
                (inner in 750..1000 && outer in 250..670)) {
                "Unsupported video sampling"
            }
            // Validate the actual dimensions, independent of the PC's scale selector.
            require(w in 960..7680 && h in 888..7104 && w % 8 == 0 && h % 8 == 0) {
                "Invalid render size"
            }
            // Round each packed eye first, then cap the video before combining both eyes.
            fun encoded(axis: Int, limit: Int) =
                ((axis * (inner + 3 * outer) + 16000) / 32000 * 8).coerceAtMost(limit)
            require(video.width == encoded(w, 3840) * 2 && video.height == encoded(h, 3552)) {
                "PVS9 video size does not match the negotiated layout"
            }
            // Legacy VID1 always pairs packed video with EYE1, including missing samples.
            val eyeTracking = if (version == VID1) outer != 1000 else {
                val flags = readInt()
                require(flags == 0 || flags == 1) { "Unsupported VID2 input flags" }
                flags == 1
            }
            VideoLayout(w, h, inner, outer, eyeTracking)
        }
    }
}
