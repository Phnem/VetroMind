package ai.vetro.ui.components

import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.*
import ai.vetro.model.SpaceFile
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.screens.CollectionSheet
import ai.vetro.ui.screens.LocalSheetDismiss
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.*
import java.io.File

internal enum class FileKind(val title: String, val icon: ImageVector) {
    Site("Страница", Icons.Outlined.Language), Project("Веб-проект", Icons.Outlined.Language),
    Image("Изображение", Icons.Outlined.Image), Audio("Аудио", Icons.Outlined.GraphicEq), Video("Видео", Icons.Outlined.Movie),
    Table("Таблица", Icons.Outlined.TableChart), Code("Код", MindIcons.Code), Text("Текст", MindIcons.File), Document("Документ", Icons.Outlined.Description),
}

private val codeTypes = setOf("py", "rs", "kt", "kts", "java", "js", "mjs", "ts", "tsx", "jsx", "css", "c", "h", "cpp", "cs", "go", "rb", "php", "sh", "ps1", "bat", "sql", "json", "xml", "yaml", "yml", "toml", "swift", "lua", "gradle", "ini")

internal fun mimeFor(path: String): String = when (path.substringAfterLast('.', "").lowercase()) {
    "html", "htm" -> "text/html"; "png" -> "image/png"; "jpg", "jpeg" -> "image/jpeg"; "gif" -> "image/gif"; "webp" -> "image/webp"; "bmp" -> "image/bmp"
    "svg" -> "image/svg+xml"; "mp3" -> "audio/mpeg"; "wav" -> "audio/wav"; "ogg", "oga", "opus" -> "audio/ogg"; "m4a" -> "audio/mp4"; "flac" -> "audio/flac"
    "mp4", "m4v" -> "video/mp4"; "webm" -> "video/webm"; "mov" -> "video/quicktime"; "mkv" -> "video/x-matroska"; "pdf" -> "application/pdf"; "csv" -> "text/csv"
    "zip" -> "application/zip"; "docx" -> "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
    "xlsx" -> "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    "pptx" -> "application/vnd.openxmlformats-officedocument.presentationml.presentation"
    "md", "txt", "log" -> "text/plain"
    in codeTypes -> "text/plain"
    else -> "application/octet-stream"
}

internal fun kindOf(file: SpaceFile): FileKind {
    val ext = file.name.substringAfterLast('.', "").lowercase()
    val mime = mimeFor(file.path)
    return when {
        file.name == "package.json" -> FileKind.Project
        ext == "html" || ext == "htm" || ext == "svg" -> FileKind.Site
        mime.startsWith("image/") -> FileKind.Image
        mime.startsWith("audio/") -> FileKind.Audio
        mime.startsWith("video/") -> FileKind.Video
        ext == "csv" || ext == "xlsx" -> FileKind.Table
        ext in codeTypes -> FileKind.Code
        ext in setOf("md", "txt", "log") -> FileKind.Text
        else -> FileKind.Document
    }
}

private fun isText(file: SpaceFile) = file.size < 2_000_000 && (mimeFor(file.path).startsWith("text/") || file.name.endsWith(".svg"))

internal fun formatSize(bytes: Long): String = when {
    bytes < 1000 -> "$bytes Б"
    bytes < 1_000_000 -> formatValue(bytes / 1000.0) + " КБ"
    bytes < 1_000_000_000 -> formatValue(bytes / 1_000_000.0) + " МБ"
    else -> formatValue(bytes / 1e9) + " ГБ"
}

internal class FileMenuItem(val title: String, val icon: ImageVector, val act: () -> Unit)

/** Everything that can be done with a file of a chat. On the computer it is the real file; elsewhere a copy is fetched first. */
internal class FileActions(
    private val space: String, private val chat: ChatActions, private val scope: CoroutineScope, private val browse: (String) -> Unit,
) {
    val client: VetroHostClient? get() = chat.client
    val spaceId get() = space
    val notify get() = chat.notify
    var viewing by mutableStateOf<SpaceFile?>(null)
    /** A project that waits for the user to agree to its commands. */
    var launch by mutableStateOf<Pair<SpaceFile, VetroHostClient.LaunchPlan>?>(null)
    /** Digest of the commands the user agreed to; null when a project file is only being read. */
    var approved: String? = null
        private set
    var busy by mutableStateOf(false)
        private set

    private fun run(block: suspend (VetroHostClient) -> Unit) {
        val client = chat.client ?: return chat.notify("Нет связи с компьютером")
        if (busy) return
        busy = true
        scope.launch {
            try { block(client) }
            catch (e: CancellationException) { throw e }
            catch (e: Exception) { chat.notify(e.message ?: "Не получилось открыть файл") }
            finally { busy = false }
        }
    }

    suspend fun copy(file: SpaceFile): File = withContext(Dispatchers.IO) {
        val dir = File(sharedCache(), (space + "/" + file.path).hashCode().toUInt().toString(16)).apply { mkdirs() }
        File(dir, file.name).also { checkNotNull(chat.client) { "Нет связи с компьютером" }.saveSpaceFile(space, file.path, it) }
    }

    fun open(file: SpaceFile) {
        val kind = kindOf(file)
        when {
            kind == FileKind.Project -> run { launch = file to it.launchPlan(space, file.path) }
            kind == FileKind.Site -> show(file, null)
            chat.onPc -> run { it.openOnHost(space, file.path, "open") }
            kind == FileKind.Image || isText(file) || kind == FileKind.Audio || kind == FileKind.Video && videoSupported -> viewing = file
            else -> openWith(file, choose = false)
        }
    }

    /** The user agreed to the commands on the screen. */
    fun start(file: SpaceFile, plan: VetroHostClient.LaunchPlan) = show(file, plan.digest)

    private fun show(file: SpaceFile, digest: String?) {
        if (sitePagesSupported) { approved = digest; viewing = file }
        else run { client ->
            if (digest != null) chat.notify("Запускаю проект")
            val site = client.startSite(space, file.path, digest)
            if (chat.onPc) browse(site.url) else chat.notify("Страница открывается на самом компьютере: ${site.url}")
        }
    }

    fun closeViewer() { viewing = null; approved = null }

    fun reveal(file: SpaceFile) = run { it.openOnHost(space, file.path, "reveal") }

    fun openWith(file: SpaceFile, choose: Boolean = true) = run {
        if (chat.onPc) it.openOnHost(space, file.path, "with")
        else if (!openLocalFile(copy(file), mimeFor(file.path), choose)) chat.notify("Нет программы для такого файла")
    }

    fun download(file: SpaceFile) = run { exportFile(copy(file), file.name, mimeFor(file.path))?.let(chat.notify) }

    fun copyText(file: SpaceFile) = run { copyToClipboard(it.spaceText(space, file.path)); chat.notify("Текст скопирован") }

    fun share(file: SpaceFile) = run { shareFile(copy(file), mimeFor(file.path))?.let(chat.notify) }

    /** [reading]: the menu is opened from the reader itself. */
    fun menu(file: SpaceFile, reading: Boolean = false): List<FileMenuItem> = buildList {
        // On the computer "Открыть" starts the system's program for the file, so the built-in reader is offered here.
        if (chat.onPc && !reading && isText(file) && kindOf(file) != FileKind.Site) add(FileMenuItem("Читать здесь", Icons.Outlined.Visibility) { viewing = file })
        add(FileMenuItem("Скачать", MindIcons.Download) { download(file) })
        if (isText(file)) add(FileMenuItem("Копировать текст", MindIcons.Copy) { copyText(file) })
        if (kindOf(file) != FileKind.Project) add(FileMenuItem(shareTitle, Icons.Outlined.Share) { share(file) })
        if (kindOf(file) != FileKind.Project) add(FileMenuItem("Открыть с помощью", Icons.Outlined.OpenInNew) { openWith(file) })
        if (chat.onPc) add(FileMenuItem("Показать в Проводнике", Icons.Outlined.FolderOpen) { reveal(file) })
    }
}

@Composable
internal fun rememberFileActions(space: String): FileActions {
    val chat = LocalChatActions.current
    val scope = rememberCoroutineScope()
    val uri = LocalUriHandler.current
    val actions = remember(space, chat) { FileActions(space, chat, scope) { url -> runCatching { uri.openUri(url) }.onFailure { chat.notify("Браузер не открылся") } } }
    actions.viewing?.let { FileViewer(it, actions, actions::closeViewer) }
    actions.launch?.let { (file, plan) -> LaunchCard(plan, { actions.launch = null }) { actions.start(file, plan) } }
    return actions
}

/** The model wrote these commands, so nothing runs until the user has read them. */
@Composable
internal fun LaunchCard(plan: VetroHostClient.LaunchPlan, close: () -> Unit, start: () -> Unit) {
    CollectionSheet("Запустить проект?", close) {
        val c = LocalVetroColors.current
        val dismiss = LocalSheetDismiss.current
        Text("На компьютере выполнятся команды, которые написала модель:", color = c.textSecondary, fontSize = 15.sp)
        SelectionContainer {
            Text(plan.commands.joinToString("\n"), color = c.textPrimary, fontSize = 14.sp, lineHeight = 21.sp, fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace,
                modifier = Modifier.fillMaxWidth().background(c.inset, RoundedCornerShape(18.dp)).padding(16.dp))
        }
        Text("Они запустят и код из файлов проекта с правами вашей учётной записи. Запускайте, только если доверяете ему.", color = c.textSecondary, fontSize = 13.sp)
        Row(Modifier.fillMaxWidth(), horizontalArrangement = spacedBy(10.dp)) {
            VetroPrimaryButton("Запустить", { start(); dismiss() }, Modifier.weight(1f))
            VetroSecondaryButton("Отмена", dismiss, Modifier.weight(1f), height = 44.dp)
        }
    }
}

/** The same menu as behind the three dots, opened by a link in the text. */
@Composable
internal fun FileSheet(file: SpaceFile, actions: FileActions, close: () -> Unit) {
    val c = LocalVetroColors.current
    CollectionSheet(file.name, close, titleContent = { FileTitle(file) }) {
        val dismiss = LocalSheetDismiss.current
        Column(Modifier.fillMaxWidth().background(c.inset, RoundedCornerShape(22.dp)).padding(5.dp)) {
            (listOf(FileMenuItem("Открыть", Icons.Outlined.Visibility) { actions.open(file) }) + actions.menu(file)).forEach { item ->
                Row(Modifier.fillMaxWidth().vetroClickable(RoundedCornerShape(17.dp), hoverColor = c.fillHover, pressColor = c.fillPressed, pressedScale = .985f) { item.act(); dismiss() }
                    .heightIn(min = 50.dp).padding(horizontal = 14.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(13.dp)) {
                    Icon(item.icon, null, Modifier.size(19.dp), tint = c.textSecondary)
                    Text(item.title, color = c.textPrimary, fontSize = 15.sp)
                }
            }
        }
    }
}

@Composable
private fun FileTitle(file: SpaceFile) {
    val c = LocalVetroColors.current
    val kind = kindOf(file)
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(12.dp)) {
        Box(Modifier.size(42.dp).background(c.accentSoft, RoundedCornerShape(13.dp)), contentAlignment = Alignment.Center) { Icon(kind.icon, null, Modifier.size(20.dp), tint = c.accentText) }
        Column {
            Text(file.name, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
            Text(listOfNotNull(kind.title, file.size.takeIf { it > 0 }?.let(::formatSize), file.path.substringBeforeLast('/', "").ifBlank { null }).joinToString(" · "),
                color = c.textMuted, fontSize = 12.5.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

/** Results of a run: what it wrote, one tap from being read, saved or shown. */
@Composable
internal fun FilesCard(space: String, files: List<SpaceFile>) {
    val c = LocalVetroColors.current
    val actions = rememberFileActions(space)
    val sorted = remember(files) { files.sortedBy { val k = kindOf(it); if (k == FileKind.Site && it.name == "index.html") -1 else k.ordinal } }
    var all by remember { mutableStateOf(false) }
    val shown = if (all || sorted.size <= 5) sorted else sorted.take(4)
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(22.dp)).background(c.inset)) {
        sorted.firstOrNull { it.name.endsWith(".html") || kindOf(it) == FileKind.Image }?.let { top ->
            if (top.name.endsWith(".html")) SiteThumb(space, top.path) { actions.open(top) }
            else Picture(space, top, Modifier.fillMaxWidth().heightIn(max = 280.dp).vetroClickable(RoundedCornerShape(0.dp), pressedScale = .995f) { actions.open(top) }, ContentScale.Crop)
        }
        shown.forEach { file ->
            if (kindOf(file) == FileKind.Audio) SoundRow(file, actions) else FileRow(file, actions)
        }
        if (shown.size < sorted.size) Text("Показать ещё ${sorted.size - shown.size}", color = c.accentText, fontSize = 13.5.sp, fontWeight = FontWeight.Medium,
            modifier = Modifier.fillMaxWidth().vetroClickable(RoundedCornerShape(0.dp), hoverColor = c.fillHover, pressedScale = 1f) { all = true }.padding(16.dp))
    }
}

@Composable
private fun FileRow(file: SpaceFile, actions: FileActions) {
    Row(Modifier.fillMaxWidth().padding(start = 13.dp, end = 5.dp, top = 10.dp, bottom = 10.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.weight(1f).padding(end = 8.dp)) { FileTitle(file) }
        // The name of the file needs the width more than the button does.
        VetroSecondaryButton(if (kindOf(file) == FileKind.Project) "Запустить" else "Открыть", { actions.open(file) }, enabled = !actions.busy,
            height = if (isNext) 32.dp else 38.dp)
        FileMenu(file, actions)
    }
}

@Composable
private fun FileMenu(file: SpaceFile, actions: FileActions) {
    val c = LocalVetroColors.current
    var open by remember { mutableStateOf(false) }
    Box {
        VetroIconAction(Icons.Outlined.MoreVert, "Действия с файлом ${file.name}", { open = true }, size = 42.dp, shape = CircleShape, tint = c.textSecondary)
        VetroMenu(open, { open = false }) { actions.menu(file).forEach { VetroMenuItem(it) { open = false } } }
    }
}

// ---- Sound ----

@Composable
private fun SoundRow(file: SpaceFile, actions: FileActions) {
    val c = LocalVetroColors.current
    val scope = rememberCoroutineScope()
    var sound by remember(file) { mutableStateOf<Sound?>(null) }
    var loading by remember { mutableStateOf(false) }
    var at by remember { mutableIntStateOf(0) }
    var playing by remember { mutableStateOf(false) }
    DisposableEffect(file) { onDispose { sound?.close() } }
    LaunchedEffect(playing) { while (playing) { delay(200); sound?.let { at = it.positionMs; playing = it.playing } } }
    fun toggle() {
        val ready = sound
        if (ready != null) { if (ready.playing) ready.pause() else ready.play(); playing = ready.playing || !playing; return }
        if (loading) return
        loading = true
        scope.launch {
            val opened = runCatching { val copy = actions.copy(file); withContext(Dispatchers.IO) { openSound(copy) } }
            loading = false
            val next = opened.getOrNull()
            if (next == null) if (opened.isFailure) actions.notify("Не удалось загрузить запись") else actions.openWith(file, choose = false)
            else { sound = next; next.play(); playing = true }
        }
    }
    Row(Modifier.fillMaxWidth().padding(start = 13.dp, end = 5.dp, top = 10.dp, bottom = 10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(12.dp)) {
        VetroIconAction(if (playing) Icons.Outlined.Pause else Icons.Outlined.PlayArrow, if (playing) "Пауза" else "Слушать", ::toggle,
            Modifier.background(c.accentSoft, CircleShape), tint = c.accentText, size = 42.dp, iconSize = 22.dp, shape = CircleShape, enabled = !loading)
        Column(Modifier.weight(1f)) {
            val ready = sound
            Text(file.name, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
            if (ready == null) Text(if (loading) "Загружаю…" else "Аудио · ${formatSize(file.size)}", color = c.textMuted, fontSize = 12.5.sp)
            else {
                ReaderSlider(at.toFloat(), { ready.seek(it.toInt()); at = it.toInt() }, 0f..ready.durationMs.coerceAtLeast(1).toFloat(), label = "Позиция")
                Text("${clock(at)} / ${clock(ready.durationMs)}", color = c.textMuted, fontSize = 12.sp)
            }
        }
        FileMenu(file, actions)
    }
}

private fun clock(ms: Int) = "%d:%02d".format(ms / 60_000, ms / 1000 % 60)

// ---- Pictures and pages ----

private val pictures = object : LinkedHashMap<String, ImageBitmap>(16, .75f, true) {
    override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, ImageBitmap>) = size > 12
}

internal class Loaded(val picture: ImageBitmap?, val failed: Boolean)

@Composable
internal fun rememberPicture(key: String, load: suspend (VetroHostClient) -> ByteArray): Loaded {
    val client = LocalChatActions.current.client
    return produceState(Loaded(pictures[key], false), key, client) {
        if (value.picture != null) return@produceState
        val picture = client?.let { runCatching { withContext(Dispatchers.IO) { decodePicture(load(it)) } }.getOrNull() }
        if (picture != null) pictures[key] = picture
        value = Loaded(picture, picture == null)
    }.value
}

@Composable
private fun Picture(space: String, file: SpaceFile, modifier: Modifier, scale: ContentScale) {
    val got = rememberPicture("$space/${file.path}/${file.size}") { it.spaceBytes(space, file.path) }
    if (got.picture != null) Image(got.picture, file.name, modifier, contentScale = scale)
    else if (!got.failed) Box(modifier.height(150.dp), contentAlignment = Alignment.Center) { ThinkingIndicator("Загружаю изображение", 4) }
}

/** How the page looks, as drawn by the host's browser. A tap opens the live page. */
@Composable
private fun SiteThumb(space: String, path: String, open: () -> Unit) {
    val c = LocalVetroColors.current
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        // Ask for the page in about the proportions it will be seen in.
        val narrow = maxWidth < 480.dp
        val got = rememberPicture("shot/$space/$path/$narrow") { if (narrow) it.pageShot(space, path, 600, 480) else it.pageShot(space, path, 1200, 675) }
        val shape = Modifier.fillMaxWidth().aspectRatio(if (narrow) 1.25f else 1.78f)
        if (got.picture != null) Image(got.picture, "Предпросмотр страницы", shape.vetroClickable(RoundedCornerShape(0.dp), pressedScale = .995f, onClick = open), contentScale = ContentScale.Crop, alignment = Alignment.TopCenter)
        else if (!got.failed) Box(shape.background(c.codeBackground), contentAlignment = Alignment.Center) { ThinkingIndicator("Рисую предпросмотр", 5) }
    }
}

/** HTML from a code block, run in the sandbox. */
@Composable
internal fun HtmlPreview(html: String) {
    val c = LocalVetroColors.current
    val client = LocalChatActions.current.client
    val place by produceState<Result<VetroHostClient.SandboxSpace>?>(null, html, client) {
        value = runCatching { checkNotNull(client) { "Нет связи с компьютером" }.sandbox(html) }
    }
    val ready = place?.getOrNull()
    if (ready == null) Box(Modifier.fillMaxWidth().padding(16.dp)) {
        val problem = place?.exceptionOrNull()
        if (problem != null) Text(problem.message ?: "Предпросмотр недоступен", color = c.textSecondary, fontSize = 14.sp) else ThinkingIndicator("Открываю песочницу", 6)
    } else {
        val actions = rememberFileActions(ready.space)
        val file = remember(ready) { SpaceFile(ready.path, mime = "text/html") }
        Column {
            SiteThumb(ready.space, ready.path) { actions.open(file) }
            Row(Modifier.padding(10.dp)) { VetroSecondaryButton(if (sitePagesSupported) "На весь экран" else "Открыть в браузере", { actions.open(file) }, icon = Icons.Outlined.OpenInFull) }
        }
    }
}

// ---- Full-screen viewer ----

@Composable
private fun FileViewer(file: SpaceFile, actions: FileActions, close: () -> Unit) {
    val c = LocalVetroColors.current.reading()
    val kind = kindOf(file)
    val client = actions.client
    val page = kind == FileKind.Site || kind == FileKind.Project && actions.approved != null
    val readable = !page && kind !in setOf(FileKind.Image, FileKind.Audio, FileKind.Video)
    FullScreenDialog(c.canvas, c.isDark, close) { CompositionLocalProvider(LocalVetroColors provides c) {
        val text by produceState<Result<String>?>(null, file) { if (readable && client != null) value = runCatching { client.spaceText(actions.spaceId, file.path) } }
        val ready = text?.getOrNull()
        if (ready != null) TextReader(file, ready, actions, close)
        else Column(Modifier.fillMaxSize().background(c.canvas).windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Bottom + WindowInsetsSides.Horizontal))) {
            ReaderBar(file, actions, close)
            Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                when {
                    client == null -> Text("Нет связи с компьютером", color = c.textSecondary)
                    page -> {
                        val site by produceState<Result<VetroHostClient.SiteAddress>?>(null, file) { value = runCatching { client.startSite(actions.spaceId, file.path, actions.approved) } }
                        val ready = site?.getOrNull()
                        if (ready != null) SitePage(client, ready.remote, Modifier.fillMaxSize())
                        else Waiting(site?.exceptionOrNull(), if (kind == FileKind.Project) "Запускаю проект" else "Открываю страницу")
                    }
                    kind == FileKind.Image -> Picture(actions.spaceId, file, Modifier.fillMaxSize().padding(8.dp), ContentScale.Fit)
                    kind == FileKind.Audio -> Box(Modifier.padding(16.dp).background(c.inset, RoundedCornerShape(22.dp))) { SoundRow(file, actions) }
                    kind == FileKind.Video -> {
                        val copy by produceState<Result<File>?>(null, file) { value = runCatching { actions.copy(file) } }
                        val ready = copy?.getOrNull()
                        if (ready != null) VideoPlayer(ready, Modifier.fillMaxWidth()) else Waiting(copy?.exceptionOrNull(), "Загружаю видео")
                    }
                    else -> Waiting(text?.exceptionOrNull(), "Читаю файл")
                }
            }
        }
    } }
}

@Composable
private fun Waiting(problem: Throwable?, label: String) {
    if (problem == null) ThinkingIndicator(label, label.length)
    else Text(problem.message ?: "Не получилось открыть файл", color = LocalVetroColors.current.textSecondary, fontSize = 15.sp, textAlign = TextAlign.Center, modifier = Modifier.padding(24.dp))
}

/** A small reader for quoted fields; the first 500 rows are enough to look at. */
internal fun csv(text: String): TableBlock? {
    val first = text.lineSequence().firstOrNull().orEmpty()
    val mark = listOf(';', '\t', ',').maxByOrNull { m -> first.count { it == m } } ?: ','
    val rows = mutableListOf<List<String>>()
    var row = mutableListOf<String>()
    val cell = StringBuilder()
    var quoted = false
    var i = 0
    while (i <= text.length && rows.size <= 500) {
        val ch = text.getOrNull(i)
        when {
            quoted && ch == '"' && text.getOrNull(i + 1) == '"' -> { cell.append('"'); i++ }
            ch == '"' -> quoted = !quoted
            ch == null || !quoted && (ch == mark || ch == '\n') -> {
                row += cell.toString().trim(); cell.clear()
                if (ch != mark) { if (row.any { it.isNotEmpty() }) rows += row; row = mutableListOf() }
            }
            ch != '\r' -> cell.append(ch)
        }
        i++
    }
    val header = rows.firstOrNull()?.takeIf { it.size > 1 } ?: return null
    return TableBlock(header, rows.drop(1).map { r -> List(header.size) { r.getOrElse(it) { "" } } }, List(header.size) { Align.Start })
}
