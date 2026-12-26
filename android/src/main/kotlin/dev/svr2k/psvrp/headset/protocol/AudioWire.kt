package dev.svr2k.psvrp.headset.protocol

import java.io.DataInputStream
import java.io.OutputStream
import java.nio.ByteBuffer
import java.security.MessageDigest
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.Mac
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

private val PSA1 = "PSA1".toByteArray(Charsets.US_ASCII)
private const val TAG_BYTES = 16
private const val PCM_MONO_BYTES = 480 * 2 // 10 ms at 48 kHz, signed PCM16

internal enum class AudioMode(val mask: Int) {
    PLAYBACK(1), MICROPHONE(2), DUPLEX(3);

    val downlinkBytes get() = if (mask and 1 != 0) PCM_MONO_BYTES * 2 else 0
    val uplinkBytes get() = if (mask and 2 != 0) PCM_MONO_BYTES else 0
}

/**
 * One authenticated PSA1 connection. The caller supplies the established
 * pairing secret, selects allowed directions and owns the transport.
 * Discard both directions together on any error or change of mode.
 */
internal class AudioWire private constructor(
    private val input: DataInputStream,
    private val output: OutputStream,
    private val mode: AudioMode,
    private val down: Direction,
    private val up: Direction,
) {
    companion object {
        fun open(input: DataInputStream, output: OutputStream, secret: ByteArray, mode: AudioMode): AudioWire {
            require(secret.size == 32)
            val hello = ByteArray(21).also(input::readFully)
            val offer = hello.last().toInt()
            require(hello.copyOf(4).contentEquals(PSA1) && offer in 1..3 && offer and mode.mask == mode.mask) {
                "Requested PSA1 directions unavailable"
            }
            val answer = ByteArray(16).also { SecureRandom().nextBytes(it) } + mode.mask.toByte()
            val transcript = hello + answer
            val mac = Mac.getInstance("HmacSHA256")
            mac.init(SecretKeySpec(secret, "HmacSHA256"))
            fun derive(label: String): ByteArray {
                mac.update(label.toByteArray(Charsets.US_ASCII))
                return mac.doFinal(transcript)
            }

            output.write(answer + derive("client"))
            output.flush()
            val proof = ByteArray(32).also(input::readFully)
            require(MessageDigest.isEqual(proof, derive("server"))) { "PSA1 host proof mismatch" }
            return AudioWire(input, output, mode, Direction(derive("down")), Direction(derive("up")))
        }
    }

    /** One reader. Disabled playback still authenticates a zero-length heartbeat. */
    fun readDownlink(): ByteArray {
        val packet = ByteArray(mode.downlinkBytes + TAG_BYTES).also(input::readFully)
        return down.transform(Cipher.DECRYPT_MODE, packet)
    }

    /** One writer. A disabled microphone accepts only the empty heartbeat. */
    fun sendUplink(pcm: ByteArray) {
        require(pcm.size == mode.uplinkBytes)
        output.write(up.transform(Cipher.ENCRYPT_MODE, pcm))
        output.flush()
    }

    private class Direction(bytes: ByteArray) {
        private val key = SecretKeySpec(bytes, "AES")
        private val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        private var sequence = 0L

        fun transform(operation: Int, input: ByteArray): ByteArray {
            check(sequence < Long.MAX_VALUE)
            val iv = ByteBuffer.allocate(12).putInt(0).putLong(sequence++).array()
            cipher.init(operation, key, GCMParameterSpec(TAG_BYTES * 8, iv))
            cipher.updateAAD(PSA1)
            return cipher.doFinal(input)
        }
    }
}
