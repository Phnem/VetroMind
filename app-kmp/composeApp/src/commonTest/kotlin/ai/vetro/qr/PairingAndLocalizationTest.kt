package ai.vetro.qr

import ai.vetro.ui.i18n.EnStrings
import ai.vetro.ui.i18n.RuStrings
import ai.vetro.ui.i18n.stringsFor
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertNull

class PairingAndLocalizationTest {
    @Test
    fun parsesVetroMindAndLegacyPairingUris() {
        val uri = "vetromind://pair?v=1&host=vetro-host-PC&fp=abcd1234&lan=http://192.168.1.50:11435&token=tok_xyz"
        val parsed = parsePairingInput(uri)
        assertNotNull(parsed)
        assertEquals("vetro-host-PC", parsed.hostId)
        assertEquals("abcd1234", parsed.fingerprint)
        assertEquals("http://192.168.1.50:11435", parsed.lanUrl)
        assertEquals("tok_xyz", parsed.oneTimeToken)

        val legacy = parsePairingInput("vetroai://pair?v=1&host=h1&fp=f1&lan=http://10.0.0.5:11435&token=t1")
        assertNotNull(legacy)
        assertEquals("http://10.0.0.5:11435", legacy.lanUrl)

        val bare = parsePairingInput("http://192.168.0.10:11435/")
        assertNotNull(bare)
        assertEquals("http://192.168.0.10:11435", bare.lanUrl)
        assertEquals("", bare.oneTimeToken)

        assertNull(parsePairingInput("not-a-valid-qr"))
        assertNull(parsePairingInput("vetromind://pair?v=1&lan=ftp://bad"))
    }

    @Test
    fun resolvesEnAndRuStringTables() {
        assertEquals(EnStrings, stringsFor("en"))
        assertEquals(EnStrings, stringsFor("EN"))
        assertEquals(RuStrings, stringsFor("ru"))
        assertEquals("Vetro Mind", EnStrings.appName)
        assertEquals("Vetro Mind", RuStrings.appName)
    }
}
