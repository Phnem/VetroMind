package ai.vetro.ui.screens

import ai.vetro.ui.design.SideBySide
import ai.vetro.ui.design.orNext
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.spacedBy
import ai.vetro.copyToClipboard
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.components.*
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.motion.MotionOutlinedButton
import ai.vetro.ui.motion.MotionTextButton
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.animation.animateContentSize
import androidx.compose.foundation.layout.*
import ai.vetro.ui.design.LinearProgressIndicator
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

// The client expands the environment variable. Never interpolate credentials into this command.
internal fun claudeMcpCommand(endpoint: String) =
    "claude mcp add --transport http --scope local vetro $endpoint --header 'Authorization: Bearer \$" + "{VETRO_MCP_KEY}'"

@Composable
internal fun LocalMcpSettings(client: VetroHostClient, onToast: (String) -> Unit) {
    val c = LocalVetroColors.current
    val en = vetroStrings().langCode == "en"
    val scope = rememberCoroutineScope()
    var state by remember(client) { mutableStateOf<VetroHostClient.LocalMcp?>(null) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var revoke by remember { mutableStateOf<Boolean?>(null) }
    var issued by remember { mutableStateOf<String?>(null) }
    fun update(action: suspend () -> VetroHostClient.LocalMcp) {
        if (busy) return
        busy = true
        error = null
        scope.launch {
            try {
                val result = action()
                state = result.copy(key = null)
                issued = result.key
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                error = e.message ?: "MCP"
            } finally {
                busy = false
            }
        }
    }
    LaunchedEffect(client) { update(client::localMcp) }
    fun copy(value: String) {
        copyToClipboard(value)
        onToast(if (en) "Copied" else "Скопировано")
    }
    VetroSurfaceCard(Modifier.fillMaxWidth().animateContentSize()) {
        Column(verticalArrangement = spacedBy(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(if (en) "Local MCP" else "Локальный MCP", Modifier.weight(1f),
                    fontSize = 19.sp, fontWeight = FontWeight.SemiBold, color = c.textPrimary)
                state?.let {
                    Text(if (it.enabled) (if (en) "Active" else "Включён") else (if (en) "Off" else "Выключен"),
                        color = if (it.enabled) c.accentText else c.textSecondary, fontSize = 13.sp)
                }
            }
            Text(if (en) "Claude Code and other clients on this computer can download models, configure generation and retrieve results. Jobs use your disk and GPU."
                else "Claude Code и другие клиенты на этом ПК смогут скачивать модели, настраивать генерацию и получать результаты. Задания используют диск и ресурсы ПК.",
                color = c.textSecondary, fontSize = 14.sp)
            if (busy) LinearProgressIndicator(Modifier.fillMaxWidth())
            error?.let {
                Text(it, color = c.danger.orNext { ink })
                MotionTextButton({ update(client::localMcp) }) { Text(if (en) "Retry" else "Повторить") }
            }
            state?.let { config ->
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(config.endpoint, Modifier.weight(1f), color = c.textPrimary)
                    Orb(MindIcons.Copy, if (en) "Copy URL" else "Скопировать адрес") { copy(config.endpoint) }
                }
                if (config.enabled) {
                    Text(if (en) "Set VETRO_MCP_KEY in your terminal. Run the command in the project directory and restart Claude Code in that terminal."
                        else "Задайте переменную VETRO_MCP_KEY в терминале. Выполните команду в папке проекта и перезапустите Claude Code в том же терминале.",
                        color = c.textSecondary, fontSize = 13.sp)
                    VetroPrimaryButton(if (en) "Copy Claude Code command" else "Команда для Claude Code",
                        { copy(claudeMcpCommand(config.endpoint)) }, Modifier.fillMaxWidth(), MindIcons.Copy, lead = false)
                    SideBySide(Arrangement.SpaceBetween, Modifier.fillMaxWidth()) {
                        MotionOutlinedButton({ revoke = false }, enabled = !busy) { Text(if (en) "Rotate key" else "Заменить ключ") }
                        MotionTextButton({ revoke = true }, enabled = !busy) { Text(if (en) "Revoke" else "Отозвать", color = c.danger.orNext { ink }) }
                    }
                } else {
                    VetroPrimaryButton(if (en) "Create key" else "Создать ключ", {
                        update(client::issueMcpKey)
                    }, Modifier.fillMaxWidth(), MindIcons.Add, enabled = !busy, lead = false)
                }
            }
        }
    }
    revoke?.let { remove ->
        val title = if (remove) (if (en) "Revoke key" else "Отозвать ключ") else (if (en) "Rotate key" else "Заменить ключ")
        CollectionSheet(title, { revoke = null }) {
            Text(if (en) "Clients will lose access. MCP jobs and downloads will stop. Save original images first."
                else "Клиенты потеряют доступ, загрузки и задания MCP остановятся. Сначала сохраните нужные изображения.", color = c.textPrimary)
            VetroPrimaryButton(title, {
                revoke = null
                if (remove) update(client::revokeMcpKey) else update(client::issueMcpKey)
            }, Modifier.fillMaxWidth())
        }
    }
    issued?.let { key ->
        CollectionSheet(if (en) "MCP key" else "Ключ MCP", { issued = null }) {
            Text(if (en) "Copy the key now. You cannot view it after closing this window. Save it as VETRO_MCP_KEY. Never paste it into a prompt."
                else "Скопируйте ключ сейчас. После закрытия окна получить его повторно нельзя. Сохраните его в VETRO_MCP_KEY. Не вставляйте ключ в чат.", color = c.textPrimary)
            VetroPrimaryButton(if (en) "Copy key" else "Скопировать ключ", { copy(key) }, Modifier.fillMaxWidth(), MindIcons.Copy)
            MotionTextButton({ issued = null }) { Text(if (en) "Done" else "Готово") }
        }
    }
}
