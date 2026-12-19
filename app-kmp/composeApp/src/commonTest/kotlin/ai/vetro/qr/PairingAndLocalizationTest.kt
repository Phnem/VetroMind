package ai.vetro.qr

import ai.vetro.hostOrigin
import ai.vetro.ui.i18n.EnStrings
import ai.vetro.ui.i18n.RuStrings
import ai.vetro.ui.i18n.stringsFor
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertNull

class PairingAndLocalizationTest {
    @Test
    fun normalizesHostAndRejectsCredentials() {
        assertEquals("http://127.0.0.1:11435", hostOrigin(" USB "))
        assertEquals("http://192.168.1.6:11435", hostOrigin("192.168.1.6/"))
        assertEquals("http://my.host:9000", hostOrigin("my.host:9000"))
        assertEquals("https://my.host", hostOrigin("https://my.host/"))
        assertEquals("http://[::1]:11435", hostOrigin("[::1]"))
        for (bad in listOf("", "http://user:key@host", "x:65536", "x/path", "foo?token=x", "two words"))
            assertNull(hostOrigin(bad))
    }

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
    fun parsesTheSingleV2QrWithEveryRoute() {
        fun qr(json: String) =
            "vetromind://pair?v=2&d=" + java.util.Base64.getUrlEncoder().withoutPadding().encodeToString(json.toByteArray())
        val full = parsePairingInput(
            qr(
                """{"v":2,"host_id":"vetro-host-PC","host_name":"PC","token":"tok","exp":1,"tunnel":{"host_id":"vetro-host-PC",""" +
                    """"lan":["192.168.1.50:11435"],"iroh":{"id":"abc","addrs":["192.168.1.50:5555"]},"cf":{"url":"https://r.workers.dev","psk":"k"}}}""",
            ),
        )
        assertNotNull(full)
        assertEquals("http://192.168.1.50:11435", full.lanUrl)
        assertEquals("tok", full.oneTimeToken)
        assertEquals("PC", full.hostName)
        assertEquals(true, full.tunnelJson.contains("\"iroh\"") && full.tunnelJson.contains("\"cf\""))

        // Away from home the QR may have no LAN address: the tunnel still carries it.
        val remoteOnly = parsePairingInput(qr("""{"v":2,"host_id":"h","token":"t","tunnel":{"cf":{"url":"https://r.workers.dev","psk":"k"}}}"""))
        assertNotNull(remoteOnly)
        assertEquals(ai.vetro.TUNNEL_ONLY_ADDRESS, remoteOnly.lanUrl)

        assertNull(parsePairingInput(qr("""{"v":2,"host_id":"h","token":"t","tunnel":{}}""")), "a code with no route is useless")
        assertNull(parsePairingInput(qr("""{"v":2,"host_id":"h","tunnel":{"lan":["10.0.0.2:1"]}}""")), "no token")
        assertNull(parsePairingInput("vetromind://pair?v=2&d=%%%"))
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
