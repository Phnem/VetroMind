package ai.vetro

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update

internal enum class ToolKind(val label: String, val hint: String) {
    Search("Веб-поиск","SearXNG отправит запрос в Brave и DuckDuckGo. Если они недоступны, поиск продолжится в Википедии. Сервисы увидят IP и запрос, без истории чата."),
    Index("Поиск в файле","Только выбранный текстовый файл. Индекс создаётся в памяти, без сети."),
    Browser("Browser Use","Два размера окна, 360 и 1440 px. Разрешены GET к указанному сайту, без входа, форм и сторонних ресурсов. Клики выполняются при каждом размере."),
    Python("Python","Контейнер без сети. 1 CPU, 256 МБ, 20 секунд. Файл читается из input, результаты из out/."),
    Bash("Bash","Контейнер без сети. 1 CPU, 256 МБ, 20 секунд. Файл читается из input, результаты из out/.")
}

@Serializable
internal data class ToolCall(val kind: ToolKind, val text: String, val clicks: List<String> = emptyList()) {
    fun validate(expected: ToolKind) {
        require(kind==expected) { "Инструмент нельзя менять" }
        val limit = when(kind) {
            ToolKind.Search, ToolKind.Index -> 500
            ToolKind.Browser -> 2000
            else -> 32000
        }
        require(text.isNotBlank() && text.length<=limit && '\u0000' !in text) { "Введите от 1 до $limit символов" }
        require(clicks.size<=3 && clicks.all { it.isNotBlank() && it.length<=180 } &&
            (kind==ToolKind.Browser || clicks.isEmpty())) { "Допустимо до трёх CSS-селекторов только для браузера" }
        if(kind==ToolKind.Browser) require(Regex("""https?://[^\s@\\]+""").matches(text)) { "Нужен полный адрес страницы с https:// или http://" }
    }
}

internal data class ToolInput(val name:String, val bytes:ByteArray)
@Serializable
internal data class ToolResult(val text:String, val error:String="", val exit:Int=0, val files:Map<String,String> = emptyMap()) {
    fun summary(kind: ToolKind) = buildString {
        append(kind.label)
        if (kind==ToolKind.Python || kind==ToolKind.Bash) append(" · код выхода $exit")
        if (text.isNotBlank()) append("\n\n"+text)
        if (error.isNotBlank()) append("\n\nstderr\n"+error)
    }
}
internal data class ToolEvent(val id: String, val kind: ToolKind, val started:Long, val duration:Long, val status:String)
internal val recentTools=MutableStateFlow<List<ToolEvent>>(emptyList())

// Ephemeral metadata only. Do not record the input, URL, file name, output or exception text.
internal suspend fun runLogged(call:ToolCall, file:ToolInput?, progress:(String)->Unit):ToolResult {
    val start=System.currentTimeMillis()
    val id=kotlin.random.Random.nextInt().toUInt().toString(16).padStart(8,'0')
    var status="Ошибка"
    try {
        val result=executeTool(call,file,progress)
        status=if(result.exit==0)"Готово" else "Код ${result.exit}"
        return result
    } catch(e:TimeoutCancellationException) {
        status="Лимит времени"; throw e
    } catch(e:CancellationException) {
        status="Отменено"; throw e
    } finally {
        val event=ToolEvent(id,call.kind,start,(System.currentTimeMillis()-start).coerceAtLeast(0),status)
        recentTools.update { listOf(event)+it.take(19) }
    }
}

internal expect suspend fun executeTool(call:ToolCall, file:ToolInput?, progress:(String)->Unit):ToolResult
internal expect fun pickToolInput():ToolInput?
internal expect fun shotPreview(encoded:String): androidx.compose.ui.graphics.ImageBitmap?
internal expect fun exportResult(name:String, encoded:String):Boolean

// Each repair stays within the chosen tool. This prepares a draft only.
internal suspend fun planTool(kind: ToolKind, goal:String, progress:(String)->Unit,
    generate:suspend (String)->String):ToolCall = withTimeout(60_000) {
    require(goal.isNotBlank())
    val schema = """{"kind":"${kind.name}","text":"string","clicks":[]}"""
    val rules = when(kind) {
        ToolKind.Browser -> "text is the exact requested URL. clicks contains up to 3 CSS selectors for safe view-only clicks. No forms."
        ToolKind.Search, ToolKind.Index -> "text is a short search query, at most 500 characters. Do not include private context."
        else -> "text is executable ${kind.label} code in Linux, offline, working directory /tmp, optional input file input, save outputs in out/."
    }
    var repair=""
    val seen=mutableSetOf<String>()
    repeat(3) { attempt ->
        progress(if(attempt==0) "Модель готовит вызов" else "Исправление $attempt из 2 · $repair")
        val raw=generate("Return only JSON $schema. $rules\nTask: "+goal.take(6000)+"\n"+repair)
            .trim().removePrefix("```json").removePrefix("```").removeSuffix("```").trim()
        require(seen.add(raw)) { "Модель повторила ошибочный вызов" }
        try {
            return@withTimeout Json.decodeFromString<ToolCall>(raw).also { it.validate(kind) }
        } catch (e:IllegalArgumentException) {
            repair = if (e is kotlinx.serialization.SerializationException) "Нужен объект JSON по схеме $schema" else e.message.orEmpty()
        }
    }
    error("Не удалось исправить аргументы. Введите их вручную.")
}
