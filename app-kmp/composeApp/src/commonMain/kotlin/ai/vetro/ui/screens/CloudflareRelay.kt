package ai.vetro.ui.screens

import ai.vetro.model.CloudflareStatus
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.components.SpringyOutlinedField
import ai.vetro.ui.components.VetroPrimaryButton
import ai.vetro.ui.components.VetroSecondaryButton
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Checkbox
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch

/**
 * Credentials typed on the start screen, before any host is running. The app deploys the relay with
 * them as soon as the host answers, then forgets them. Kept in memory only, never written to disk.
 */
object PendingCloudflare {
    var accountId by mutableStateOf("")
    var token by mutableStateOf("")
    val isSet: Boolean get() = accountId.isNotBlank() && token.isNotBlank()
    fun clear() { accountId = ""; token = "" }
}

/**
 * Connects the user's own Cloudflare account as a fallback path for photos and files. Cloudflare has no
 * third-party OAuth for Workers, so the user supplies an Account ID and an API token made from the
 * "Edit Cloudflare Workers" template; the host does the rest and keeps the generated relay secret itself.
 *
 * With [deploy] == null the sheet only collects the values (start screen: the host is not running yet).
 */
@Composable
internal fun CloudflareRelaySheet(
    en: Boolean,
    status: CloudflareStatus?,
    deploy: (suspend (accountId: String, token: String, remember: Boolean) -> String)?,
    remove: (suspend () -> Unit)?,
    onDone: (message: String) -> Unit,
    onDismiss: () -> Unit,
) {
    val colors = LocalVetroColors.current
    val uri = LocalUriHandler.current
    val scope = rememberCoroutineScope()
    var account by remember { mutableStateOf(PendingCloudflare.accountId.ifBlank { status?.accountId.orEmpty() }) }
    var token by remember { mutableStateOf(PendingCloudflare.token) }
    var keepToken by remember { mutableStateOf(true) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    // The host falls back to the token it keeps when the field is left empty.
    val stored = deploy != null && status?.hasApiToken == true

    CollectionSheet(if (en) "Cloudflare relay" else "Cloudflare relay", onDismiss) {
        val dismiss = LocalSheetDismiss.current
        Text(
            if (en) "Your own free relay: the phone reaches this PC through it from any network, end to end encrypted with a key " +
                "that only the pairing QR carries. Cloudflare only sees encrypted bytes. It also keeps photos and files for up to 10 minutes (100 MB each)."
            else "Ваш собственный бесплатный relay: через него телефон достаёт до этого ПК из любой сети. Трафик шифруется сквозным ключом, " +
                "который есть только в QR-коде сопряжения, Cloudflare видит лишь шифрованные байты. Также хранит фото и файлы до 10 минут (до 100 МБ на файл).",
            color = colors.textSecondary, fontSize = 13.sp, lineHeight = 19.sp,
        )
        if (status?.connected == true) {
            Text(
                (if (en) "Connected: " else "Подключено: ") + status.url,
                color = colors.onSuccess, fontSize = 13.sp, fontWeight = FontWeight.Medium,
            )
        }
        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(if (en) "1. Account ID" else "1. Account ID", color = colors.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
            Text(
                if (en) "dash.cloudflare.com → Workers & Pages → the ID in the right column. 32 characters."
                else "dash.cloudflare.com → Workers & Pages → ID в правой колонке. 32 символа.",
                color = colors.textMuted, fontSize = 12.sp, lineHeight = 17.sp,
            )
        }
        SpringyOutlinedField(
            value = account, onValueChange = { account = it.trim(); error = null }, singleLine = true,
            modifier = Modifier.fillMaxWidth(), placeholder = { Text("Account ID", fontSize = 13.sp, color = colors.textMuted) },
        )
        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(if (en) "2. API token" else "2. API-токен", color = colors.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
            Text(
                if (en) "My Profile → API Tokens → Create Token. On that page:\n" +
                    "• Policy: \"Edit Cloudflare Workers\", not \"Start from scratch\".\n" +
                    "• Name: anything, for example vetro-relay.\n" +
                    "• Resources: pick your own account.\n" +
                    "• Expiry: 7 days is enough if the token is not kept; take 1 year to update or delete the Worker from the app.\n" +
                    "• Client IP filtering: leave empty.\n" +
                    "Then continue to the summary, create the token and copy it: Cloudflare shows it only once."
                else "Профиль → API Tokens → Create Token. На этой странице:\n" +
                    "• Политика: «Редактировать Cloudflare Workers» (Edit Cloudflare Workers), а не «Начать с нуля».\n" +
                    "• Имя: любое, например vetro-relay.\n" +
                    "• Ресурсы: выберите свой аккаунт.\n" +
                    "• Срок действия: 7 дней хватит, если не хранить токен; возьмите 1 год, чтобы обновлять и удалять Worker из приложения.\n" +
                    "• Фильтрация IP-адресов: оставьте пустой.\n" +
                    "Затем «Перейти к сводке», создайте токен и скопируйте: Cloudflare показывает его один раз.",
                color = colors.textMuted, fontSize = 12.sp, lineHeight = 17.sp,
            )
        }
        SpringyOutlinedField(
            value = token, onValueChange = { token = it.trim(); error = null }, singleLine = true,
            visualTransformation = PasswordVisualTransformation(),
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
            modifier = Modifier.fillMaxWidth(), placeholder = {
                Text(if (!stored) "API token" else if (en) "Saved on this PC, leave empty" else "Сохранён на этом ПК, можно не вводить",
                    fontSize = 13.sp, color = colors.textMuted)
            },
        )
        if (deploy != null) {
            Row(
                Modifier.fillMaxWidth().clickable { keepToken = !keepToken },
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Checkbox(keepToken, { keepToken = it })
                Text(
                    if (en) "Keep the token in the host keychain (for update and removal)"
                    else "Хранить токен в хранилище хоста (для обновления и удаления)",
                    color = colors.textSecondary, fontSize = 12.sp, lineHeight = 17.sp, modifier = Modifier.padding(start = 4.dp),
                )
            }
        } else {
            Text(
                if (en) "The relay is deployed automatically right after the host starts. The token is not saved to disk."
                else "Relay развернётся автоматически сразу после запуска хоста. Токен не сохраняется на диск.",
                color = colors.textMuted, fontSize = 12.sp, lineHeight = 17.sp,
            )
        }
        error?.let { Text(it, color = colors.danger, fontSize = 12.sp, lineHeight = 17.sp) }

        VetroSecondaryButton(
            if (en) "Open Cloudflare dashboard" else "Открыть панель Cloudflare",
            { uri.openUri("https://dash.cloudflare.com/profile/api-tokens") },
            Modifier.fillMaxWidth(), height = 44.dp,
        )
        VetroPrimaryButton(
            text = when {
                busy -> if (en) "Deploying…" else "Разворачиваю…"
                deploy == null -> if (en) "Deploy after start" else "Развернуть после запуска"
                status?.connected == true -> if (en) "Redeploy" else "Обновить"
                else -> if (en) "Deploy" else "Развернуть"
            },
            enabled = !busy && account.length == 32 && (token.isNotBlank() || stored),
            height = 48.dp, modifier = Modifier.fillMaxWidth(),
            onClick = {
                if (deploy == null) {
                    PendingCloudflare.accountId = account; PendingCloudflare.token = token
                    onDone(if (en) "Cloudflare will be connected after the host starts" else "Cloudflare подключится после запуска хоста")
                    dismiss()
                } else {
                    busy = true; error = null
                    scope.launch {
                        runCatching { deploy(account, token, keepToken) }
                            .onSuccess { url ->
                                onDone((if (en) "Relay ready: " else "Relay готов: ") + url)
                                busy = false; dismiss()
                            }
                            .onFailure { busy = false; error = it.message }
                    }
                }
            },
        )
        if (remove != null && status?.connected == true) {
            VetroSecondaryButton(
                if (en) "Disconnect and delete the Worker" else "Отключить и удалить Worker",
                {
                    busy = true
                    scope.launch {
                        runCatching { remove() }
                            .onSuccess { onDone(if (en) "Cloudflare relay removed" else "Cloudflare relay удалён"); busy = false; dismiss() }
                            .onFailure { busy = false; error = it.message }
                    }
                },
                Modifier.fillMaxWidth(), height = 44.dp,
            )
        }
    }
}
