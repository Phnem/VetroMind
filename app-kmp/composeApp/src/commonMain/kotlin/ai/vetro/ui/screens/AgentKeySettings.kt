package ai.vetro.ui.screens

import ai.vetro.ui.design.SideBySide
import ai.vetro.ui.design.orNext
import ai.vetro.ui.design.PaddingValues
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.spacedBy
import ai.vetro.copyToClipboard
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.components.*
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.motion.MotionOutlinedButton
import ai.vetro.ui.motion.MotionTextButton
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.layout.*
import ai.vetro.ui.design.LinearProgressIndicator
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/** The end of the key is enough to tell two keys apart without showing either. */
internal fun maskedKey(key: String) = key.take(4) + "••••••••" + key.takeLast(4)

internal fun agentKeyVariable(key: String) = "\$env:VETRO_API_KEY = \"$key\""

/** An `.mcp.json` entry. The key stays in the environment: this file is often committed. */
internal fun agentMcpConfig(mcp: String): String = """
{
  "mcpServers": {
    "vetro-mind": {
      "type": "http",
      "url": "$mcp",
      "headers": { "Authorization": "Bearer ${'$'}{VETRO_API_KEY}" }
    }
  }
}
""".trim()

internal fun agentMcpCommand(mcp: String) =
    "claude mcp add --transport http vetro-mind $mcp --header \"Authorization: Bearer \$env:VETRO_API_KEY\""

/**
 * What an agent has to be told to drive the harness. The key is named, never written in:
 * this text usually ends up in a prompt.
 */
internal fun agentInstructions(endpoint: String, mcp: String): String = """
You can drive the Vetro Mind agent harness.
MCP server (preferred, Streamable HTTP): $mcp
HTTP API: $endpoint
Send with every request: Authorization: Bearer <value of the VETRO_API_KEY environment variable>

Over MCP: start_task, task_status and answer_card do the work; api_reference lists every other request
and api_request makes it.

Over plain HTTP:
1. GET /api/v1/projects lists working folders, GET /api/v1/chats lists chats.
2. Models: GET /api/v1/models lists local ones (use "id"). GET /api/v1/providers lists cloud accounts;
   a cloud model is written "api:<account id>:<model id>". "auto" means the local model already running.
3. Start a task: POST /api/v1/agent/runs
   {"model":"<model>","text":"<task>","agent":true,"project_id":"<optional>","chat_id":"<optional, continues a chat>"}
   The answer holds "run_id" and "chat".
4. Follow it: GET /api/v1/agent/runs/{run_id}/events (server-sent events). The first event is a snapshot
   with "state": {"status","pending",...}. Later events: {"t":"text","d":"..."} and {"t":"state","state":{...}}.
5. When state.pending is a card, answer it: POST /api/v1/agent/runs/{run_id}/answer
   approval: {"request_id":"<pending.id>","decision":"approve","approved":true}
   refusal:  {"request_id":"<pending.id>","decision":"reject","comment":"why"}
   question: {"request_id":"<pending.id>","values":{"q1":"..."}} or {"request_id":"<pending.id>","skipped":true}
6. The task is over when state.status is done, error or cancelled. Read the reply with
   GET /api/v1/chats/{chat_id}/messages
7. Stop a task: DELETE /api/v1/agent/runs/{run_id}

Everything in the harness is open to you except saved keys and passwords, device pairing, protected-mode
codes and GPU rentals. Ask the person you work for before approving or doing anything that deletes,
overwrites, spends or sends data.
""".trim()

/** One MCP tool as the screen lists it: its name, what it does and what it takes (`*` marks the required). */
internal data class AgentTool(val name: String, val about: String, val takes: String)

/** The daemon writes the descriptions for the agent, in English; these are for the person. */
private val toolsInRussian = mapOf(
    "list_projects" to "Папки проектов",
    "list_chats" to "Список чатов",
    "read_chat" to "Последние сообщения чата",
    "list_models" to "Какими моделями можно решать задачи",
    "start_task" to "Дать харнессу задачу",
    "task_status" to "Дождаться ответа или вопроса по задаче",
    "list_tasks" to "Идущие задачи",
    "answer_card" to "Ответить на карточку: одобрить, отклонить, ответить на вопросы",
    "stop_task" to "Остановить задачу",
    "api_reference" to "Справочник всех запросов харнесса",
    "api_request" to "Любой запрос из справочника: настройки, модели, файлы и остальное",
)

internal fun agentTools(tools: JsonArray, en: Boolean): List<AgentTool> = tools.mapNotNull { entry ->
    val tool = entry as? JsonObject ?: return@mapNotNull null
    fun text(key: String) = (tool[key] as? JsonPrimitive)?.content
    val name = text("name") ?: return@mapNotNull null
    val schema = tool["inputSchema"] as? JsonObject
    val required = (schema?.get("required") as? JsonArray).orEmpty().mapNotNull { (it as? JsonPrimitive)?.content }
    val takes = (schema?.get("properties") as? JsonObject)?.keys.orEmpty()
        .joinToString { if (it in required) "$it*" else it }
    val about = toolsInRussian[name].takeUnless { en } ?: text("description").orEmpty()
    AgentTool(name, about, takes)
}

private val readable = Json { prettyPrint = true }

@Composable
internal fun AgentKeySettings(client: VetroHostClient, local: Boolean, onToast: (String) -> Unit) {
    val c = LocalVetroColors.current
    val en = vetroStrings().langCode == "en"
    if (!local) {
        VetroSurfaceCard(Modifier.fillMaxWidth(), contentPadding = PaddingValues(20.dp)) {
            Text(if (en) "The key is created and shown only on the PC: Settings → Integrations → Agents and API key."
                else "Ключ создаётся и показывается только на ПК: Настройки → Интеграции → Агенты и ключ API.",
                color = c.textSecondary, fontSize = 14.sp, lineHeight = 20.sp)
        }
        return
    }
    val scope = rememberCoroutineScope()
    var state by remember(client) { mutableStateOf<VetroHostClient.AgentKey?>(null) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var shown by remember(client) { mutableStateOf(false) }
    var listed by remember { mutableStateOf(false) }
    var confirm by remember { mutableStateOf<Boolean?>(null) }
    fun update(action: suspend () -> VetroHostClient.AgentKey) {
        if (busy) return
        busy = true
        error = null
        scope.launch {
            try {
                state = action()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                error = e.message ?: "API"
            } finally {
                busy = false
            }
        }
    }
    LaunchedEffect(client) { update(client::agentKey) }
    fun copy(value: String) {
        copyToClipboard(value)
        onToast(if (en) "Copied" else "Скопировано")
    }
    @Composable
    fun Address(label: String, value: String) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(label, color = c.textMuted, fontSize = 12.sp)
                Text(value, color = c.textPrimary, fontSize = 14.sp)
            }
            Orb(MindIcons.Copy, "${if (en) "Copy" else "Скопировать"}: $label") { copy(value) }
        }
    }

    Column(verticalArrangement = spacedBy(14.dp)) {
        VetroSurfaceCard(Modifier.fillMaxWidth(), contentPadding = PaddingValues(20.dp)) {
            Column(verticalArrangement = spacedBy(12.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(if (en) "API key for an agent" else "Ключ API для агента", Modifier.weight(1f),
                        fontSize = 19.sp, fontWeight = FontWeight.SemiBold, color = c.textPrimary)
                    state?.let {
                        Text(if (it.enabled) (if (en) "Active" else "Включён") else (if (en) "Off" else "Выключен"),
                            color = if (it.enabled) c.accentText else c.textSecondary, fontSize = 13.sp)
                    }
                }
                Text(if (en) "Another agent (Claude Code, Codex, your own script) gets the whole harness: tasks and their cards, chats, projects, files, models, settings. Closed to it: saved keys and passwords, device pairing, protected-mode codes and GPU rentals."
                    else "Другой агент (Claude Code, Codex, свой скрипт) получает весь харнесс: задачи и их карточки, чаты, проекты, файлы, модели, настройки. Закрыты ему: сохранённые ключи и пароли, сопряжение устройств, коды защищённого режима и аренда GPU.",
                    color = c.textSecondary, fontSize = 14.sp, lineHeight = 20.sp)
                Text(if (en) "The agent confirms its own actions and can run commands on this PC, so a command of its own can get around those limits. Give the key only to what you trust."
                    else "Агент сам подтверждает свои действия и может выполнять команды на этом ПК, а командой эти запреты можно обойти. Давайте ключ только тому, кому доверяете.",
                    color = c.danger.orNext { ink }, fontSize = 13.sp, lineHeight = 19.sp)
                if (busy) LinearProgressIndicator(Modifier.fillMaxWidth())
                error?.let {
                    Text(it, color = c.danger.orNext { ink }, fontSize = 13.sp)
                    MotionTextButton({ update(client::agentKey) }) { Text(if (en) "Retry" else "Повторить") }
                }
                state?.let { config ->
                    if (!config.enabled) {
                        VetroPrimaryButton(if (en) "Create key" else "Создать ключ", { update(client::issueAgentKey) },
                            Modifier.fillMaxWidth(), MindIcons.Add, enabled = !busy)
                        return@let
                    }
                    val key = config.key
                    if (key != null) {
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(8.dp)) {
                            Text(if (shown) key else maskedKey(key), Modifier.weight(1f), color = c.textPrimary,
                                fontSize = 13.sp, fontFamily = FontFamily.Monospace)
                            MotionTextButton({ shown = !shown }) {
                                Text(if (shown) (if (en) "Hide" else "Скрыть") else (if (en) "Show" else "Показать"))
                            }
                            Orb(MindIcons.Copy, if (en) "Copy key" else "Скопировать ключ") { copy(key) }
                        }
                        VetroPrimaryButton(if (en) "Copy instructions for the agent" else "Инструкция для агента",
                            { copy(agentInstructions(config.endpoint, config.mcp)) }, Modifier.fillMaxWidth(), MindIcons.Copy)
                        VetroSecondaryButton(if (en) "Copy PowerShell line with the key" else "Строка PowerShell с ключом",
                            { copy(agentKeyVariable(key)) }, Modifier.fillMaxWidth(), height = 44.dp)
                    } else {
                        Text(if (en) "The system vault no longer holds this key. Replace it to see a new one."
                            else "Системное хранилище не отдаёт этот ключ. Замените его, чтобы увидеть новый.",
                            color = c.textSecondary, fontSize = 13.sp)
                    }
                    VetroSwitchRow(
                        title = if (en) "From other computers" else "С других компьютеров",
                        subtitle = when {
                            !config.network -> if (en) "Off: the key works only on this PC" else "Выключено: ключ действует только на этом ПК"
                            config.lan.isNotEmpty() -> (if (en) "On this network: " else "В этой сети: ") + config.lan.joinToString() +
                                if (en) ". Not encrypted." else ". Без шифрования."
                            else -> if (en) "Also turn on LAN access in “Host and memory”"
                                else "Включите ещё «Доступ по LAN» в «Хост и память»"
                        },
                        checked = config.network,
                        onCheckedChange = { on -> update { client.reachAgentKey(on) } },
                    )
                    Text(if (en) "Programs on this PC are accepted without a key too, so the limits bind whoever comes with the key."
                        else "Программы на этом ПК хост принимает и без ключа, поэтому запреты действуют на тех, кто пришёл с ключом.",
                        color = c.textMuted, fontSize = 12.sp, lineHeight = 17.sp)
                    SideBySide(Arrangement.SpaceBetween, Modifier.fillMaxWidth()) {
                        MotionOutlinedButton({ confirm = false }, enabled = !busy) { Text(if (en) "Replace key" else "Заменить ключ") }
                        MotionTextButton({ confirm = true }, enabled = !busy) { Text(if (en) "Revoke" else "Отозвать", color = c.danger.orNext { ink }) }
                    }
                }
            }
        }
        state?.takeIf { it.mcp.isNotEmpty() }?.let { config ->
            val tools = remember(config.tools, en) { agentTools(config.tools, en) }
            VetroSurfaceCard(Modifier.fillMaxWidth(), contentPadding = PaddingValues(20.dp)) {
                Column(verticalArrangement = spacedBy(12.dp)) {
                    Text(if (en) "MCP server" else "MCP-сервер", fontSize = 19.sp, fontWeight = FontWeight.SemiBold,
                        color = c.textPrimary)
                    Text(if (en) "An agent that speaks MCP needs only this address and the key: the tools and the description of every request come from the server."
                        else "Агенту с поддержкой MCP хватит этого адреса и ключа: инструменты и описание каждого запроса сервер отдаёт сам.",
                        color = c.textSecondary, fontSize = 14.sp, lineHeight = 20.sp)
                    Address(if (en) "MCP address" else "Адрес MCP", config.mcp)
                    Address(if (en) "HTTP API address" else "Адрес HTTP API", config.endpoint)
                    VetroSecondaryButton(if (en) "Copy the Claude Code command" else "Команда для Claude Code",
                        { copy(agentMcpCommand(config.mcp)) }, Modifier.fillMaxWidth(), MindIcons.Copy, height = 44.dp)
                    VetroSecondaryButton(if (en) "Copy .mcp.json" else "Настройка .mcp.json",
                        { copy(agentMcpConfig(config.mcp)) }, Modifier.fillMaxWidth(), MindIcons.Copy, height = 44.dp)
                    Text(if (en) "Both read the key from VETRO_API_KEY: set it first with the PowerShell line above."
                        else "Обе берут ключ из VETRO_API_KEY: сначала задайте его строкой PowerShell выше.",
                        color = c.textMuted, fontSize = 12.sp, lineHeight = 17.sp)
                    MotionTextButton({ listed = !listed }) {
                        Text((if (listed) (if (en) "Hide tools" else "Скрыть инструменты")
                            else (if (en) "Tools" else "Инструменты")) + " (${tools.size})")
                    }
                    if (listed) {
                        tools.forEach { tool ->
                            Column {
                                Text(tool.name, color = c.textPrimary, fontSize = 13.sp, fontFamily = FontFamily.Monospace)
                                Text(tool.about, color = c.textSecondary, fontSize = 13.sp, lineHeight = 18.sp)
                                if (tool.takes.isNotEmpty()) Text(tool.takes, color = c.textMuted, fontSize = 12.sp,
                                    fontFamily = FontFamily.Monospace)
                            }
                        }
                        VetroSecondaryButton(if (en) "Copy the tool schema (JSON)" else "Скопировать схему (JSON)",
                            { copy(readable.encodeToString(JsonArray.serializer(), config.tools)) }, Modifier.fillMaxWidth(),
                            MindIcons.Copy, height = 44.dp)
                    }
                }
            }
        }
    }
    confirm?.let { remove ->
        val title = if (remove) (if (en) "Revoke key" else "Отозвать ключ") else (if (en) "Replace key" else "Заменить ключ")
        CollectionSheet(title, { confirm = null }) {
            Text(if (en) "The current key stops working at once. Tasks already started keep running."
                else "Нынешний ключ сразу перестанет действовать. Уже запущенные задачи продолжат работу.", color = c.textPrimary)
            VetroPrimaryButton(title, {
                confirm = null
                shown = false
                update(if (remove) client::revokeAgentKey else client::issueAgentKey)
            }, Modifier.fillMaxWidth())
        }
    }
}
