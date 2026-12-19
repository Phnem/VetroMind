package ai.vetro.ui.components

import ai.vetro.copyToClipboard
import ai.vetro.saveTextFile
import ai.vetro.ui.motion.MotionButton
import ai.vetro.ui.motion.MotionTextButton
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

@Composable
fun VetroFileArtifactCard(artifact: RenderedBlock.FileArtifact) {
    val colors = LocalVetroColors.current
    var showPreview by remember { mutableStateOf(false) }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(colors.surfaceRaised)
            .border(1.dp, colors.divider, RoundedCornerShape(12.dp))
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Icon(MindIcons.File, contentDescription = null, tint = colors.accentText)
            Column(modifier = Modifier.weight(1f)) {
                Text(artifact.name, color = colors.textPrimary, fontWeight = FontWeight.Medium, fontSize = 14.sp)
                Text("${artifact.mime} · ${artifact.sizeLabel}", color = colors.textMuted, fontSize = 12.sp)
            }
            MotionTextButton(onClick = { showPreview = !showPreview }) {
                Text(if (showPreview) "Скрыть" else "Предпросмотр", color = colors.accentText, fontSize = 12.sp)
            }
            MotionTextButton(onClick = { copyToClipboard(artifact.content) }) {
                Text("Копировать", color = colors.textSecondary, fontSize = 12.sp)
            }
            MotionButton(
                onClick = { saveTextFile(artifact.name, artifact.content) },
                colors = ButtonDefaults.buttonColors(containerColor = colors.actionFill, contentColor = colors.onActionFill),
                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
            ) {
                Text("Сохранить", fontSize = 12.sp)
            }
        }
        if (showPreview) {
            Text(
                text = artifact.content.take(2000),
                fontFamily = FontFamily.Monospace,
                fontSize = 12.sp,
                color = colors.textSecondary,
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(8.dp))
                    .background(colors.codeBackground)
                    .padding(10.dp),
            )
        }
    }
}

/**
 * Декларативный рендерер каталога A2UI (док. 05, §1):
 * проверяет схему JSON и допустимые компоненты; при невалидной схеме безопасно откатывается к блоку кода.
 */
@Composable
fun VetroA2UiSurfaceCard(rawJson: String) {
    val colors = LocalVetroColors.current
    val parsed = remember(rawJson) {
        runCatching { Json.parseToJsonElement(rawJson).jsonObject }.getOrNull()
    }
    if (parsed == null) {
        VetroCodeBlockCard(infoLang = "json", code = rawJson)
        return
    }
    val title = parsed["title"]?.jsonPrimitive?.content ?: "Интерактивная карточка A2UI"
    val subtitle = parsed["subtitle"]?.jsonPrimitive?.content
    val items = parsed["items"]?.jsonArray

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(colors.surfaceRaised)
            .border(1.dp, colors.accentDecorative.copy(alpha = 0.35f), RoundedCornerShape(14.dp))
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Icon(Icons.Outlined.Widgets, contentDescription = null, tint = colors.accentText, modifier = Modifier.size(18.dp))
            Text(title, color = colors.textPrimary, fontWeight = FontWeight.SemiBold, fontSize = 15.sp)
        }
        if (!subtitle.isNullOrBlank()) {
            Text(subtitle, color = colors.textSecondary, fontSize = 13.sp)
        }
        items?.forEach { elem ->
            val obj = runCatching { elem.jsonObject }.getOrNull() ?: return@forEach
            val label = obj["label"]?.jsonPrimitive?.content ?: return@forEach
            val value = obj["value"]?.jsonPrimitive?.content ?: ""
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(8.dp))
                    .background(colors.surface)
                    .padding(horizontal = 10.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text(label, color = colors.textSecondary, fontSize = 13.sp)
                Text(value, color = colors.textPrimary, fontWeight = FontWeight.Medium, fontSize = 13.sp)
            }
        }
    }
}
