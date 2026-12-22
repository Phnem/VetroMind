package ai.vetro.ui.screens

import ai.vetro.model.*
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.components.*
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.motion.MotionTextButton
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import java.net.URI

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

internal fun serverForm(name: String, http: Boolean, address: String, args: String): McpServerRecord? {
    val value = address.trim()
    if (name.isBlank() || value.isBlank() || value.any { it.isISOControl() }) return null
    if (http) {
        val uri = runCatching { URI(value) }.getOrNull() ?: return null
        if (uri.scheme !in listOf("http","https") || uri.host == null || uri.userInfo != null || uri.fragment != null) return null
        return McpServerRecord(name = name.trim(), transport = "http", url = value)
    }
    val argv = args.lines().filter { it.isNotBlank() }
    if (argv.any { '\u0000' in it }) return null
    return McpServerRecord(name = name.trim(), command = value, args = argv)
}

@Composable
internal fun McpManager(client: VetroHostClient, local: Boolean, enabled: Boolean, en: Boolean,
                        enable: suspend () -> Unit, close: () -> Unit) {
    val colors = LocalVetroColors.current
    val uri = androidx.compose.ui.platform.LocalUriHandler.current
    val scope = rememberCoroutineScope()
    var servers by remember { mutableStateOf(emptyList<McpServerRecord>()) }
    var presets by remember { mutableStateOf(emptyList<McpPreset>()) }
    var discovered by remember { mutableStateOf(emptyMap<String, List<McpDiscoveredTool>>()) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var removing by remember { mutableStateOf<String?>(null) }
    var adding by remember { mutableStateOf(false) }
    var http by remember { mutableStateOf(false) }
    var name by remember { mutableStateOf("") }
    var address by remember { mutableStateOf("") }
    var args by remember { mutableStateOf("") }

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
    fun reload() = perform {
        servers = client.listMcpServers()
        presets = client.listMcpPresets()
    }
    LaunchedEffect(client) { reload() }

    CollectionSheet(if (en) "MCP servers" else "Серверы MCP", close) {
        if (busy) LinearProgressIndicator(Modifier.fillMaxWidth(), color = colors.accentText)
        error?.let { Text(it, color = colors.textPrimary); VetroSecondaryButton(if (en) "Refresh" else "Обновить", ::reload) }
        if (!local) {
            Text(if (en) "Manage servers on the host PC." else "Добавление и проверка серверов доступны на ПК-хосте.",
                color = colors.textMuted, fontSize = 14.sp)
        } else if (!enabled) {
            VetroPrimaryButton(if (en) "Enable MCP for the agent" else "Включить MCP для агента",
                { perform { enable() } }, enabled = !busy)
        }
        if (local) {
            Text(if (en) "Catalog" else "Каталог", color = colors.textPrimary, fontWeight = FontWeight.SemiBold)
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                VetroPrimaryButton(if (en) "+ Custom" else "+ Свой сервер", {
                    adding = true; http = false; name = ""; address = ""; args = ""
                }, enabled = !busy, height = 38.dp)
                presets.filterNot { it.id == "preset-freefall" && servers.any { srv -> srv.name == "Freefall" } }.forEach { p ->
                    VetroSecondaryButton(p.name, {
                        adding = true
                        name = p.name
                        http = p.transport == "http"
                        address = p.command
                        args = p.args.joinToString("\n")
                    }, enabled = !busy)
                }
            }
            if (adding) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    listOf(false, true).forEach { web ->
                        val title = if (web) "HTTP" else "stdio"
                        if (web == http) VetroPrimaryButton(title, {}, height = 38.dp)
                        else VetroSecondaryButton(title, { http = web; address = ""; args = "" }, enabled = !busy)
                    }
                }
                SpringyOutlinedField(name, { name = it }, Modifier.fillMaxWidth(), enabled = !busy,
                    label = { Text(if (en) "Name" else "Название") }, singleLine = true)
                SpringyOutlinedField(address, { address = it }, Modifier.fillMaxWidth(), enabled = !busy,
                    label = { Text(if (http) "URL" else if (en) "Executable" else "Путь или команда") }, singleLine = true)
                if (!http) SpringyOutlinedField(args, { args = it }, Modifier.fillMaxWidth(), enabled = !busy,
                    label = { Text(if (en) "One argument per line" else "Каждый аргумент с новой строки") }, maxLines = 5)
                Text(if (en) "Only add trusted servers. Checking tools may launch a program on this PC. Do not enter secrets."
                    else "Добавляйте только доверенные серверы. Проверка инструментов может запустить программу на ПК. Не вводите пароли и ключи.",
                    fontSize = 13.sp, color = colors.textMuted)
                val draft = serverForm(name, http, address, args)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    VetroPrimaryButton(if (en) "Save" else "Сохранить", {
                        if (draft != null) perform {
                            val saved = client.saveMcpServer(draft)
                            servers = listOf(saved) + servers
                            adding = false
                            name = ""; address = ""; args = ""
                        }
                    }, enabled = !busy && draft != null)
                    VetroSecondaryButton(if (en) "Cancel" else "Отмена", { adding = false }, enabled = !busy)
                }
            }
        }
        if (!busy && servers.isEmpty()) Text(if (en) "No servers yet" else "Серверов пока нет", color = colors.textMuted)
        servers.forEach { server ->
            Column(Modifier.fillMaxWidth().background(colors.card, RoundedCornerShape(22.dp)).padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(server.name, color = colors.textPrimary, fontWeight = FontWeight.SemiBold)
                if (server.id == "freefall") Text(
                    if (en) "Desktop control · Dependencies download on first use. Without the Freefall app tasks run in dry-run mode."
                    else "Управление ПК · Зависимости загрузятся при первом запуске. Без приложения Freefall задачи выполняются в режиме симуляции.",
                    fontSize = 13.sp, color = colors.textMuted)
                if (local && server.name == "Freefall") {
                    MotionTextButton(onClick = {
                        runCatching { uri.openUri("https://github.com/walidboulanouar/freefall/releases/tag/v0.3.0") }
                            .onFailure { error = it.message }
                    }) { Text(if (en) "Get Freefall for desktop" else "Скачать Freefall для ПК") }
                }
                Text(server.transport + " · " + when {
                    server.enabled -> if (en) "Enabled" else "Включён"
                    else -> if (en) "Disabled" else "Выключен"
                }, color = colors.textMuted, fontSize = 13.sp)
                if (local) {
                    if (removing == server.id) {
                        Text(if (en) "Remove this server?" else "Удалить сервер?", color = colors.textPrimary)
                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            VetroSecondaryButton(if (en) "Remove" else "Удалить", { perform {
                                client.deleteMcpServer(server.id)
                                servers = servers - server
                                removing = null
                            } }, enabled = !busy)
                            VetroSecondaryButton(if (en) "Cancel" else "Отмена", { removing = null }, enabled = !busy)
                        }
                    } else Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        VetroSecondaryButton(if (en) "Check tools" else "Проверить", { perform {
                            discovered = discovered - server.id
                            discovered = discovered + (server.id to client.discoverMcpTools(server.id))
                        } }, enabled = !busy && server.enabled)
                        VetroSecondaryButton(if (server.enabled) (if (en) "Disable" else "Отключить")
                            else (if (en) "Enable" else "Включить"), { perform {
                                val saved = client.saveMcpServer(server.copy(enabled = !server.enabled))
                                servers = servers.map { if (it.id == server.id) saved else it }
                                discovered = discovered - server.id
                            } }, enabled = !busy)
                        VetroSecondaryButton(if (en) "Remove" else "Удалить", { removing = server.id }, enabled = !busy)
                    }
                    discovered[server.id]?.let { tools ->
                        Text((if (en) "Tools · " else "Инструменты · ") + tools.size, color = colors.accentText)
                        tools.forEach { t -> Text(t.name + if (t.dangerous) (if (en) " · confirmation" else " · подтверждение") else "",
                            fontSize = 13.sp, color = colors.textPrimary) }
                    }
                }
            }
        }
    }
}
