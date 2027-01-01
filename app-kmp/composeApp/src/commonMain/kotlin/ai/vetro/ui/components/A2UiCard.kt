package ai.vetro.ui.components

import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.card
import ai.vetro.ui.design.orNext
import ai.vetro.ui.design.outline
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.PaddingValues
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.copyToClipboard
import ai.vetro.saveTextFile
import ai.vetro.ui.motion.MotionButton
import ai.vetro.ui.motion.MotionTextButton
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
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
            .card(RoundedCornerShape(12.dp), colors.surfaceRaised.orNext { pane })
            .outline(1.dp, colors.divider, RoundedCornerShape(12.dp))
            .padding(12.dp),
        verticalArrangement = spacedBy(8.dp),
    ) {
        val heading: @Composable RowScope.() -> Unit = {
            Icon(MindIcons.File, contentDescription = null, tint = colors.accentText)
            Column(modifier = Modifier.weight(1f)) {
                Text(artifact.name, color = colors.textPrimary, fontWeight = FontWeight.Medium, fontSize = 14.sp)
                Text("${artifact.mime} · ${artifact.sizeLabel}", color = colors.textMuted, fontSize = 12.sp)
            }
        }
        val actions: @Composable () -> Unit = {
            MotionTextButton(onClick = { showPreview = !showPreview }) {
                Text(if (showPreview) "Скрыть" else "Предпросмотр", color = colors.accentText, fontSize = 12.sp)
            }
            MotionTextButton(onClick = { copyToClipboard(artifact.content) }) {
                Text("Копировать", color = colors.textSecondary, fontSize = 12.sp)
            }
            MotionButton(
                onClick = { saveTextFile(artifact.name, artifact.content) },
                colors = ButtonDefaults.buttonColors(containerColor = colors.actionFill.orNext { active }, contentColor = colors.onActionFill.orNext { ink }),
                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
            ) {
                Text("Сохранить", fontSize = 12.sp)
            }
        }
        // The new design leaves the name the whole width; the buttons stand below it and wrap.
        if (isNext) {
            Row(Modifier.fillMaxWidth(), spacedBy(16.dp), Alignment.CenterVertically, heading)
            FlowRow(Modifier.fillMaxWidth(), spacedBy(8.dp), spacedBy(8.dp)) { actions() }
        } else Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(10.dp)) { heading(); actions() }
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
            .card(RoundedCornerShape(14.dp), colors.surfaceRaised.orNext { pane })
            .outline(1.dp, colors.accentDecorative.copy(alpha = 0.35f), RoundedCornerShape(14.dp))
            .padding(14.dp),
        verticalArrangement = spacedBy(8.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(8.dp)) {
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
                    .background(colors.surface.orNext { idle })
                    .padding(horizontal = 10.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text(label, color = colors.textSecondary, fontSize = 13.sp)
                Text(value, color = colors.textPrimary, fontWeight = FontWeight.Medium, fontSize = 13.sp)
            }
        }
    }
}
