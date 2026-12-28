package com.mantz_it.rfanalyzer.addon

import com.mantz_it.rfanalyzer.addon.fm.MpxDemodulator
import com.mantz_it.rfanalyzer.addon.rds.RdsDemodulator
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.round
import kotlin.math.sin

/**
 * Pins the gains of the two phase-locked loops by what they do: after a small phase jump of the
 * input, a loop with damping 0.707 overshoots by 21 %, 0.354 / (natural frequency) seconds later.
 * The Windows app has the same tests (dsp/mpx.rs, rds.rs).
 */
class LoopResponseTest {
    private val rate = 192_000
    private val settle = 2 * rate
    private val total = settle + rate / 2
    private val chunk = rate / 1000

    /** [step]: phase error per millisecond, 1 = the old phase, 0 = settled. */
    private fun check(step: List<Double>, naturalHz: Double) {
        val low = step.min()
        val peak = step.indexOf(low) * 0.001 * naturalHz
        assertEquals("overshoot", 0.21, -low, 0.04)
        assertEquals("time of the peak in periods", 0.354, peak, 0.05)
    }

    private fun wrap(x: Double, turn: Double) = x - round(x / turn) * turn

    @Test
    fun pilotLoopIs4HzWithDamping0707() {
        val jump = 0.05
        fun pilot(i: Int) = i * MpxDemodulator.PILOT_HZ / rate + if (i >= settle) jump else 0.0
        val re = FloatArray(total)
        val im = FloatArray(total)
        var phase = 0.0
        for (i in 0 until total) {
            phase += 2 * PI * MpxDemodulator.MAX_DEVIATION_HZ * 0.09 * cos(2 * PI * pilot(i)) / rate
            re[i] = cos(phase).toFloat()
            im[i] = sin(phase).toFloat()
        }
        val demod = MpxDemodulator(rate)
        val left = FloatArray(chunk)
        val right = FloatArray(chunk)
        val error = ArrayList<Double>()
        for (at in 0 until total step chunk) {
            if (at == settle) assertTrue(demod.pilotLocked)
            if (at >= settle) error += wrap(pilot(at) - demod.pllPhaseCycles, 1.0)
            demod.process(re.copyOfRange(at, at + chunk), im.copyOfRange(at, at + chunk), chunk, left, right)
        }
        check(error.map { (it - error.last()) / jump }, 4.0)
    }

    @Test
    fun rdsCostasLoopIs8HzWithDamping0707() {
        val jump = 0.03
        val mpx = FloatArray(total) { i ->
            val cycles = i * RdsDemodulator.SUBCARRIER_HZ / rate + if (i >= settle) jump else 0.0
            (0.04 * cos(2 * PI * cycles)).toFloat()
        }
        val demod = RdsDemodulator(rate) { }
        val phase = ArrayList<Double>()
        for (at in 0 until total step chunk) {
            if (at >= settle) phase += wrap(demod.costasPhase, 0.5) // locks to either sign
            demod.process(mpx.copyOfRange(at, at + chunk), chunk)
        }
        check(phase.map { (phase.last() - it) / (phase.last() - phase.first()) }, 8.0)
    }
}
