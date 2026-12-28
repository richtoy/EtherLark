package com.mantz_it.rfanalyzer.addon.wireless

import android.content.Context
import android.content.SharedPreferences
import android.util.Log
import com.mantz_it.nativewireless.NativeWireless
import com.mantz_it.rfanalyzer.ui.tabs.DemodulationMode
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.concurrent.locks.ReentrantReadWriteLock
import kotlin.concurrent.read
import kotlin.concurrent.write

/**
 * <h1>RF Analyzer - Wi-Fi and Bluetooth reception</h1>
 *
 * Module:      LocalWireless.kt
 * Description: Runs the native Wi-Fi/Bluetooth decoder in the WiFi and Bluetooth modes and holds
 *              its tables for the screens (WirelessUi.kt). Receive only. Process-wide, like the DAB
 *              receiver:
 *
 *                Scheduler thread --onSamples--> NativeWireless (decodes on its own thread)
 *                                                    |  tuneFrequency(), tables()
 *                AnalyzerService <--radio-- loop, every 50 ms --> wifi / bt (StateFlows)
 *
 *              The samples bypass the demodulator: at 20 MSps it could not shift and resample
 *              them. The decoder says which channel it wants next (it times the scan), the loop
 *              tunes the radio there.
 *
 * Part of Richard's personal RF Analyzer fork.
 * License: http://www.gnu.org/licenses/gpl.html GPL version 2 or higher
 */
object LocalWireless {
    private const val TAG = "LocalWireless"
    private const val PREFS = "local_wireless"
    private const val LOOP_MS = 50L

    /** What the modes need from the app; installed by AnalyzerService. */
    interface Radio {
        /** The source can receive these modes: a HackRF. */
        fun canTune(): Boolean
        /** A file plays: nothing to tune, the recording must have the right frequency and rate. */
        fun isFile(): Boolean
        /** While an IQ recording runs the frequency stays. */
        fun isRecording(): Boolean
        fun tuning(): RadioTuning
        fun tune(tuning: RadioTuning)
        /** The HackRF's gains, also while another source is chosen. */
        var gains: HackrfGains
    }

    @Volatile var radio: Radio? = null

    private val _wifi = MutableStateFlow(WifiTables())
    val wifi: StateFlow<WifiTables> = _wifi.asStateFlow()
    private val _bt = MutableStateFlow(BtTables())
    val bt: StateFlow<BtTables> = _bt.asStateFlow()
    private val _settings = MutableStateFlow(WirelessSettings())
    val settings: StateFlow<WirelessSettings> = _settings.asStateFlow()

    /** The mode, null in all others. */
    @Volatile private var mode: DemodulationMode? = null
    private val wifiMode get() = mode == DemodulationMode.WIFI

    /** Set while the decoder wants samples (checked by the Scheduler for every packet). */
    @Volatile var receiving = false
        private set
    private var native: NativeWireless? = null
    /** Readers use [native] (samples, loop), the writer opens and closes it. */
    private val nativeLock = ReentrantReadWriteLock()

    private var prefs: SharedPreferences? = null
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var loop: Job? = null
    /** Kept over restarts: the app may be ended in one of the modes. */
    private var before: RadioBefore? = null
        set(value) {
            field = value
            prefs?.edit()?.putString("before", value?.let { wirelessJson.encodeToString(RadioBefore.serializer(), it) })?.apply()
        }
    private var lastSource = 0L

    fun DemodulationMode.isWireless() = this == DemodulationMode.WIFI || this == DemodulationMode.BT

    /** The decoder's settings: from a file it uses every sample, from a radio it waits until a new frequency has settled. */
    private fun params(settings: WirelessSettings) = settings.toParams(wifiMode, fromFile = radio?.isFile() == true)

    fun init(context: Context) {
        if (prefs != null) return
        prefs = context.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        try {
            prefs?.getString("settings", null)?.let { _settings.value = wirelessJson.decodeFromString<WirelessSettings>(it) }
            prefs?.getString("before", null)?.let { before = wirelessJson.decodeFromString<RadioBefore>(it) }
        } catch (e: IllegalArgumentException) {
            Log.w(TAG, "init: unreadable settings: ${e.message}")
        }
    }

    private fun save(newSettings: WirelessSettings) {
        _settings.value = newSettings
        prefs?.edit()?.putString("settings", wirelessJson.encodeToString(WirelessSettings.serializer(), newSettings))?.apply()
    }

    // ------------------------------------------------------------------ from AnalyzerService (main thread)

    /** The demodulation mode was changed, also while the analyzer is stopped. */
    fun onModeChanged(newMode: DemodulationMode) {
        val r = radio ?: return
        if (newMode.isWireless()) {
            if (mode == null && before == null && !r.isFile()) { // before is set if the app was ended in the mode
                before = RadioBefore(r.tuning(), r.gains)
                _settings.value.gains?.let { r.gains = it }
            }
            mode = newMode
            nativeLock.read { native?.setParams(params(_settings.value)) }
            tuneTo(_settings.value.sourceFrequency(wifiMode))
        } else if (mode != null) {
            mode = null
            stop()
            before?.let {
                save(_settings.value.keepingGains(now = r.gains, before = it.gains))
                r.gains = it.gains
                // unless something else was tuned already (a bookmark, an FM preset)
                if (r.tuning().source == lastSource && !r.isRecording()) r.tune(it.tuning)
            }
            before = null
        }
    }

    /** The analyzer runs in a WiFi or Bluetooth mode. */
    fun start(newMode: DemodulationMode) {
        if (mode != newMode) onModeChanged(newMode)
        if (receiving || !NativeWireless.isAvailable) return
        _wifi.value = WifiTables()
        _bt.value = BtTables()
        nativeLock.write { native = NativeWireless(params(_settings.value)) }
        receiving = true
        Log.i(TAG, "start: $newMode")
        loop = scope.launch {
            var tick = 0
            while (isActive) {
                nativeLock.read { native?.tuneFrequency() }?.let { tuneTo(it) }
                if (tick++ % 2 == 0) {
                    val tables = withContext(Dispatchers.Default) {
                        try {
                            nativeLock.read { native?.tables() }?.let(::parseWirelessTables)
                        } catch (e: IllegalArgumentException) {
                            Log.e(TAG, "unreadable tables: ${e.message}")
                            null
                        }
                    }
                    when (tables) {
                        is WifiTables -> _wifi.value = tables
                        is BtTables -> _bt.value = tables
                    }
                }
                delay(LOOP_MS)
            }
        }
    }

    /** The analyzer stops or leaves the modes; the last tables stay visible. */
    fun stop() {
        if (!receiving) return
        receiving = false
        loop?.cancel()
        loop = null
        nativeLock.write {
            native?.close()
            native = null
        }
        Log.i(TAG, "stop: Wi-Fi load ${_wifi.value.load}, ${_wifi.value.dropped} blocks lost; " +
            "Bluetooth load ${_bt.value.load}, ${_bt.value.dropped} blocks lost")
    }

    /** Puts the radio on [source] unless it is there already (the user may have dragged it away). */
    private fun tuneTo(source: Long) {
        val r = radio ?: return
        if (!r.canTune()) return
        val t = r.tuning()
        val bt = _settings.value.btChannel
        val channel = if (wifiMode) source else source + WirelessChannels.btTuneOffset(bt)
        if (r.isRecording() && (t.source != source || t.rate != WIRELESS_RATE)) return
        lastSource = source
        if (t.source == source && t.rate == WIRELESS_RATE && t.channel == channel) return
        // The visible band moves along with the channel; coming from elsewhere, all of it is shown.
        val followed = t.viewCenter + (source - t.source)
        val fits = t.rate == WIRELESS_RATE && t.source > 2_000_000_000 &&
            followed - t.viewSpan / 2 >= source - WIRELESS_RATE / 2 && followed + t.viewSpan / 2 <= source + WIRELESS_RATE / 2
        r.tune(RadioTuning(
            WIRELESS_RATE, source, if (fits) t.viewSpan else WIRELESS_RATE, if (fits) followed else source, channel,
            channelWidth = when {
                wifiMode -> 20_000_000
                WirelessChannels.isClassic(bt) -> 19_000_000
                WirelessChannels.isLogitech(bt) -> 18_000_000
                WirelessChannels.isLink(bt) -> 20_000_000
                else -> 2_000_000
            },
        ))
    }

    // ------------------------------------------------------------------ from the Scheduler thread

    /** [count] floats of [iq] (I and Q in turn) received at [centerHz]. */
    fun onSamples(iq: FloatArray, count: Int, centerHz: Long, sampleRate: Int) {
        nativeLock.read { native?.feed(iq, count, centerHz, sampleRate) }
    }

    // ------------------------------------------------------------------ from the screens (main thread)

    fun change(newSettings: WirelessSettings) {
        if (newSettings == _settings.value) return
        save(newSettings)
        if (mode == null) return
        val running = nativeLock.read { native?.setParams(params(newSettings)) != null }
        if (!running) tuneTo(newSettings.sourceFrequency(wifiMode)) // else the loop does
    }

    /** The tuning wheel: one channel up or down. */
    fun step(dir: Int) {
        val s = _settings.value
        val now = when {
            wifiMode -> if (s.wifiScan && receiving) _wifi.value.channel else s.wifiChannel
            else -> if (s.btCycling && receiving) _bt.value.channel else s.btChannel
        }
        change(s.stepped(wifiMode, dir, now))
    }

    /** A frequency tapped in the waterfall or typed: the channel nearest to it. */
    fun selectNearest(frequencyHz: Long) = change(_settings.value.nearest(wifiMode, frequencyHz))

    fun reset() {
        nativeLock.read { native?.reset() }
    }
}
