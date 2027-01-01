package ai.vetro.update

import ai.vetro.PlatformKind
import com.sun.net.httpserver.HttpServer
import kotlinx.coroutines.runBlocking
import java.io.File
import java.net.InetSocketAddress
import java.nio.file.Files
import java.security.MessageDigest
import kotlin.random.Random
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertTrue

class AutoUpdateTest {

    @Test
    fun comparesXYStageVersionsAccurately() {
        assertTrue(ReleaseVersion.isNewer("v0.3-Alpha", "0.2-Alpha"))
        assertTrue(ReleaseVersion.isNewer("0.2-Beta", "0.2-Alpha"))
        assertTrue(ReleaseVersion.isNewer("0.2-RC", "0.2-Beta"))
        assertTrue(ReleaseVersion.isNewer("0.2-Stable", "0.2-RC"))
        assertTrue(ReleaseVersion.isNewer("1.0-Alpha", "0.9-Stable"))
        assertFalse(ReleaseVersion.isNewer("v0.2-Alpha", "0.2-Alpha"))
        assertFalse(ReleaseVersion.isNewer("0.1-Stable", "0.2-Alpha"))
        assertTrue(ReleaseVersion.isNewer("v0.5.1-Alpha", "0.5-Alpha"))
        assertTrue(ReleaseVersion.isNewer("v0.5.1-Alpha", "0.4-Alpha"))
        assertFalse(ReleaseVersion.isNewer("v0.5-Alpha", "0.5.1-Alpha"))
        // A hotfix is published as ".1" and calls itself "_Hotfix": newer than what it fixes, not than itself.
        assertTrue(ReleaseVersion.isNewer("v1.0.1-Beta.1", "1.0.1-Beta"))
        assertTrue(ReleaseVersion.isNewer("1.0.1-Beta_Hotfix", "1.0.1-Beta"))
        assertFalse(ReleaseVersion.isNewer("v1.0.1-Beta.1", "1.0.1-Beta_Hotfix"))
        assertFalse(ReleaseVersion.isNewer("v1.0.1-Beta", "1.0.1-Beta_Hotfix"))
        assertTrue(ReleaseVersion.isNewer("v1.0.2-Beta", "1.0.1-Beta_Hotfix"))
        // The second hotfix is published as ".2".
        assertTrue(ReleaseVersion.isNewer("v1.0.1-Beta.2", "1.0.1-Beta_Hotfix"))
        assertTrue(ReleaseVersion.isNewer("v1.0.1-Beta.2", "1.0.1-Beta"))
        assertFalse(ReleaseVersion.isNewer("v1.0.1-Beta.2", "1.0.1-Beta_Hotfix2"))
        assertTrue(ReleaseVersion.isNewer("v1.1-Alpha", "1.0.1-Beta_Hotfix2"))
        assertTrue(ReleaseVersion.isNewer("v1.1.1-Alpha", "1.1-Alpha"))
        assertTrue(ReleaseVersion.isNewer("v1.1.2-Alpha", "1.1.1-Alpha"))
    }

    @Test
    fun alphaBuildIsOfferedPrereleasesAndStableIsNot() {
        listOf("0.4-Alpha", "0.5.1-Alpha", "0.6-Beta", "0.6-Beta.2", "1.0-RC").forEach {
            assertTrue(ReleaseVersion.includesPrereleasesByDefault(it), it)
        }
        assertFalse(ReleaseVersion.includesPrereleasesByDefault("1.0"))
        assertFalse(ReleaseVersion.includesPrereleasesByDefault("1.0-Stable"))

        val payload = """[{"tag_name":"v0.5-Alpha","prerelease":true,"assets":[
            {"name":"a.apk","browser_download_url":"https://example.test/a.apk","size":1}]}]"""
        fun offered(installed: String) = GithubReleaseFetcher().selectBestRelease(
            payload, PlatformKind.Android, ReleaseVersion.includesPrereleasesByDefault(installed),
        )?.tag
        assertEquals("v0.5-Alpha", offered("0.4-Alpha"))
        assertEquals(null, offered("0.4-Stable"))
    }

    @Test
    fun checksAgainWhileTheAppStaysOpen() {
        val minute = 60_000L
        val last = 1_000_000_000L
        assertTrue(AppUpdateManager.checkDue(last, 0L, ok = false))
        assertFalse(AppUpdateManager.checkDue(last + 9 * minute, last, ok = true))
        assertTrue(AppUpdateManager.checkDue(last + 10 * minute, last, ok = true))
        assertFalse(AppUpdateManager.checkDue(last + 4 * minute, last, ok = false))
        assertTrue(AppUpdateManager.checkDue(last + 5 * minute, last, ok = false))
        assertTrue(AppUpdateManager.checkDue(last - minute, last, ok = true))
    }

    @Test
    fun selectsPlatformAssetAndSha256DigestFromGithubReleases() {
        val sampleSha = "a".repeat(64)
        val payload = """
            [
              {
                "tag_name": "v0.4-Alpha",
                "name": "Draft release",
                "draft": true,
                "prerelease": true,
                "html_url": "https://github.com/Phnem/VetroMind/releases/tag/v0.4-Alpha",
                "assets": [
                  {"name": "Vetro-Mind-0.4-Alpha-android-signed.apk", "browser_download_url": "https://example.com/04.apk", "size": 100}
                ]
              },
              {
                "tag_name": "v0.3-Alpha",
                "name": "Vetro Mind 0.3-Alpha",
                "body": "Auto-update test release",
                "draft": false,
                "prerelease": true,
                "html_url": "https://github.com/Phnem/VetroMind/releases/tag/v0.3-Alpha",
                "assets": [
                  {"name": "Vetro-Mind-0.3-Alpha-windows.msi", "browser_download_url": "https://example.com/03.msi", "size": 50000000, "digest": "sha256:$sampleSha"},
                  {"name": "Vetro-Mind-0.3-Alpha-android-signed.apk", "browser_download_url": "https://example.com/03.apk", "size": 16000000, "digest": "sha256:$sampleSha"}
                ]
              }
            ]
        """.trimIndent()

        val fetcher = GithubReleaseFetcher()
        val win = fetcher.selectBestRelease(payload, PlatformKind.Windows, includePrereleases = true)
        assertNotNull(win)
        assertEquals("v0.3-Alpha", win.tag)
        assertEquals("Vetro-Mind-0.3-Alpha-windows.msi", win.assetName)
        assertEquals(sampleSha, win.sha256)

        val android = fetcher.selectBestRelease(payload, PlatformKind.Android, includePrereleases = true)
        assertNotNull(android)
        assertEquals("Vetro-Mind-0.3-Alpha-android-signed.apk", android.assetName)

        // When prereleases disabled, v0.3-Alpha is skipped
        assertEquals(null, fetcher.selectBestRelease(payload, PlatformKind.Android, includePrereleases = false))
    }

    @Test
    fun chunkedDownloaderParallelDownloadAndShaVerification() = runBlocking {
        val data = Random(42).nextBytes(5 * 1024 * 1024 + 12345)
        val expectedSha = MessageDigest.getInstance("SHA-256").digest(data).joinToString("") { "%02x".format(it) }

        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        server.createContext("/pkg") { ex ->
            val range = ex.requestHeaders.getFirst("Range")
            if (range != null && range.startsWith("bytes=")) {
                val parts = range.removePrefix("bytes=").split("-")
                val start = parts[0].toInt()
                val end = parts.getOrNull(1)?.takeIf { it.isNotEmpty() }?.toInt() ?: (data.size - 1)
                val slice = data.copyOfRange(start, end + 1)
                ex.responseHeaders.add("Content-Range", "bytes $start-$end/${data.size}")
                ex.sendResponseHeaders(206, slice.size.toLong())
                ex.responseBody.use { it.write(slice) }
            } else {
                ex.sendResponseHeaders(200, data.size.toLong())
                ex.responseBody.use { it.write(data) }
            }
        }
        server.start()

        val tempDir = Files.createTempDirectory("vetro-update-test").toFile()
        try {
            val port = server.address.port
            val downloader = ChunkedDownloader(
                dir = tempDir,
                filePrefix = "test-app",
                fileExtension = "msi",
                connections = 4,
            )
            var lastDone = 0L
            val file = downloader.download(
                DownloadTarget(
                    id = "v0.3-Alpha",
                    url = "http://127.0.0.1:$port/pkg",
                    sizeBytes = data.size.toLong(),
                    sha256 = expectedSha,
                ),
            ) { done, _ -> lastDone = done }

            assertTrue(file.isFile)
            assertEquals(data.size.toLong(), lastDone)
            assertContentEquals(data, file.readBytes())
            assertFalse(File(tempDir, "test-app-v0.3-Alpha.msi.part.map").exists())

            // Bad SHA-256 must throw UpdateIntegrityException and remove the bad file
            assertFailsWith<UpdateIntegrityException> {
                downloader.download(
                    DownloadTarget(
                        id = "v0.3-Bad",
                        url = "http://127.0.0.1:$port/pkg",
                        sizeBytes = data.size.toLong(),
                        sha256 = "0".repeat(64),
                    ),
                ) { _, _ -> }
            }
            assertFalse(downloader.fileFor("v0.3-Bad").exists())
        } finally {
            server.stop(0)
            tempDir.deleteRecursively()
        }
    }
}
