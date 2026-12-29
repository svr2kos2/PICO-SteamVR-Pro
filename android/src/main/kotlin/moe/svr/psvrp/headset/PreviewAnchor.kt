package moe.svr.psvrp.headset

import moe.svr.psvrp.headset.protocol.AnchorCatalog
import java.util.UUID
import kotlin.math.abs
import kotlin.math.sqrt
import org.json.JSONArray
import org.json.JSONObject
import org.json.JSONTokener

/** Anchor_from_station in metres, xyz followed by quaternion xyzw. */
internal data class PreviewStation(val serial: String, val pose: FloatArray)
internal data class PreviewAnchor(val id: UUID, val name: String, val stations: List<PreviewStation>)

private val stationId = Regex("LHB-[0-9A-F]{8}")

/** Read-only projection of the PC's calibration_v1/v2 payload. Never rewrite its bytes. */
internal fun AnchorCatalog.previewAnchor(id: UUID): PreviewAnchor? {
    val payload = profiles[id]?.payload ?: return null
    if (payload.isEmpty()) return PreviewAnchor(id, "", emptyList())
    return try {
        val json = JSONTokener(payload.decodeToString())
        val root = json.nextValue() as JSONObject
        require(json.nextClean() == '\u0000' && root.length() == 2)
        val kind = root.get("kind")
        if (kind == "note_v1") return PreviewAnchor(id, root.name(), emptyList())

        val profile = root.getJSONObject("profile")
        val key = profile.getJSONObject("key")
        require(profile.length() == 4 && key.length() == 2 &&
            key.uuid("headset") == installation && key.uuid("anchor") == id)
        val stations = when (kind) {
            "calibration_v2" -> {
                profile.getJSONArray("center_m").numbers(3)
                profile.getJSONObject("stations").stations(null)
            }
            "calibration_v1" -> {
                // As in rooms::Profile::capture, only use the driver's saved observations.
                // Database entries can be offline, historical or in another coordinate frame.
                val transform = profile.getJSONArray("anchor_from_lighthouse").rigid()
                profile.getJSONObject("space").getJSONObject("reported").stations(transform)
            }
            else -> return null
        }
        PreviewAnchor(id, profile.name(), stations)
    } catch (_: Exception) {
        // A damaged or newer profile must not hide the rest of the local catalog.
        null
    } catch (_: StackOverflowError) {
        // Android's JSONTokener descends recursively into untrusted nested JSON.
        null
    }
}

private fun JSONObject.name(): String = (get("name") as String).also { value ->
    require(value.codePointCount(0, value.length) <= 64 && value.none { it.isISOControl() })
}

private fun JSONObject.uuid(field: String): UUID {
    val bytes = getJSONArray(field)
    require(bytes.length() == 16)
    return ByteArray(16) { (bytes.get(it) as Int).also { b -> require(b in 0..255) }.toByte() }.anchorId()
}

private fun JSONObject.stations(anchorFromLighthouse: DoubleArray?): List<PreviewStation> {
    require(length() in (if (anchorFromLighthouse == null) 1 else 0)..128)
    return keys().asSequence().sorted().map { serial ->
        val saved = getJSONArray(serial).rigid()
        val pose = if (anchorFromLighthouse == null) {
            require(serial.matches(stationId) && serial != "LHB-00000000")
            saved
        } else {
            require(serial.length in 1..127 && serial.all { it in '!'..'~' })
            anchorFromLighthouse.compose(saved)
        }
        PreviewStation(serial, pose.toPose())
    }.toList()
}

private fun JSONArray.numbers(size: Int): DoubleArray {
    require(length() == size)
    return DoubleArray(size) { (get(it) as Number).toDouble().also { v -> require(abs(v) <= 1000) } }
}

// Same row-major 3×4 rigid transform and proper rotation tests as alignment/transform.rs.
private fun JSONArray.rigid(): DoubleArray {
    val m = numbers(12)
    for (i in 0..2) {
        val a = 4 * i
        val b = 4 * ((i + 1) % 3)
        val c = 4 * ((i + 2) % 3)
        require(abs((0..2).sumOf { m[a + it] * m[a + it] } - 1) <= 1e-4)
        for (j in 0..2) {
            val x = (j + 1) % 3
            val y = (j + 2) % 3
            require(abs(m[a + x] * m[b + y] - m[a + y] * m[b + x] - m[c + j]) <= 1e-4)
        }
    }
    return m
}

private fun DoubleArray.compose(rhs: DoubleArray) = DoubleArray(12) { i ->
    val row = (i / 4) * 4
    val col = i % 4
    val translation = if (col == 3) this[row + 3] else 0.0
    translation + (0..2).sumOf { this[row + it] * rhs[4 * it + col] }
}

private fun DoubleArray.toPose(): FloatArray {
    val a = this[0]
    val b = this[5]
    val c = this[10]
    val wx = this[9] - this[6]
    val wy = this[2] - this[8]
    val wz = this[4] - this[1]
    val xy = this[1] + this[4]
    val xz = this[2] + this[8]
    val yz = this[6] + this[9]
    // Use a large quaternion component to avoid division by zero at half turns.
    val q = when {
        a + b + c > 0 -> doubleArrayOf(wx, wy, wz, 1 + a + b + c)
        a >= b && a >= c -> doubleArrayOf(1 + a - b - c, xy, xz, wx)
        b >= c -> doubleArrayOf(xy, 1 - a + b - c, yz, wy)
        else -> doubleArrayOf(xz, yz, 1 - a - b + c, wz)
    }
    val norm = sqrt(q.sumOf { it * it })
    return FloatArray(7) { if (it < 3) this[4 * it + 3].toFloat() else (q[it - 3] / norm).toFloat() }
}
