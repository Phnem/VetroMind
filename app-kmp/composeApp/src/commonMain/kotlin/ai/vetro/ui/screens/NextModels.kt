package ai.vetro.ui.screens

import ai.vetro.ui.design.ActionRow
import ai.vetro.model.DownloadRecord
import ai.vetro.model.EngineChoice
import ai.vetro.model.HfModelFile
import ai.vetro.model.HfModelSummary
import ai.vetro.model.ModelRecord
import ai.vetro.model.RunningModelInfo
import ai.vetro.ui.components.MindIcons
import ai.vetro.ui.components.VetroIconAction
import ai.vetro.ui.components.VetroPrimaryButton
import ai.vetro.ui.components.VetroSecondaryButton
import ai.vetro.ui.components.formatSize
import ai.vetro.ui.design.LinearProgressIndicator
import ai.vetro.ui.design.LocalDesignTones
import ai.vetro.ui.design.NextBadge
import ai.vetro.ui.design.NextList
import ai.vetro.ui.design.PaneShape
import ai.vetro.ui.design.RollingText
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.TextRole
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.pane
import ai.vetro.ui.design.spacedBy
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Cloud
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material.icons.outlined.PlayArrow
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/** A model in the new design: its name, whether it fits, one line of facts and what to do with it. */
@Composable
private fun ModelPane(name: String, badge: @Composable () -> Unit, active: Boolean = false, content: @Composable ColumnScope.() -> Unit) {
    val tones = LocalDesignTones.current
    Column(Modifier.fillMaxWidth().pane(PaneShape, if (active) tones.active.copy(alpha = .90f) else tones.pane).padding(16.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(16.dp)) {
            Text(name, Modifier.weight(1f), tones.ink, TextRole.Body.size, fontWeight = FontWeight.SemiBold, maxLines = 2, overflow = TextOverflow.Ellipsis)
            badge()
        }
        content()
    }
}

@Composable
private fun Facts(vararg facts: String?) =
    Text(facts.filterNot { it.isNullOrBlank() }.joinToString(" · "), color = LocalDesignTones.current.inkSoft, fontSize = TextRole.Caption.size)

@Composable
private fun Fits(level: String, label: String) {
    val tones = LocalDesignTones.current
    val good = level == "fits_in_vram"
    NextBadge(label, if (good) tones.ink else tones.inkSoft, tones.idle, Modifier, dot = good)
}

@Composable
internal fun NextFoundModel(model: HfModelSummary, onFiles: () -> Unit, onCloud: () -> Unit) {
    val tones = LocalDesignTones.current
    ModelPane(model.repoId.substringAfterLast('/'), { Fits(model.advice.compatibility, model.advice.badgeLabel) }) {
        Facts(model.repoId.substringBeforeLast('/', "").ifEmpty { null }, "${formatCount(model.downloads)} загрузок", "${formatCount(model.likes)} отметок",
            if (model.gated) "доступ по заявке" else null)
        Facts(model.estimatedParamsB?.let(::formatParams), model.activeParamsB?.let { "активных ${formatParams(it)}" },
            model.quantizations.take(4).joinToString(", ") + if (model.quantizations.size > 4) " и ещё ${model.quantizations.size - 4}" else "")
        Text(model.advice.summary, Modifier.padding(top = 8.dp), tones.ink, TextRole.Body.size)
        Facts(model.advice.recommendedEngine, model.advice.recommendedAccelerator.uppercase(), model.advice.estimatedTpsRange)
        ActionRow(Modifier.padding(top = 16.dp)) {
            VetroPrimaryButton("Выбрать файлы", onFiles, lead = false)
            VetroSecondaryButton("В облаке", onCloud, icon = Icons.Outlined.Cloud, height = 48.dp)
        }
    }
}

@Composable
internal fun NextLocalModel(
    model: ModelRecord, running: RunningModelInfo?, engine: EngineChoice?,
    /** The one model of the screen whose button is the main action. */
    lead: Boolean,
    onStart: () -> Unit, onStop: () -> Unit, onChat: () -> Unit, onDelete: () -> Unit, onEngine: () -> Unit,
) {
    val tones = LocalDesignTones.current
    ModelPane(model.displayName, {
        if (running != null) NextBadge("Запущена", tones.ink, tones.idle, Modifier, dot = true)
    }, active = running != null) {
        Facts(model.paramsBillion?.let(::formatParams), model.quantization, model.format.uppercase(), model.architecture, formatSize(model.sizeBytes),
            running?.let { "порт ${it.port}" })
        if (engine != null) Facts(engine.options.firstOrNull { it.id == engine.active }?.title ?: "Движок не выбран",
            "контекст ${ai.vetro.ui.components.formatValue(engine.setup.context.toDouble())}", engine.setup.companions.joinToString(", ", transform = ::companionName))
        ActionRow(Modifier.padding(top = 16.dp), tools = {
            if (engine != null) VetroIconAction(MindIcons.Tune, "Движок и настройки", onEngine, size = 48.dp, tint = tones.inkSoft)
            VetroIconAction(MindIcons.Trash, "Удалить", onDelete, size = 48.dp, tint = tones.inkSoft)
        }) {
            if (model.engineHint == "stable-diffusion.cpp" && running == null) {
                VetroSecondaryButton("Копировать ID", { ai.vetro.copyToClipboard(model.id) }, height = 48.dp)
            } else if (running != null) {
                VetroPrimaryButton("Открыть чат", onChat, lead = lead)
                VetroSecondaryButton("Остановить", onStop, height = 48.dp)
            } else VetroPrimaryButton("Запустить", onStart, icon = Icons.Outlined.PlayArrow, lead = lead)
        }
    }
}

/** A file of a repository, in the sheet. */
@Composable
internal fun NextModelFile(
    file: HfModelFile, extras: List<HfModelFile>, lead: Boolean, onCloud: (() -> Unit)?, onPickDisk: (() -> Unit)?, onDownload: () -> Unit,
) {
    val tones = LocalDesignTones.current
    ModelPane(file.filename, { Fits(file.advice.compatibility, file.advice.badgeLabel) }, active = file.recommended) {
        if (file.recommended) Text("Рекомендуем для этого компьютера", color = tones.ink, fontSize = TextRole.Caption.size, fontWeight = FontWeight.SemiBold)
        Facts(kindLabel(file.kind), file.paramsB?.let(::formatParams), file.activeParamsB?.let { "активных ${formatParams(it)}" }, file.quantization, formatSize(file.sizeBytes))
        if (file.recommended || file.kind != "model") Text(file.advice.summary, color = tones.inkSoft, fontSize = TextRole.Caption.size, maxLines = 3)
        if (file.recommended && extras.isNotEmpty()) Text(extrasNote(extras), color = tones.inkSoft, fontSize = TextRole.Caption.size)
        ActionRow(Modifier.padding(top = 16.dp), stretch = true, tools = {
            if (onPickDisk != null) VetroIconAction(Icons.Outlined.FolderOpen, "Выбрать диск для загрузки", onPickDisk, size = 48.dp)
        }) {
            VetroPrimaryButton("Скачать", onDownload, lead = lead)
            if (onCloud != null) VetroSecondaryButton("В облаке", onCloud, height = 48.dp)
        }
    }
}

@Composable
internal fun NextDownloads(downloads: List<DownloadRecord>, onCancel: (String) -> Unit) {
    val tones = LocalDesignTones.current
    NextList(title = if (downloads.all { it.status == "verifying" }) "Проверяю файлы модели" else "Загрузки") {
        downloads.forEach { item ->
            val share = if (item.totalBytes > 0) (item.downloadedBytes.toFloat() / item.totalBytes).coerceIn(0f, 1f) else 0f
            Row(Modifier.fillMaxWidth().padding(start = 16.dp, top = 8.dp, end = 8.dp, bottom = 16.dp), spacedBy(8.dp), Alignment.CenterVertically) {
                Column(Modifier.weight(1f), spacedBy(8.dp)) {
                    Row {
                        Text(item.filename.ifBlank { item.modelName }, Modifier.weight(1f), tones.ink, TextRole.Body.size, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
                        Spacer(Modifier.width(16.dp))
                        RollingText("${(share * 100).toInt()} %", role = TextRole.Body)
                    }
                    LinearProgressIndicator({ share }, Modifier.fillMaxWidth(), tones.main[80])
                    Facts("${formatSize(item.downloadedBytes)} из ${formatSize(item.totalBytes)}", if (item.speedBps > 0) "${formatSize(item.speedBps)}/с" else null)
                }
                VetroIconAction(MindIcons.Close, "Отменить", { onCancel(item.id) }, size = 48.dp, tint = tones.inkSoft)
            }
        }
    }
}
