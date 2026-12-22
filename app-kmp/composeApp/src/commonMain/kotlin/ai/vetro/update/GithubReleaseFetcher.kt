package ai.vetro.update

import ai.vetro.AppMeta
import ai.vetro.PlatformKind
import ai.vetro.currentPlatform
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import okhttp3.OkHttpClient
import okhttp3.Request
import java.io.IOException

@Serializable
data class UpdateRelease(
    val tag: String,
    val name: String,
    val notes: String,
    val htmlUrl: String,
    val prerelease: Boolean,
    val assetName: String,
    val downloadUrl: String,
    val sizeBytes: Long,
    val sha256: String?,
    /** Set for a package that installs without a window; it is taken only with this signature. */
    val signatureUrl: String? = null,
) {
    val silent: Boolean get() = signatureUrl != null
}

@Serializable
private data class GhReleaseDto(
    @SerialName("tag_name") val tagName: String = "",
    val name: String? = null,
    val body: String? = null,
    @SerialName("html_url") val htmlUrl: String = "",
    val draft: Boolean = false,
    val prerelease: Boolean = false,
    val assets: List<GhAssetDto> = emptyList(),
)

@Serializable
private data class GhAssetDto(
    val name: String = "",
    @SerialName("browser_download_url") val browserDownloadUrl: String = "",
    val size: Long = 0L,
    val digest: String? = null,
)

/**
 * Fetches releases from `https://api.github.com/repos/Phnem/VetroMind/releases`
 * and selects the newest compatible release + platform installer asset (.apk / .msi / .deb / .dmg).
 */
class GithubReleaseFetcher(
    private val owner: String = GITHUB_OWNER,
    private val repo: String = GITHUB_REPO,
    private val client: OkHttpClient = ChunkedDownloader.defaultHttp11Client(),
) {
    private val json = Json { ignoreUnknownKeys = true }

    suspend fun fetchLatest(
        platform: PlatformKind = currentPlatform(),
        includePrereleases: Boolean = ReleaseVersion.includesPrereleasesByDefault(AppMeta.VERSION),
    ): UpdateRelease? = withContext(Dispatchers.IO) {
        // The property exists to try an update against a local list; a silent package still has to be signed.
        val url = System.getProperty("vetro.update.feed")
            ?: "https://api.github.com/repos/$owner/$repo/releases?per_page=15"
        val req = Request.Builder()
            .url(url)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .header("User-Agent", "VetroMind/${AppMeta.VERSION}")
            .build()

        val raw = client.newCall(req).execute().use { resp ->
            if (!resp.isSuccessful) throw IOException("GitHub API HTTP ${resp.code}")
            resp.body?.string().orEmpty()
        }
        selectBestRelease(raw, platform, includePrereleases, silent = stagesSilently())
    }

    internal fun selectBestRelease(
        releasesJson: String,
        platform: PlatformKind,
        includePrereleases: Boolean,
        silent: Boolean = false,
    ): UpdateRelease? {
        val dtos = json.decodeFromString<List<GhReleaseDto>>(releasesJson)
        val requiredExt = when (platform) {
            PlatformKind.Android -> ".apk"
            PlatformKind.Windows -> ".msi"
            PlatformKind.Linux -> ".deb"
            PlatformKind.MacOs -> ".dmg"
        }

        return dtos
            .asSequence()
            .filter { !it.draft }
            .filter { includePrereleases || !it.prerelease }
            .mapNotNull { dto ->
                val ver = ReleaseVersion.parse(dto.tagName) ?: return@mapNotNull null
                fun named(suffix: String) = dto.assets.firstOrNull { a ->
                    a.name.endsWith(suffix, ignoreCase = true) && a.browserDownloadUrl.isNotBlank()
                }
                // A release without a signed package is still offered, with the installer.
                val portable = if (silent && platform == PlatformKind.Windows) named(SILENT_PACKAGE) else null
                val signature = portable?.let { named(it.name + ".sig") }
                val asset = portable?.takeIf { signature != null } ?: named(requiredExt) ?: return@mapNotNull null
                val sha = asset.digest
                    ?.trim()
                    ?.takeIf { it.startsWith("sha256:", ignoreCase = true) }
                    ?.substringAfter(':')
                    ?.takeIf { it.length == 64 }
                ver to UpdateRelease(
                    tag = dto.tagName,
                    name = dto.name?.takeIf { it.isNotBlank() } ?: dto.tagName,
                    notes = dto.body.orEmpty().trim(),
                    htmlUrl = dto.htmlUrl,
                    prerelease = dto.prerelease,
                    assetName = asset.name,
                    downloadUrl = asset.browserDownloadUrl,
                    sizeBytes = asset.size,
                    sha256 = sha,
                    signatureUrl = signature?.browserDownloadUrl,
                )
            }
            .maxByOrNull { it.first }
            ?.second
    }

    companion object {
        const val GITHUB_OWNER = "Phnem"
        const val GITHUB_REPO = "VetroMind"
        const val SILENT_PACKAGE = "-windows-app.zip"
    }
}
