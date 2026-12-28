package com.mantz_it.rfanalyzer.dsp

import android.util.Log
import com.mantz_it.rfanalyzer_ipc.SamplePacket
import kotlin.math.exp

/**
 * <h1>RF Analyzer - AM Demodulator</h1>
 *
 * Module:      AmDemodulator.kt
 * Description: AM demodulator. Owns its own channel low-pass filter (before demodulation), an audio
 *              low-pass filter and AGC state. Envelope detection turns each sideband tone into an
 *              audio tone at the same offset, so AM's audio bandwidth follows channelWidth: the
 *              audio filter is rebuilt with the channel filter - unlike FM's, whose cutoff is fixed
 *              (FM's channel width is set by the deviation, not by the audio).
 *
 * @author Dennis Mantz
 * Copyright (C) 2025 Dennis Mantz
 * License: http://www.gnu.org/licenses/gpl.html GPL version 2 or higher
 */
class AmDemodulator(private val sampleRate: Int, packetSize: Int) {

    companion object {
        private const val LOGTAG = "AmDemodulator"
        private const val CHANNEL_FILTER_ATTENUATION = 60f
        private const val CHANNEL_FILTER_MAX_TAPS = 2000
        private const val AUDIO_FILTER_ATTENUATION = 60f
        private const val AUDIO_FILTER_MAX_TAPS = 2000

        // Gain control time constants. The attack ignores a click but catches a louder signal
        // before it is heard as distortion; the release brings the volume back after a burst.
        private const val AGC_ATTACK_SECONDS = 0.002
        private const val AGC_RELEASE_SECONDS = 0.15
    }

    var channelWidth: Int = -1
        set(value) {
            if (value == field) return // setter is invoked once per packet by Demodulator.run(); only rebuild on genuine changes
            field = value
            rebuildFilter()
        }

    private var channelFilter: FirFilter? = null
    private var audioFilter: FirFilter? = null
    private val channelFiltered = SamplePacket(packetSize)
    private val demodulated = SamplePacket(packetSize)

    // Gain control: follows the peaks of the received power, sample by sample, so that it does
    // not depend on the packet length (which differs per source). 0 = no signal seen yet.
    private var envelope = 0f
    private val attack = (1 - exp(-1 / (AGC_ATTACK_SECONDS * sampleRate))).toFloat()
    private val release = (1 - exp(-1 / (AGC_RELEASE_SECONDS * sampleRate))).toFloat()

    private fun rebuildFilter() {
        channelFilter = FirFilter.createLowPass(
            1,
            1f,
            sampleRate.toFloat(),
            channelWidth.toFloat(),
            channelWidth * 0.2f,
            CHANNEL_FILTER_ATTENUATION,
            CHANNEL_FILTER_MAX_TAPS
        )
        val filter = channelFilter ?: return
        Log.d(LOGTAG, ("rebuildFilter: created new channel filter with " + filter.numberOfTaps
                    + " taps. Cut-Off=" + filter.cutOffFrequency + " transition=" + filter.transitionWidth))

        // Audio bandwidth for AM scales with channelWidth (see class doc) - rebuilt here, unlike
        // FM's fixed-cutoff audio filter.
        val audioCutoff = channelWidth * 0.5f
        audioFilter = FirFilter.createLowPass(
            1,
            1f,
            sampleRate.toFloat(),
            audioCutoff,
            audioCutoff * 0.2f,
            AUDIO_FILTER_ATTENUATION,
            AUDIO_FILTER_MAX_TAPS
        )
    }

    /**
     * Will AM demodulate the samples in input.
     * Demodulated samples are stored in the real array of output. Note: All samples in output
     * will always be overwritten!
     *
     * @param input        incoming (modulated) samples
     * @param output    outgoing (demodulated) samples
     */
    fun demodulate(input: SamplePacket, output: SamplePacket) {
        val filter = channelFilter ?: return
        val postFilter = audioFilter ?: return

        channelFiltered.setSize(0)
        if (filter.filter(input, channelFiltered, 0, input.size()) < input.size()) {
            Log.e(LOGTAG, "demodulate: could not filter all samples from input packet.")
        }

        val reIn = channelFiltered.re()
        val imIn = channelFiltered.im()
        val reOut = demodulated.re()
        var avg = 0f

        val size = channelFiltered.size()
        if (size == 0) return

        // Complex to squared magnitude (power)
        for (i in 0..<size) {
            reOut[i] = (reIn[i] * reIn[i] + imIn[i] * imIn[i])
            avg += reOut[i]
        }
        avg /= size

        // normalize values:
        var env = if (envelope > 0f) envelope else avg
        for (i in 0..<size) {
            val power = reOut[i]
            env += (if (power > env) attack else release) * (power - env)
            // the limit cuts off what is too short for the attack
            reOut[i] = if (env > 0f) ((power - avg) * 0.75f / env).coerceIn(-1f, 1f) else 0f
        }
        envelope = env

        demodulated.setSize(size)
        demodulated.sampleRate = sampleRate
        demodulated.timestamp = channelFiltered.timestamp

        output.setSize(0)
        if (postFilter.filterReal(demodulated, output, 0, demodulated.size()) < demodulated.size()) {
            Log.e(LOGTAG, "demodulate: could not filter all samples through post-demod audio filter.")
        }
    }
}
