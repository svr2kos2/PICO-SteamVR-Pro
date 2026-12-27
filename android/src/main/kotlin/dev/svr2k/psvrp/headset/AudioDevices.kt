package dev.svr2k.psvrp.headset

import android.annotation.SuppressLint
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.MediaRecorder.AudioSource
import dev.svr2k.psvrp.headset.protocol.MicSource
import dev.svr2k.psvrp.headset.protocol.PCM_MONO_BYTES

private const val RATE = 48_000
private const val PCM = AudioFormat.ENCODING_PCM_16BIT
private const val STEREO = AudioFormat.CHANNEL_OUT_STEREO
private const val MONO = AudioFormat.CHANNEL_IN_MONO

private fun format(mask: Int) = AudioFormat.Builder()
    .setSampleRate(RATE).setEncoding(PCM).setChannelMask(mask).build()

internal fun speaker(): AudioTrack {
    val minimum = AudioTrack.getMinBufferSize(RATE, STEREO, PCM)
    check(minimum > 0) { "48 kHz stereo unavailable" }
    return AudioTrack.Builder()
        .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_GAME)
            .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC).build())
        .setAudioFormat(format(STEREO))
        .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
        .setTransferMode(AudioTrack.MODE_STREAM)
        .setBufferSizeInBytes(maxOf(minimum, PCM_MONO_BYTES * 2 * 3)).build()
}

// Permission is checked in StreamActivity. Only a negotiated input on a focused
// session reaches this function. The platform may adapt the selected preset.
@SuppressLint("MissingPermission")
internal fun microphone(source: MicSource): AudioRecord {
    val minimum = AudioRecord.getMinBufferSize(RATE, MONO, PCM)
    check(minimum > 0) { "48 kHz mono unavailable" }
    val preset = when (source) {
        MicSource.UNPROCESSED -> AudioSource.UNPROCESSED
        MicSource.VOICE_COMMUNICATION -> AudioSource.VOICE_COMMUNICATION
        MicSource.VOICE_RECOGNITION -> AudioSource.VOICE_RECOGNITION
        MicSource.MIC -> AudioSource.MIC
    }
    return AudioRecord.Builder().setAudioSource(preset).setAudioFormat(format(MONO))
        .setBufferSizeInBytes(maxOf(minimum, PCM_MONO_BYTES * 4)).build()
}
