package ai.vetro.update

import ai.vetro.AppMeta
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import java.io.File
import java.io.IOException

enum class UpdateFailureKind { CHECK, DOWNLOAD, VERIFY, INSTALL }

sealed interface AppUpdateState {
    data object Idle : AppUpdateState
    data object Checking : AppUpdateState
    data class UpToDate(val checkedAtMs: Long) : AppUpdateState
    data class Available(val release: UpdateRelease) : AppUpdateState
    data class Downloading(
        val release: UpdateRelease,
        val doneBytes: Long,
        val totalBytes: Long,
        val speedBytesPerSec: Long,
    ) : AppUpdateState {
        val fraction: Float get() = if (totalBytes > 0L) (doneBytes.toFloat() / totalBytes).coerceIn(0f, 1f) else 0f
    }

    data class Verifying(val release: UpdateRelease) : AppUpdateState
    data class Ready(val release: UpdateRelease, val file: File) : AppUpdateState
    data class NeedsPermission(val release: UpdateRelease, val file: File) : AppUpdateState
    data class Installing(val release: UpdateRelease) : AppUpdateState
    data class Failed(
        val release: UpdateRelease?,
        val kind: UpdateFailureKind,
        val detail: String? = null,
    ) : AppUpdateState

    fun activeRelease(): UpdateRelease? = when (this) {
        is Available -> release
        is Downloading -> release
        is Verifying -> release
        is Ready -> release
        is NeedsPermission -> release
        is Installing -> release
        is Failed -> release
        else -> null
    }
}

/**
 * Application-scoped auto-update coordinator (modeled after Vetro Collection's `AppUpdateManager`).
 * Lives above UI screens so downloads & verification survive tab switches and screen rotation.
 */
object AppUpdateManager {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val fetcher = GithubReleaseFetcher()
    private val downloader: ChunkedDownloader by lazy {
        ChunkedDownloader(
            dir = updateCacheDir(),
            filePrefix = "vetro-mind",
            fileExtension = updateFileExtension(),
        )
    }
    private val downloadMutex = Mutex()
    private var downloadJob: Job? = null
    private var lastCheckMs: Long = 0L

    private val _state = MutableStateFlow<AppUpdateState>(AppUpdateState.Idle)
    val state: StateFlow<AppUpdateState> = _state.asStateFlow()

    private val _dismissedTag = MutableStateFlow<String?>(null)
    val dismissedTag: StateFlow<String?> = _dismissedTag.asStateFlow()

    @Volatile
    var onBeforeDesktopExit: () -> Unit = {}

    val installedVersion: String get() = AppMeta.VERSION

    fun checkOnStartup() {
        val now = System.currentTimeMillis()
        if (now - lastCheckMs < STARTUP_MIN_INTERVAL_MS && _state.value !is AppUpdateState.Idle) return
        scope.launch {
            checkInternal(force = false, autoDownload = true)
        }
    }

    fun checkNow() {
        scope.launch {
            checkInternal(force = true, autoDownload = false)
        }
    }

    private suspend fun checkInternal(force: Boolean, autoDownload: Boolean) {
        val cur = _state.value
        if (cur is AppUpdateState.Checking || cur is AppUpdateState.Downloading ||
            cur is AppUpdateState.Verifying || cur is AppUpdateState.Installing
        ) return

        if (force) _state.value = AppUpdateState.Checking
        val result = runCatching {
            fetcher.fetchLatest(
                includePrereleases = ReleaseVersion.includesPrereleasesByDefault(installedVersion),
            )
        }
        lastCheckMs = System.currentTimeMillis()
        val release = result.getOrElse { err ->
            if (force) {
                _state.value = AppUpdateState.Failed(null, UpdateFailureKind.CHECK, err.message)
            }
            return
        }

        if (release == null || !ReleaseVersion.isNewer(release.tag, installedVersion)) {
            _state.value = AppUpdateState.UpToDate(lastCheckMs)
            return
        }

        // Check if this exact release was already downloaded & verified on disk
        val cached = downloader.downloaded(release.tag)
        if (cached != null && verifyDownloadedPackage(cached) is PackageVerdict.Ok) {
            _state.value = AppUpdateState.Ready(release, cached)
            return
        }

        _state.value = AppUpdateState.Available(release)
        if (autoDownload && isUnmeteredNetwork()) {
            runDownload(release)
        }
    }

    fun startDownload() {
        if (downloadJob?.isActive == true) return
        val release = when (val s = _state.value) {
            is AppUpdateState.Available -> s.release
            is AppUpdateState.Failed -> s.release
            else -> null
        } ?: return
        _dismissedTag.value = null
        downloadJob = scope.launch { runDownload(release) }
    }

    fun cancelDownload() {
        downloadJob?.cancel()
        downloadJob = null
    }

    fun dismissOffer() {
        val tag = _state.value.activeRelease()?.tag ?: return
        _dismissedTag.value = tag
    }

    fun install() {
        val (release, file) = when (val s = _state.value) {
            is AppUpdateState.Ready -> s.release to s.file
            is AppUpdateState.NeedsPermission -> s.release to s.file
            else -> return
        }
        if (!canInstallUpdate()) {
            _state.value = AppUpdateState.NeedsPermission(release, file)
            return
        }
        _state.value = AppUpdateState.Installing(release)
        val launched = launchSystemInstaller(file, onBeforeDesktopExit)
        _state.value = if (launched) {
            AppUpdateState.Ready(release, file)
        } else {
            AppUpdateState.Failed(release, UpdateFailureKind.INSTALL, "system installer unavailable")
        }
    }

    fun requestInstallPermission() {
        openInstallPermissionSettings()
    }

    fun onAppResumed() {
        val cur = _state.value
        if (cur is AppUpdateState.NeedsPermission && canInstallUpdate()) {
            _state.value = AppUpdateState.Ready(cur.release, cur.file)
        }
    }

    private suspend fun runDownload(release: UpdateRelease) {
        downloadMutex.withLock {
            val cur = _state.value
            if (cur is AppUpdateState.Ready && cur.release.tag == release.tag) return
            var lastAt = System.currentTimeMillis()
            var lastBytes = 0L
            var emaSpeed = 0L
            _state.value = AppUpdateState.Downloading(release, 0L, release.sizeBytes, 0L)
            try {
                val file = downloader.download(
                    DownloadTarget(
                        id = release.tag,
                        url = release.downloadUrl,
                        sizeBytes = release.sizeBytes,
                        sha256 = release.sha256,
                    ),
                ) { done, total ->
                    val now = System.currentTimeMillis()
                    val span = now - lastAt
                    if (span >= SPEED_WINDOW_MS) {
                        val instant = ((done - lastBytes).coerceAtLeast(0L) * 1000L) / span
                        emaSpeed = if (emaSpeed == 0L) instant else (emaSpeed * 7 + instant * 3) / 10
                        lastAt = now
                        lastBytes = done
                    }
                    _state.value = AppUpdateState.Downloading(release, done, total, emaSpeed)
                }

                _state.value = AppUpdateState.Verifying(release)
                when (val verdict = verifyDownloadedPackage(file)) {
                    PackageVerdict.Ok -> {
                        downloader.cleanExcept(release.tag)
                        _state.value = AppUpdateState.Ready(release, file)
                    }
                    is PackageVerdict.Rejected -> {
                        file.delete()
                        _state.value = AppUpdateState.Failed(release, UpdateFailureKind.VERIFY, verdict.reason)
                    }
                }
            } catch (e: CancellationException) {
                _state.value = AppUpdateState.Available(release)
                throw e
            } catch (e: UpdateIntegrityException) {
                _state.value = AppUpdateState.Failed(release, UpdateFailureKind.VERIFY, e.message)
            } catch (e: IOException) {
                _state.value = AppUpdateState.Failed(release, UpdateFailureKind.DOWNLOAD, e.message)
            }
        }
    }

    private const val STARTUP_MIN_INTERVAL_MS = 5 * 60 * 1000L
    private const val SPEED_WINDOW_MS = 500L
}
