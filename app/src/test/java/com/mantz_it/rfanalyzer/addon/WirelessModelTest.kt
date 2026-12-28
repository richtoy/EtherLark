package com.mantz_it.rfanalyzer.addon

import com.mantz_it.rfanalyzer.addon.wireless.BtTables
import com.mantz_it.rfanalyzer.addon.wireless.HackrfGains
import com.mantz_it.rfanalyzer.addon.wireless.WifiTables
import com.mantz_it.rfanalyzer.addon.wireless.WirelessChannels
import com.mantz_it.rfanalyzer.addon.wireless.WirelessSettings
import com.mantz_it.rfanalyzer.addon.wireless.parseWirelessTables
import com.mantz_it.rfanalyzer.addon.wireless.wirelessJson
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The WiFi and Bluetooth modes' settings, and the tables as the Rust side writes them. */
class WirelessModelTest {
    /** Written by the Rust tests: RFA_JSON=../../app/src/test/resources/wireless cargo test session */
    private fun tables(name: String) =
        parseWirelessTables(javaClass.getResource("/wireless/$name.json")!!.readText())

    @Test
    fun wifiTablesFromTheDecoder() {
        val t = tables("wifi") as WifiTables
        assertEquals(6, t.channel)
        assertEquals(2437, t.mhz)
        assertEquals("Say \"hi\"", t.networks.single().ssid)
        assertEquals("02:00:00:00:00:1F", t.networks.single().bssid)
        assertEquals(WirelessChannels.wifi24, t.channels.map { it.channel })
        assertEquals(0, t.strip.size % 4)
        assertTrue(t.packets.isNotEmpty())
    }

    @Test
    fun bluetoothTablesFromTheDecoder() {
        val t = tables("bt") as BtTables
        assertEquals(38, t.channel)
        assertEquals("Test tag · Espressif Systems (Shanghai)", t.devices.single().about)
        assertEquals(listOf(37, 38, 39), t.perChannel.map { it.channel })
        assertEquals(3, t.strip.size)
    }

    @Test
    fun logitechTablesFromTheDecoder() {
        val t = tables("logitech") as BtTables
        assertTrue(t.isLogitech)
        val d = t.logitech.single()
        assertEquals("Mouse", d.what)
        assertEquals(2411, d.mhz)
        assertEquals(4, d.answers)
        assertEquals(8, t.logitechPackets.size)
        assertEquals(4, t.logitechPackets.count { it.fromReceiver })
        assertEquals(8, t.logitechList(hideUpkeep = false).size)
        assertEquals(List(4) { "Mouse" }, t.logitechList(hideUpkeep = true).map { it.kind })
    }

    @Test
    fun connectionsFromTheDecoder() {
        val t = tables("links") as BtTables
        assertTrue(t.isLink)
        val c = t.links.single()
        assertEquals("506552A6", c.addr)
        assertEquals("Probably a mouse or keyboard", c.guess)
        assertEquals(7.5f, c.intervalMs)
        assertEquals(11, c.data)
        assertEquals(11, t.linkList(hideUpkeep = true).size)
        assertEquals(22, t.linkList(hideUpkeep = false).size)
        assertEquals(true, t.linkPackets.first().fromPeripheral)
    }

    @Test
    fun connectionRanges() {
        assertEquals(listOf("2404–2422", "2424–2442", "2444–2462", "2460–2478"), WirelessChannels.links.map(WirelessChannels::btName))
        assertEquals(2_469_000_000, WirelessChannels.btSourceFrequency(124))
        assertFalse(WirelessChannels.isLogitech(WirelessChannels.LINK_CYCLE))
        val s = WirelessSettings(btChannel = WirelessChannels.LINK_CYCLE)
        assertTrue(s.btCycling)
        assertEquals(123, s.stepped(wifi = false, dir = 1, now = 122).btChannel)
    }

    @Test
    fun logitechRanges() {
        assertEquals(listOf("2405–2420", "2423–2438", "2441–2456", "2459–2474"), WirelessChannels.logitech.map(WirelessChannels::btName))
        // tuned between two of the channels, not beside them
        assertEquals(2_430_500_000, WirelessChannels.btSourceFrequency(112))
        assertFalse(WirelessChannels.isClassic(WirelessChannels.LOGITECH_CYCLE))
        val s = WirelessSettings(btChannel = WirelessChannels.LOGITECH_CYCLE)
        assertTrue(s.btCycling)
        assertEquals(113, s.stepped(wifi = false, dir = 1, now = 112).btChannel)
        assertEquals(114, s.nearest(wifi = false, frequencyHz = 2_470_000_000).btChannel)
    }

    @Test
    fun channelFrequencies() {
        assertEquals(2_412_000_000, WirelessChannels.wifiFrequency(1))
        assertEquals(5_220_000_000, WirelessChannels.wifiFrequency(44))
        assertEquals(24, WirelessChannels.wifi5.size)
        // 5 MHz below the Low Energy channels, on the middle of the classic ranges
        assertEquals(2_397_000_000, WirelessChannels.btSourceFrequency(37))
        assertEquals(2_471_000_000, WirelessChannels.btSourceFrequency(104))
        assertEquals("2402–2420", WirelessChannels.btName(101))
    }

    @Test
    fun theWheelLeavesTheScanOnTheChannelBesideTheCurrentOne() {
        val s = WirelessSettings(wifiScan = true).stepped(wifi = true, dir = 1, now = 9)
        assertEquals(10, s.wifiChannel)
        assertFalse(s.wifiScan)
        assertEquals(13, WirelessSettings().stepped(wifi = true, dir = 1, now = 13).wifiChannel) // stays at the end
        assertEquals(38, WirelessSettings(btChannel = 0).stepped(wifi = false, dir = 1, now = 37).btChannel)
        assertEquals(103, WirelessSettings(btChannel = 104).stepped(wifi = false, dir = -1, now = 104).btChannel)
    }

    @Test
    fun aTappedFrequencyPicksTheNearestChannel() {
        val s = WirelessSettings()
        assertEquals(6, s.nearest(wifi = true, frequencyHz = 2_438_100_000).wifiChannel)
        assertTrue(s.nearest(wifi = true, frequencyHz = 5_500_000_000).band5)
        assertEquals(39, s.nearest(wifi = false, frequencyHz = 2_470_000_000).btChannel)
        assertEquals(104, WirelessSettings(btChannel = 101).nearest(wifi = false, frequencyHz = 2_475_000_000).btChannel)
    }

    @Test
    fun eachBandHasItsOwnThreshold() {
        val s = WirelessSettings()
        assertTrue(s.toParams(wifi = true).contains("\"threshold_db\":8.0"))
        assertTrue(s.copy(band5 = true).toParams(wifi = true).contains("\"threshold_db\":5.0"))
        assertTrue(s.toParams(wifi = false).contains("\"mode\":\"bt\""))
        assertTrue(s.toParams(wifi = true).contains("\"from_file\":false"))
        assertTrue(s.toParams(wifi = true, fromFile = true).contains("\"from_file\":true"))
    }

    @Test
    fun gainsChangedInTheModesStayTheirs() {
        val others = HackrfGains(amp = true, lna = 32, vga = 42)
        assertEquals(null, WirelessSettings().keepingGains(now = others, before = others).gains)
        val changed = WirelessSettings().keepingGains(now = HackrfGains.recommended, before = others)
        assertEquals(HackrfGains.recommended, changed.gains)
        assertEquals(others, changed.keepingGains(now = others, before = others).gains)
        assertEquals(changed, wirelessJson.decodeFromString<WirelessSettings>(wirelessJson.encodeToString(WirelessSettings.serializer(), changed)))
    }
}
