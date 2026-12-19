package ai.vetro.update

import ai.vetro.PlatformKind
import kotlinx.coroutines.runBlocking
import java.nio.file.Files
import java.security.MessageDigest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertTrue

/**
 * Real-network check of the update path: an installed 0.3 build asks GitHub, finds the 0.4 release, downloads
 * the Windows installer with the same chunked downloader and verifies its SHA-256. It stops before running the
 * installer. Skipped unless VETRO_LIVE_UPDATE is set, so ordinary test runs never touch the network.
 */
class LiveUpdateTest {
    @Test
    fun installed03FindsDownloadsAndVerifies04() = runBlocking {
        val expected = System.getenv("VETRO_LIVE_UPDATE") ?: return@runBlocking
        val installed = "0.3-Alpha"
        val release = GithubReleaseFetcher().fetchLatest(
            PlatformKind.Windows,
            ReleaseVersion.includesPrereleasesByDefault(installed),
        )
        assertNotNull(release, "GitHub returned no Windows release")
        println("LIVE latest=${release.tag} asset=${release.assetName} size=${release.sizeBytes} sha=${release.sha256}")
        assertTrue(ReleaseVersion.isNewer(release.tag, installed), "${release.tag} must be newer than $installed")
        assertEquals(expected, release.tag, "latest release is not the one under test")
        assertTrue(release.assetName.endsWith(".msi"), "Windows update must be the MSI, got ${release.assetName}")
        assertNotNull(release.sha256, "release asset carries no SHA-256 digest")

        val dir = Files.createTempDirectory("vetro-live-update").toFile()
        try {
            var peak = 0L
            val started = System.nanoTime()
            val file = ChunkedDownloader(dir = dir, filePrefix = "vetro-mind", fileExtension = "msi").download(
                DownloadTarget(release.tag, release.downloadUrl, release.sizeBytes, release.sha256),
            ) { done, _ -> peak = maxOf(peak, done) }
            val seconds = (System.nanoTime() - started) / 1e9
            val actual = MessageDigest.getInstance("SHA-256").digest(file.readBytes()).joinToString("") { "%02x".format(it) }
            println("LIVE downloaded ${file.length()} bytes in ${"%.1f".format(seconds)} s, sha256=$actual")
            assertEquals(release.sizeBytes, file.length())
            assertEquals(release.sha256, actual)
            assertEquals(release.sizeBytes, peak)
        } finally {
            dir.deleteRecursively()
        }
    }
}
