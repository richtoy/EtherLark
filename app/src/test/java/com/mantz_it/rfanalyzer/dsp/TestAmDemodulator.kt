package com.mantz_it.rfanalyzer.dsp

import com.mantz_it.rfanalyzer_ipc.SamplePacket
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.sin
import kotlin.math.sqrt

/** Gain control of the AM demodulator: a 1 kHz tone, 50 % modulated, with a loud burst in it. */
class TestAmDemodulator {
    private val rate = 96_000
    private val burstAt = rate

    /** Demodulates 4 s with a burst of [burstMs] at 1 s, 12 dB above the station. */
    private fun demodulate(packet: Int, burstMs: Double): FloatArray {
        val demod = AmDemodulator(rate, packet).apply { channelWidth = 10_000 }
        val input = SamplePacket(packet)
        val output = SamplePacket(packet)
        val audio = ArrayList<Float>()
        val burstEnd = burstAt + (burstMs * rate / 1000).toInt()
        for (at in 0..4 * rate - packet step packet) {
            for (k in 0 until packet) {
                val i = at + k
                val level = if (i in burstAt until burstEnd) 0.4 else 0.1
                input.re()[k] = (level * (1 + 0.5 * sin(2 * PI * 1000 * i / rate))).toFloat()
                input.im()[k] = 0f
            }
            input.setSize(packet)
            demod.demodulate(input, output)
            for (k in 0 until output.size()) audio += output.re()[k]
        }
        return audio.toFloatArray()
    }

    /** Volume of the 50 ms that begin [seconds] after the start. */
    private fun volume(audio: FloatArray, seconds: Double): Double {
        val from = (seconds * rate).toInt()
        return sqrt((from until from + rate / 20).sumOf { (audio[it] * audio[it]).toDouble() } / (rate / 20))
    }

    @Test
    fun volumeReturnsAfterABurst() {
        for (packet in intArrayOf(800, 3200, 4800)) {
            val audio = demodulate(packet, burstMs = 10.0)
            val before = volume(audio, 0.9)
            assertTrue("volume $before", before in 0.2..0.5)
            // 12 dB is 16 times the power: back above 70 % within half a second, at any packet length
            assertTrue(volume(audio, 1.5) > 0.7 * before)
            assertEquals(before, volume(audio, 2.0), 0.05 * before)
        }
    }

    @Test
    fun clickHardlyChangesTheVolume() {
        val audio = demodulate(3200, burstMs = 0.1)
        assertTrue(volume(audio, 1.1) > 0.6 * volume(audio, 0.9))
        assertTrue(audio.all { abs(it) < 1.5f })
    }
}
