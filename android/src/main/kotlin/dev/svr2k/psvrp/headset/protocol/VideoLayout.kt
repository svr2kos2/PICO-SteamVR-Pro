package dev.svr2k.psvrp.headset.protocol

import java.io.DataInputStream

private const val VID1 = 0x56494431
private const val VID2 = 0x56494432
private const val VID3 = 0x56494433
private const val VID4 = 0x56494434

/** VID2 adds input flags independent of the geometry and sampling of the compressed picture. */
internal data class VideoLayout(
    val renderWidth: Int, val renderHeight: Int, val inner: Int, val outer: Int,
    val eyeTracking: Boolean, val narrowAtlas: Boolean = false, val legend: Boolean = false,
) {
    val foveated get() = outer != 1000

    companion object {
        fun read(input: DataInputStream, video: Config, peer: Stream.Version): VideoLayout = with(input) {
            val version = readInt()
            require(version in VID1..VID4) { "Expected VID1, VID2, VID3 or VID4" }
            val w = readUnsignedShort()
            val h = readUnsignedShort()
            val inner = readUnsignedShort()
            val outer = readUnsignedShort()
            if (version == VID4) {
                // The PVS9 dimensions here describe one of two AVC decoder surfaces.
                val flags = readInt()
                require(peer == Stream.Version.PSP4 && flags == 1 &&
                    w == 5184 && h == 5184 && inner == 1000 && outer == 400 &&
                    video.stereo && video.width == 2176 && (video.height == 3136 || video.height == 2176)) {
                    "Unsupported VID4 stereo AVC layout"
                }
                return VideoLayout(w, h, inner, outer, eyeTracking = true, legend = true)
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
