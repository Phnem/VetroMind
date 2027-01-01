package ai.vetro.ui.components

import ai.vetro.ui.design.cardFill
import ai.vetro.ui.design.orNext
import ai.vetro.ui.design.outline
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.model.MiniAppRunOutput
import ai.vetro.model.RenderedA2UiCard
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.theme.VetroRadii
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.material3.HorizontalDivider
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

/**
 * Declarative native A2UI renderer for Stage 11 local deterministic mini-apps.
 * Strictly data-only (zero executable script or HTML rendering); shows fields, table rows,
 * zero-LLM badge, or fallback cost proposal when input format is unsupported.
 */
@Composable
fun MiniAppA2UiCard(
    result: MiniAppRunOutput,
    onRequestFallbackLlm: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val colors = LocalVetroColors.current
    val shape = RoundedCornerShape(20.dp)
    Column(
        modifier = modifier
            .fillMaxWidth()
            .cardFill(shape, colors.surfaceRaised.orNext { pane })
            .outline(1.dp, colors.accentDecorative.copy(alpha = 0.35f), shape)
            .padding(16.dp),
        verticalArrangement = spacedBy(10.dp),
    ) {
        val card: RenderedA2UiCard? = result.a2ui
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f), verticalArrangement = spacedBy(2.dp)) {
                Text(
                    card?.title ?: result.appId,
                    color = colors.textPrimary,
                    fontWeight = FontWeight.SemiBold,
                    fontSize = 15.sp,
                )
                card?.subtitle?.takeIf { it.isNotBlank() }?.let { sub ->
                    Text(sub, color = colors.textSecondary, fontSize = 12.sp)
                }
            }
            VetroStatusPill(
                label = if (result.status == "ok") "0 токенов · ${result.durationMs} мс" else "Fallback",
                color = if (result.status == "ok") colors.onSuccess else colors.onWarning,
                backgroundColor = if (result.status == "ok") colors.successSurface else colors.inset,
            )
        }

        if (card != null && card.fields.isNotEmpty()) {
            Column(
                Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(VetroRadii.Row))
                    .background(colors.inset)
                    .padding(12.dp),
                verticalArrangement = spacedBy(6.dp),
            ) {
                card.fields.forEach { pair ->
                    val label = pair.getOrNull(0).orEmpty()
                    val value = pair.getOrNull(1).orEmpty()
                    Row(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Text(label, color = colors.textSecondary, fontSize = 12.sp)
                        Text(
                            value,
                            color = colors.textPrimary,
                            fontFamily = FontFamily.Monospace,
                            fontWeight = FontWeight.Medium,
                            fontSize = 12.sp,
                        )
                    }
                }
            }
        }

        if (card != null && card.tableRows.isNotEmpty()) {
            HorizontalDivider(color = colors.separator)
            Column(verticalArrangement = spacedBy(4.dp)) {
                card.tableRows.take(50).forEach { elem ->
                    val obj = elem as? JsonObject ?: return@forEach
                    val summary = obj.entries.joinToString(" · ") { (k, v) ->
                        val str = (v as? JsonPrimitive)?.contentOrNull ?: v.toString()
                        "$k: $str"
                    }
                    Text(
                        summary,
                        color = colors.textPrimary,
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                    )
                }
            }
        }

        result.fallback?.let { fb ->
            HorizontalDivider(color = colors.separator)
            Text(
                "Неизвестный формат входа: ${fb.reason}",
                color = colors.onWarning,
                fontSize = 12.sp,
            )
            val usd = fb.estimatedCostMicros / 1_000_000.0
            Text(
                "Оценка разового вызова модели: ~${fb.estimatedPromptTokens} ток. (≈ ${"%.4f".format(usd)} ${fb.currency})",
                color = colors.textSecondary,
                fontSize = 12.sp,
            )
            if (onRequestFallbackLlm != null) {
                VetroSecondaryButton(
                    text = "Разобрать через модель (разово)",
                    onClick = onRequestFallbackLlm,
                    modifier = Modifier.fillMaxWidth(),
                    height = 38.dp,
                )
            }
        }
    }
}
