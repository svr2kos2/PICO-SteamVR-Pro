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
internal const val PCM_MONO_BYTES = 480 * 2 // 10 ms at 48 kHz, signed PCM16

internal enum class MicSource(val code: Int) {
    UNPROCESSED(0), VOICE_COMMUNICATION(1), VOICE_RECOGNITION(2), MIC(3),
}

/** Never include the session key in logs or persist it across connections. */
internal class AudioOffer private constructor(
    val mask: Int, val source: MicSource, val port: Int, private val secret: ByteArray,
) {
    val microphone get() = mask and 2 != 0

    fun connect(input: DataInputStream, output: OutputStream, allowed: Int): AudioWire? =
        AudioWire.negotiate(input, output, secret) { offered ->
            AudioMode.entries.find { it.mask == (mask and allowed and offered) }
        }

    companion object {
        fun read(input: DataInputStream): AudioOffer = with(input) {
            require(readInt() == 0x41554431) { "Expected AUD1" }
            val mask = readUnsignedByte()
            val code = readUnsignedByte()
            val source = requireNotNull(MicSource.entries.find { it.code == code }) { "Invalid AUD1 source" }
            val port = readUnsignedShort()
            require(mask in 0..3 && (mask == 0) == (port == 0)) { "Invalid AUD1 mode or port" }
            AudioOffer(mask, source, port, ByteArray(32).also(::readFully))
        }
    }
}

internal enum class AudioMode(val mask: Int) {
    PLAYBACK(1), MICROPHONE(2), DUPLEX(3);

    val downlinkBytes get() = if (mask and 1 != 0) PCM_MONO_BYTES * 2 else 0
    val uplinkBytes get() = if (mask and 2 != 0) PCM_MONO_BYTES else 0
}

/**
 * One authenticated PSA1 connection. The caller supplies the established
 * session secret, selects allowed directions and owns the transport.
 * Discard both directions together on any error or change of mode.
 */
internal class AudioWire private constructor(
    private val input: DataInputStream,
    private val output: OutputStream,
    val mode: AudioMode,
    private val down: Direction,
    private val up: Direction,
) {
    companion object {
        fun open(input: DataInputStream, output: OutputStream, secret: ByteArray, mode: AudioMode): AudioWire =
            requireNotNull(negotiate(input, output, secret) { if (it and mode.mask == mode.mask) mode else null })

        fun negotiate(input: DataInputStream, output: OutputStream, secret: ByteArray,
                      select: (Int) -> AudioMode?): AudioWire? {
            require(secret.size == 32)
            val hello = ByteArray(21).also(input::readFully)
            val offer = hello.last().toInt()
            require(hello.copyOf(4).contentEquals(PSA1) && offer in 1..3) {
                "Requested PSA1 directions unavailable"
            }
            val mode = select(offer) ?: return null
            require(offer and mode.mask == mode.mask)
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
