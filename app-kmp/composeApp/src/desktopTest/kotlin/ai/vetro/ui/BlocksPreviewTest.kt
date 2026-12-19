package ai.vetro.ui

import ai.vetro.model.*
import ai.vetro.ui.glass.rememberVetroBackdrop
import ai.vetro.ui.i18n.LocalStrings
import ai.vetro.ui.i18n.RuStrings
import ai.vetro.ui.screens.ChatScreen
import ai.vetro.ui.theme.VetroAtmosphericCanvas
import ai.vetro.ui.theme.VetroTheme
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.unit.Density
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import java.io.File
import kotlin.test.Test
import kotlin.test.assertTrue

/** Every message block in a real chat, on a phone and on a computer, in both themes. */
class BlocksPreviewTest {
    private val report = """
```vetro-steps
{"steps":[{"id":1,"kind":"read","title":"notes.csv","status":"ok","ms":420},{"id":2,"kind":"write","title":"index.html","status":"ok","ms":900,"diff":"+<h1>Отчёт</h1>\n+<p>Готово</p>"},{"id":3,"kind":"command","title":"python build.py","status":"fail","ms":2100,"detail":"exit 1"}],"ms":74000,"tokens":812,"tps":14.2}
```
## Продажи за квартал
Собрал данные из [notes.csv](file:notes.csv), **рост 18 %**. Подробнее в `index.html`.

| Движок | Скорость | Эксперты в RAM | Память |
|---|---:|:-:|---|
| PolyStrata | 14,2 ток/с | ✓ | 7,4 ГБ |
| llama.cpp | 6,1 ток/с | ✗ | 7,9 ГБ |

```chart
{"type":"line","title":"Продажи","unit":"шт","labels":["Янв","Фев","Мар","Апр"],"series":[{"name":"2025","values":[12,19,15,24]},{"name":"2026","values":[14,17,22,31]}]}
```

- [x] Собрать данные
- [ ] Проверить итоги
""".trim()
    private val second = """
```chart
{"type":"bar","title":"Заявки","labels":["Сайт","Почта","Звонки"],"series":[{"name":"Май","values":[42,18,9]}]}
```
```chart
{"type":"pie","title":"Доли каналов","unit":"%","labels":["Сайт","Почта","Звонки","Прочее"],"series":[{"name":"Доля","values":[52,24,16,8]}]}
```
```timeline
Март | Прототип | done
Апрель | Закрытый тест с первыми пользователями | now
Май | Релиз | next
```
```kotlin
@Composable
fun Hello(name: String) {
    // Приветствие
    val text = "Привет, ${'$'}name"
    Text(text, fontSize = 14.sp)
}
```
```vetro-error
{"message":"Движок закрылся: не хватило видеопамяти"}
```
```vetro-files
{"chat":"c1","files":[{"path":"index.html","size":4210,"mime":"text/html"},{"path":"notes.csv","size":912,"mime":"text/csv"}]}
```
```suggest
Добавь тёмную тему
Сравни с прошлым годом
```
""".trim()

    private fun card(text: String) = Json.parseToJsonElement(text).jsonObject

    @OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)
    @Test
    fun previewBlocks() {
        val steps = listOf(AgentStep(1, "read", "notes.csv", "", "ok", 400), AgentStep(2, "search", "итого", "", "ok", 200), AgentStep(3, "delete", "old.txt", "", "run"))
        val approval = card("""{"id":"a","type":"approval","kind":"delete","title":"Удалить old.txt","detail":"Файл исчезнет из папки чата","path":"old.txt"}""")
        val ask = card("""{"id":"b","type":"ask","title":"Уточню детали","questions":[{"id":"q1","label":"Для кого сайт?","kind":"single","options":["Клиенты","Команда"]},{"id":"q2","label":"Какие разделы нужны?","kind":"multiple","options":["О нас","Цены","Контакты"]},{"id":"q3","label":"Сколько страниц?","kind":"slider","min":1,"max":10,"step":1,"unit":"стр."},{"id":"q4","label":"Пожелания","kind":"text"}]}""")
        val run = AgentRun(id = "r", chatId = "c1", agent = true, status = "waiting", steps = steps, usage = AgentUsage(32768, 9100, 220, 14.2))
        val cases = listOf("report" to null, "blocks" to null, "approval" to run.copy(pending = approval), "ask" to run.copy(pending = ask), "thinking" to run.copy(status = "thinking", steps = steps.take(2)))
        for ((name, live) in cases) for (phone in listOf(true, false)) {
            val messages = listOf(ChatMessageRecord(id = "u", chatId = "c1", role = "user", content = "Собери отчёт")) +
                if (live == null) listOf(ChatMessageRecord(id = "m", chatId = "c1", role = "assistant", content = if (name == "report") report else second)) else emptyList()
            val scene = ImageComposeScene(width = if (phone) 780 else 1180, height = if (phone) 3000 else 1700, density = Density(if (phone) 2f else 1f)) {
                CompositionLocalProvider(LocalStrings provides RuStrings) {
                    VetroTheme(darkTheme = phone) {
                        VetroAtmosphericCanvas {
                            val backdrop = rememberVetroBackdrop()
                            val client = remember { ai.vetro.net.VetroHostClient() }
                            DisposableEffect(client) { onDispose { client.close() } }
                            ChatScreen(
                                client = client, voiceEnabled = false, enableVoice = {}, notify = {}, speed = live?.usage?.tps, effort = 0, onEffort = {}, onEditChat = { _, _, _ -> },
                                toolsEnabled = true, onPlanTool = null, onSaveTool = {}, chats = emptyList(), selectedChatId = "c1", messages = messages,
                                streamingReply = "", isStreaming = false, onStopGeneration = null, runningModels = emptyList(), selectedModelId = null, onSelectModel = {},
                                onCreateChat = {}, onSelectChat = {}, onDeleteChat = {}, onSendMessage = { _, _, _, _ -> }, onInsertRendererDemo = {},
                                backdrop = backdrop, compactMode = phone, run = live, runThink = if (name == "thinking") "Сначала проверю, какие файлы есть." else "", agentMode = true,
                            )
                        }
                    }
                }
            }
            try {
                for (ms in listOf(0L, 16L, 400L, 1500L, 3000L)) scene.render(ms * 1_000_000L).use { image ->
                    if (ms == 3000L) image.encodeToData()!!.use { data ->
                        assertTrue(data.bytes.isNotEmpty())
                        File("build/reports/blocks-$name-${if (phone) "phone" else "pc"}.png").apply { parentFile.mkdirs(); writeBytes(data.bytes) }
                    }
                }
            } finally { scene.close() }
        }
    }
}
