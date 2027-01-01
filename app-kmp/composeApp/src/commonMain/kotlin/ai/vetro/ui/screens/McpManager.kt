package ai.vetro.ui.screens

import ai.vetro.ui.design.SideBySide
import ai.vetro.ui.design.NextSwitch
import ai.vetro.ui.design.cardFill
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.orNext
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.selection.toggleable
import androidx.compose.ui.semantics.Role
import ai.vetro.ui.design.LinearProgressIndicator
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.model.*
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.components.*
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.motion.MotionTextButton
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch

internal fun slashCommands(
    prefix: String,
    en: Boolean,
    mcp: Boolean,
    idle: Boolean,
    miniApps: List<PublishedMiniAppSummary> = emptyList(),
): List<Pair<String,String>> =
    buildList {
        if (mcp) add("/mcp" to (if (en) "Servers" else "Серверы"))
        add("/history" to (if (en) "History" else "История"))
        add("/context" to (if (en) "Context" else "Контекст"))
        if (idle) {
            add("/model" to (if (en) "Model" else "Модель"))
            add("/agent" to (if (en) "Toggle agent" else "Переключить агента"))
            miniApps.filter { it.enabled }.forEach { app ->
                add("/${app.slashCommand}" to app.name)
            }
        }
    }.filter { prefix.startsWith("/") && it.first.startsWith(prefix) }

/** What the two forms make; null while something is missing or wrong. */
internal fun serverForm(name: String, http: Boolean, address: String, args: String, env: String = ""): McpServerRecord? {
    val value = address.trim()
    if (name.isBlank() || value.isBlank() || value.any { it.isISOControl() }) return null
    if (http) {
        if (mcpUrl(value) == null) return null
        return McpServerRecord(name = name.trim(), transport = "http", url = value)
    }
    val argv = args.lines().filter { it.isNotBlank() }
    if (argv.any { '\u0000' in it }) return null
    return McpServerRecord(name = name.trim(), command = value, args = argv, env = envLines(env) ?: return null)
}

/** What a server is started with or reached at, with the stored secrets shown as dots. */
private fun address(server: McpServerRecord): String =
    (if (server.transport == "http") server.url.orEmpty() else (listOf(server.command) + server.args).joinToString(" "))
        .replace(Regex("""\{\{secret:\d+\}\}"""), "••••")

private fun hasSecrets(server: McpServerRecord) = server.env.isNotEmpty() || server.headers.isNotEmpty() ||
    server.url?.contains("{{secret:") == true || server.args.any { "{{secret:" in it }

private enum class McpLevel { List, Add, Local }

@Composable
internal fun McpManager(client: VetroHostClient, local: Boolean, enabled: Boolean, en: Boolean,
                        enable: suspend () -> Unit, close: () -> Unit) {
    val colors = LocalVetroColors.current
    val uri = androidx.compose.ui.platform.LocalUriHandler.current
    val scope = rememberCoroutineScope()
    var servers by remember { mutableStateOf(emptyList<McpServerRecord>()) }
    var statuses by remember { mutableStateOf(emptyMap<String, McpServerStatus>()) }
    var presets by remember { mutableStateOf(emptyList<McpPreset>()) }
    var discovered by remember { mutableStateOf(emptyMap<String, List<McpDiscoveredTool>>()) }
    var checking by remember { mutableStateOf(emptySet<String>()) }
    var opened by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var removing by remember { mutableStateOf<String?>(null) }
    var calling by remember { mutableStateOf<Pair<String, String>?>(null) }
    var called by remember { mutableStateOf<String?>(null) }
    var level by remember { mutableStateOf(McpLevel.List) }
    // The simple form: one field for an address or a block from the documentation.
    var source by remember { mutableStateOf("") }
    var token by remember { mutableStateOf("") }
    var name by remember { mutableStateOf("") }
    // The local process form.
    var command by remember { mutableStateOf("") }
    var args by remember { mutableStateOf("") }
    var env by remember { mutableStateOf("") }

    fun clearForms() { source = ""; token = ""; name = ""; command = ""; args = ""; env = "" }

    fun perform(action: suspend () -> Unit) {
        if (busy) return
        busy = true
        error = null
        scope.launch {
            try { action() }
            catch (e: CancellationException) { throw e }
            catch (e: Exception) { error = e.message ?: "MCP" }
            finally { busy = false }
        }
    }
    // A host from before server statuses answers 404: the cards then go by their switches alone.
    suspend fun refreshStatuses() {
        statuses = runCatching { client.listMcpStatus() }.getOrNull()?.associateBy { it.id } ?: statuses
    }
    // Asking a server for its tools is what tells whether it works; it may start the program on the PC.
    suspend fun check(id: String) {
        if (!local || !enabled || id in checking) return
        checking = checking + id
        try {
            runCatching { client.discoverMcpTools(id) }
                .onSuccess { discovered = discovered + (id to it) }
                .onFailure { if (it is CancellationException) throw it; discovered = discovered - id }
            refreshStatuses()
        } finally { checking = checking - id }
    }
    fun add(drafts: List<McpServerRecord>) = perform {
        val saved = drafts.map { draft -> client.saveMcpServer(draft).also { servers = listOf(it) + servers } }
        clearForms()
        level = McpLevel.List
        refreshStatuses()
        saved.filter { it.enabled }.forEach { scope.launch { check(it.id) } }
    }

    LaunchedEffect(client, enabled) {
        try {
            servers = client.listMcpServers()
            presets = client.listMcpPresets()
        } catch (e: CancellationException) { throw e }
        catch (e: Exception) { error = e.message ?: "MCP" }
        refreshStatuses()
        coroutineScope {
            servers.filter { it.enabled && statuses[it.id]?.state != "active" }.forEach { launch { check(it.id) } }
        }
    }

    CollectionSheet(if (en) "MCP servers" else "Серверы MCP", close, titleContent = {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(if (en) "MCP servers" else "Серверы MCP", style = MaterialTheme.typography.headlineSmall,
                color = colors.textPrimary, modifier = Modifier.weight(1f))
            if (local) VetroIconAction(MindIcons.Add, if (en) "Add a server" else "Добавить сервер",
                { clearForms(); error = null; level = McpLevel.Add },
                Modifier.padding(end = 8.dp).background(colors.accentSoft, CircleShape),
                size = 44.dp, iconSize = 21.dp, tint = colors.accentText, shape = CircleShape)
        }
    }) {
        ai.vetro.PageBack(level != McpLevel.List) { level = if (level == McpLevel.Local) McpLevel.Add else McpLevel.List }
        if (busy) LinearProgressIndicator(Modifier.fillMaxWidth(), color = colors.accentText)
        error?.let { Text(it, color = colors.onDanger, fontSize = 13.sp) }
        if (!local) {
            Text(if (en) "Servers are added and switched on the host PC." else "Добавляют и переключают серверы на ПК-хосте.",
                color = colors.textMuted, fontSize = 14.sp)
        } else if (!enabled) {
            VetroPrimaryButton(if (en) "Enable MCP for the agent" else "Включить MCP для агента",
                { perform { enable() } }, enabled = !busy)
        }
        SheetLevels(level, depth = { it.ordinal }) { shown ->
            @Composable fun back(title: String, to: McpLevel) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(10.dp)) {
                    VetroIconAction(MindIcons.Left, if (en) "Back" else "Назад", { level = to },
                        Modifier.background(colors.card.orNext { idle }, CircleShape), size = 40.dp, shape = CircleShape)
                    Text(title, color = colors.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
                }
            }
            @Composable fun note(text: String) = Text(text, fontSize = 13.sp, lineHeight = 18.sp, color = colors.textMuted)
            val sealed = if (en) "Keys (env, headers, keys in the address) are encrypted on the PC and are not shown again."
                else "Ключи (env, заголовки, ключи в адресе) шифруются на ПК и повторно не показываются."
            when (shown) {
                McpLevel.List -> {
                    if (!busy && servers.isEmpty()) Text(if (en) "No servers yet" else "Серверов пока нет", color = colors.textMuted)
                    servers.forEach { server ->
                        val status = statuses[server.id]
                        val tools = discovered[server.id]
                        val state = when {
                            !server.enabled -> "stopped"
                            server.id in checking -> "checking"
                            else -> status?.state ?: if (tools != null) "active" else "stopped"
                        }
                        val expanded = opened == server.id
                        Column(Modifier.fillMaxWidth().cardFill(RoundedCornerShape(22.dp), colors.card).padding(16.dp),
                            verticalArrangement = spacedBy(10.dp)) {
                            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(10.dp)) {
                                Column(Modifier.weight(1f), verticalArrangement = spacedBy(6.dp)) {
                                    Text(server.name, color = colors.textPrimary, fontWeight = FontWeight.SemiBold,
                                        maxLines = 1, overflow = TextOverflow.Ellipsis)
                                    StatusPill(state, en)
                                }
                                val flip: (Boolean) -> Unit = { on ->
                                    perform {
                                        val saved = client.saveMcpServer(server.copy(enabled = on))
                                        servers = servers.map { if (it.id == server.id) saved else it }
                                        discovered = discovered - server.id
                                        refreshStatuses()
                                        if (on) scope.launch { check(saved.id) }
                                    }
                                }
                                if (isNext) {
                                    val touch = remember { MutableInteractionSource() }
                                    NextSwitch(server.enabled, Modifier.toggleable(server.enabled, touch, null, local && !busy, Role.Switch, flip), local && !busy, touch)
                                } else Switch(
                                    checked = server.enabled, enabled = local && !busy,
                                    onCheckedChange = flip,
                                    colors = SwitchDefaults.colors(
                                        checkedThumbColor = Color.White, checkedTrackColor = colors.switchTrackOn,
                                        uncheckedThumbColor = Color.White, uncheckedTrackColor = colors.switchTrackOff,
                                        uncheckedBorderColor = Color.Transparent,
                                        // A phone cannot flip it, but must still show which way it stands.
                                        disabledCheckedThumbColor = Color.White.copy(.8f),
                                        disabledCheckedTrackColor = colors.switchTrackOn.copy(.55f),
                                        disabledUncheckedThumbColor = Color.White.copy(.6f),
                                        disabledUncheckedTrackColor = colors.switchTrackOff.copy(.55f),
                                        disabledUncheckedBorderColor = Color.Transparent,
                                    ),
                                )
                            }
                            Text((if (server.transport == "http") "URL · " else "stdio · ") + address(server),
                                color = colors.textMuted, fontSize = 12.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
                            FlowRow(horizontalArrangement = spacedBy(6.dp), verticalArrangement = spacedBy(6.dp)) {
                                val count = status?.tools ?: tools?.size
                                if (server.enabled && count != null) ModelPill((if (en) "Tools " else "Инструменты ") + count, accent = !isNext)
                                status?.tokens?.takeIf { server.enabled }?.let {
                                    ModelPill("≈ " + (if (it >= 1000) "${it / 1000}.${it % 1000 / 100}K" else "$it") + (if (en) " tokens" else " токенов"))
                                }
                                if (hasSecrets(server)) ModelPill(if (en) "Encrypted keys" else "Ключи зашифрованы")
                            }
                            if (state == "error") status?.error?.let {
                                Text(it, color = colors.onDanger, fontSize = 12.sp, maxLines = 4, overflow = TextOverflow.Ellipsis)
                            }
                            if (server.id == "freefall") note(
                                if (en) "Desktop control · Dependencies download on first use. Without the Freefall app tasks run in dry-run mode."
                                else "Управление ПК · Зависимости загрузятся при первом запуске. Без приложения Freefall задачи выполняются в режиме симуляции.")
                            if (local && server.name == "Freefall") MotionTextButton(onClick = {
                                runCatching { uri.openUri("https://github.com/walidboulanouar/freefall/releases/tag/v0.3.0") }
                                    .onFailure { error = it.message }
                            }) { Text(if (en) "Get Freefall for desktop" else "Скачать Freefall для ПК") }
                            if (local) {
                                if (removing == server.id) {
                                    Text(if (en) "Remove this server and its keys?" else "Удалить сервер и его ключи?", color = colors.textPrimary)
                                    SideBySide(spacedBy(6.dp)) {
                                        VetroSecondaryButton(if (en) "Remove" else "Удалить", { perform {
                                            client.deleteMcpServer(server.id)
                                            servers = servers.filterNot { it.id == server.id }
                                            removing = null
                                        } }, enabled = !busy)
                                        VetroSecondaryButton(if (en) "Cancel" else "Отмена", { removing = null }, enabled = !busy)
                                    }
                                } else SideBySide(spacedBy(6.dp)) {
                                    VetroSecondaryButton(
                                        if (expanded) (if (en) "Hide tools" else "Скрыть инструменты") else (if (en) "Tools" else "Инструменты"),
                                        {
                                            opened = if (expanded) null else server.id
                                            called = null; calling = null
                                            if (!expanded && tools == null) scope.launch { check(server.id) }
                                        }, enabled = server.enabled && enabled)
                                    VetroSecondaryButton(if (en) "Remove" else "Удалить", { removing = server.id }, enabled = !busy)
                                }
                                if (expanded && server.enabled) tools?.forEach { tool ->
                                    val confirm = calling == server.id to tool.name
                                    Row(verticalAlignment = Alignment.CenterVertically) {
                                        Text(tool.name + if (tool.dangerous) (if (en) " · confirmation" else " · подтверждение") else "",
                                            Modifier.weight(1f), fontSize = 13.sp, color = colors.textPrimary)
                                        MotionTextButton(onClick = {
                                            // A tool that changes something takes a second tap.
                                            if (tool.dangerous && !confirm) calling = server.id to tool.name
                                            else {
                                                calling = null
                                                perform {
                                                    val done = client.callMcpTool(server.id, tool.name, confirmedByUser = tool.dangerous)
                                                    called = tool.name + " · " + done.durationMs + (if (en) " ms" else " мс")
                                                }
                                            }
                                        }) {
                                            Text(if (confirm) (if (en) "Confirm" else "Подтвердить") else if (en) "Call" else "Вызвать",
                                                fontSize = 12.sp, color = if (confirm) colors.onWarning else colors.accentText)
                                        }
                                    }
                                }
                                if (expanded) called?.let { Text(it, color = colors.onSuccess, fontSize = 12.sp) }
                            }
                        }
                    }
                }

                McpLevel.Add -> {
                    back(if (en) "New server" else "Новый сервер", McpLevel.List)
                    SpringyOutlinedField(source, { source = it; error = null }, Modifier.fillMaxWidth(), enabled = !busy,
                        label = { Text(if (en) "URL or JSON from the docs" else "URL или JSON из документации") }, maxLines = 10)
                    val json = looksLikeMcpJson(source)
                    val parsed = if (json) runCatching { parseMcpConfig(source, en) } else null
                    val url = if (json) null else mcpUrl(source)
                    if (json) {
                        parsed?.onSuccess { list -> note((if (en) "Will add: " else "Будет добавлено: ") + list.joinToString { it.name }) }
                            ?.onFailure { Text(it.message.orEmpty(), color = colors.onDanger, fontSize = 13.sp) }
                    } else {
                        note(if (en) "Streamable HTTP or SSE address, or an mcpServers block as for Claude Desktop and Cursor."
                            else "Адрес Streamable HTTP или SSE либо блок mcpServers, как для Claude Desktop и Cursor.")
                        SpringyOutlinedField(name, { name = it }, Modifier.fillMaxWidth(), enabled = !busy, singleLine = true,
                            label = { Text(if (en) "Name" else "Название") },
                            placeholder = { Text(url?.let(::mcpNameFor).orEmpty()) })
                        SpringyOutlinedField(token, { token = it }, Modifier.fillMaxWidth(), enabled = !busy, singleLine = true,
                            visualTransformation = PasswordVisualTransformation(),
                            label = { Text(if (en) "Access key, if needed" else "Ключ доступа, если нужен") })
                    }
                    note(sealed)
                    val drafts: List<McpServerRecord>? = if (json) parsed?.getOrNull() else url?.let {
                        val key = token.trim()
                        serverForm(name.ifBlank { mcpNameFor(it) }, true, source, "")?.let { draft ->
                            listOf(if (key.isEmpty()) draft else draft.copy(
                                headers = mapOf("Authorization" to if (key.startsWith("Bearer ")) key else "Bearer $key")))
                        }
                    }
                    VetroPrimaryButton(if (en) "Add" else "Добавить", { drafts?.let(::add) }, Modifier.fillMaxWidth(),
                        enabled = !busy && drafts != null)
                    VetroSecondaryButton(if (en) "Advanced: local process" else "Расширенный режим: локальный процесс",
                        { error = null; level = McpLevel.Local }, Modifier.fillMaxWidth(), enabled = !busy)
                    val offered = presets.filterNot { it.id == "preset-freefall" && servers.any { s -> s.name == "Freefall" } }
                    if (offered.isNotEmpty()) {
                        Text(if (en) "Catalog" else "Каталог", color = colors.textPrimary, fontWeight = FontWeight.SemiBold)
                        Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = spacedBy(6.dp)) {
                            offered.forEach { preset ->
                                VetroSecondaryButton(preset.name, {
                                    name = preset.name
                                    if (preset.transport == "http") source = preset.command
                                    else {
                                        command = preset.command
                                        args = preset.args.joinToString("\n")
                                        level = McpLevel.Local
                                    }
                                }, enabled = !busy)
                            }
                        }
                    }
                }

                McpLevel.Local -> {
                    back(if (en) "Local process" else "Локальный процесс", McpLevel.Add)
                    SpringyOutlinedField(name, { name = it }, Modifier.fillMaxWidth(), enabled = !busy, singleLine = true,
                        label = { Text(if (en) "Name" else "Название") })
                    SpringyOutlinedField(command, { command = it }, Modifier.fillMaxWidth(), enabled = !busy, singleLine = true,
                        label = { Text(if (en) "Command" else "Команда") })
                    SpringyOutlinedField(args, { args = it }, Modifier.fillMaxWidth(), enabled = !busy, maxLines = 6,
                        label = { Text(if (en) "Arguments, one per line" else "Аргументы, каждый с новой строки") })
                    SpringyOutlinedField(env, { env = it }, Modifier.fillMaxWidth(), enabled = !busy, maxLines = 6,
                        label = { Text(if (en) "Variables, NAME=value per line" else "Переменные, ИМЯ=значение по строкам") })
                    note((if (en) "Only add programs you trust: checking the server starts it on this PC. "
                        else "Добавляйте только доверенные программы: проверка сервера запускает его на этом ПК. ") + sealed)
                    val draft = serverForm(name, false, command, args, env)
                    VetroPrimaryButton(if (en) "Add" else "Добавить", { draft?.let { add(listOf(it)) } }, Modifier.fillMaxWidth(),
                        enabled = !busy && draft != null)
                }
            }
        }
    }
}

/** Green for a working server, yellow for a stopped one, red for one that fails. */
@Composable
private fun StatusPill(state: String, en: Boolean) {
    val c = LocalVetroColors.current
    val (surface, ink, label) = when (state) {
        "active" -> Triple(c.successSurface, c.onSuccess, if (en) "Active" else "Активен")
        "error" -> Triple(c.dangerSurface, c.onDanger, if (en) "Error" else "Ошибка")
        "checking" -> Triple(c.inset, c.textSecondary, if (en) "Checking…" else "Проверяю…")
        else -> Triple(c.warningSurface, c.onWarning, if (en) "Stopped" else "Остановлен")
    }
    Row(Modifier.clip(CircleShape).background(surface).padding(horizontal = 10.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(6.dp)) {
        Box(Modifier.size(7.dp).background(ink, CircleShape))
        Text(label, color = ink, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
    }
}
