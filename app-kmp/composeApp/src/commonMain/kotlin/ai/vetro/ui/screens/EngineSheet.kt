package ai.vetro.ui.screens

import ai.vetro.ui.design.SideBySide
import ai.vetro.ui.design.orNext
import ai.vetro.ui.design.cardFill
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.model.EngineChoice
import ai.vetro.model.EngineInstallStatus
import ai.vetro.model.HostEntry
import ai.vetro.model.HostFolder
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.components.*
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

private fun sizeOf(installed: Boolean, bytes: Long?) = if (installed || bytes == null || bytes <= 0) "" else " · ${formatSize(bytes)}"

/** Shown while a model has no engine of its own yet: take the recommended one or the ordinary one. */
@Composable
internal fun EngineBanner(choice: EngineChoice, install: EngineInstallStatus?, onInstall: (String) -> Unit, onDetails: () -> Unit) {
    val c = LocalVetroColors.current
    val best = choice.options.firstOrNull { it.recommended } ?: return
    val plain = choice.options.firstOrNull { it.id == "standard" && it.id != best.id }
    val shape = RoundedCornerShape(22.dp)
    Column(Modifier.fillMaxWidth().cardFill(shape, c.accentSoft).then(if (isNext) Modifier else Modifier.border(1.dp, c.accentDecorative.copy(.45f), shape)).padding(16.dp), verticalArrangement = spacedBy(10.dp)) {
        Text("Движок для ${choice.model}", color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
        Text("${best.title}. ${best.reason}", color = c.textSecondary, fontSize = 14.sp, lineHeight = 20.sp)
        if (install?.modelId == choice.modelId && install.status == "downloading") InstallProgress(install)
        else {
            if (install?.modelId == choice.modelId && install.status == "failed") Text(install.error ?: "Установка не удалась", color = c.onDanger, fontSize = 13.sp, lineHeight = 18.sp)
            FlowRow(horizontalArrangement = spacedBy(8.dp), verticalArrangement = spacedBy(8.dp)) {
                VetroPrimaryButton((if (best.installed) "Выбрать этот движок" else "Скачать движок") + sizeOf(best.installed, best.sizeBytes), { onInstall(best.id) }, icon = MindIcons.Download, lead = false)
                if (plain != null) VetroSecondaryButton("Обычный движок", { onInstall(plain.id) }, height = 44.dp)
                VetroSecondaryButton("Подробнее", onDetails, height = 44.dp)
            }
        }
    }
}

internal fun companionName(kind: String) = when (kind) { "mmproj" -> "зрение"; "mtp" -> "ускорение MTP"; "dflash" -> "ускорение DFlash"; else -> kind }

@Composable
private fun InstallProgress(install: EngineInstallStatus) {
    val c = LocalVetroColors.current
    Column(verticalArrangement = spacedBy(8.dp)) {
        ThinkingIndicator(install.stage.ifBlank { "Устанавливаю движок" }, install.stage.hashCode())
        if (install.totalBytes > 0) {
            ProgressTrack(install.doneBytes.toFloat() / install.totalBytes, Modifier.fillMaxWidth())
            Text("${formatSize(install.doneBytes)} из ${formatSize(install.totalBytes)}", color = c.textMuted, fontSize = 12.sp)
        }
    }
}

/** How this model will run on this computer, and on what. */
@Composable
internal fun EngineSheet(
    client: VetroHostClient, modelId: String, install: EngineInstallStatus?, running: Boolean,
    onInstall: (String) -> Unit, onStart: () -> Unit, onClose: () -> Unit,
) {
    val c = LocalVetroColors.current
    val choice by produceState<Result<EngineChoice>?>(null, modelId, install?.status) { value = runCatching { client.engineChoice(modelId) } }
    CollectionSheet("Движок и настройки", onClose) {
        val dismiss = LocalSheetDismiss.current
        val ready = choice?.getOrNull()
        if (ready == null) {
            if (choice == null) ThinkingIndicator("Подбираю настройки", 3) else Text(choice?.exceptionOrNull()?.message ?: "Нет данных", color = c.textSecondary)
            return@CollectionSheet
        }
        Text(ready.model, color = c.textSecondary, fontSize = 14.sp)
        val setup = ready.setup
        Column(Modifier.fillMaxWidth().background(c.inset, RoundedCornerShape(22.dp)).padding(horizontal = 16.dp, vertical = 6.dp)) {
            Fact("Контекст", "${formatValue(setup.context.toDouble())} токенов")
            Fact("Видеокарта", if (setup.gpuLayers >= 99 || setup.gpuLayers < 0) "все слои" else "${setup.gpuLayers} ${plural(setup.gpuLayers, "слой", "слоя", "слоёв")}")
            if (setup.expertsInRam) Fact("Эксперты MoE", "в оперативной памяти")
            Fact("Компоненты", setup.companions.joinToString(", ", transform = ::companionName).ifBlank { "не нужны" })
            Fact("Автосжатие контекста", if (setup.autoCompact) "включено" else "выключено")
        }
        ready.options.forEach { option ->
            val active = option.id == ready.active
            val shape = RoundedCornerShape(22.dp)
            Column((if (isNext) Modifier.fillMaxWidth().cardFill(shape, if (active) c.fillSelected else c.card)
                else Modifier.fillMaxWidth().background(if (active) c.accentSoft else c.inset, shape)
                    .border(1.dp, if (active) c.accentDecorative.copy(.6f) else c.separator, shape)).padding(16.dp), verticalArrangement = spacedBy(8.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(8.dp)) {
                    Text(option.title, color = c.textPrimary, fontSize = 15.5.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
                    if (option.recommended) Text("рекомендуется", color = c.accentText, fontSize = 12.sp, fontWeight = FontWeight.Medium)
                }
                if (option.reason.isNotBlank()) Text(option.reason, color = c.textSecondary, fontSize = 13.5.sp, lineHeight = 19.sp)
                when {
                    install?.status == "downloading" && install.variant == option.id -> InstallProgress(install)
                    active && option.installed -> Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(7.dp)) {
                        Icon(MindIcons.Check, null, Modifier.size(14.dp), tint = c.onSuccess)
                        Text("Выбран для этой модели", color = c.onSuccess.orNext { ink }, fontSize = 13.sp)
                    }
                    else -> {
                        if (install?.status == "failed" && install.variant == option.id && install.modelId == modelId) Text(install.error ?: "Установка не удалась", color = c.onDanger, fontSize = 13.sp)
                        VetroSecondaryButton((if (option.installed) "Выбрать" else "Установить") + sizeOf(option.installed, option.sizeBytes), { onInstall(option.id) }, enabled = install?.status != "downloading", height = 42.dp)
                    }
                }
            }
        }
        if (!running && !ready.decisionNeeded) VetroPrimaryButton("Запустить", { onStart(); dismiss() }, Modifier.fillMaxWidth(), icon = Icons.Outlined.PlayArrow, enabled = install?.status != "downloading")
    }
}

@Composable
private fun Fact(name: String, value: String) {
    val c = LocalVetroColors.current
    // A value that has no room beside its name goes below it, so that neither is torn.
    if (isNext) return SideBySide(Arrangement.SpaceBetween, Modifier.fillMaxWidth().padding(vertical = 10.dp)) {
        Text(name, Modifier.padding(end = 16.dp), color = c.textSecondary, fontSize = 14.sp)
        Text(value, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
    }
    Row(Modifier.fillMaxWidth().padding(vertical = 10.dp), horizontalArrangement = spacedBy(16.dp)) {
        Text(name, color = c.textSecondary, fontSize = 14.sp)
        Text(value, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium, textAlign = TextAlign.End, modifier = Modifier.weight(1f))
    }
}

/** The host's disks seen from a phone. Only folders and model files are listed. */
@Composable
internal fun HostPickerSheet(browse: suspend (String) -> HostFolder, onPick: (HostEntry) -> Unit, onClose: () -> Unit) {
    val c = LocalVetroColors.current
    var path by remember { mutableStateOf("") }
    val folder by produceState<Result<HostFolder>?>(null, path) { value = null; value = runCatching { browse(path) } }
    CollectionSheet("Модель на компьютере", onClose) {
        val dismiss = LocalSheetDismiss.current
        val ready = folder?.getOrNull()
        if (path.isNotEmpty()) Row(Modifier.vetroClickable(CircleShape, hoverColor = c.fillHover) { path = ready?.parent.orEmpty() }.heightIn(min = 44.dp).padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(8.dp)) {
            Icon(MindIcons.Left, "Назад", Modifier.size(17.dp), tint = c.accentText)
            Text(path, color = c.textSecondary, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.StartEllipsis)
        }
        when {
            folder == null -> ThinkingIndicator("Открываю папку", path.length)
            ready == null -> Text(folder?.exceptionOrNull()?.message ?: "Папка недоступна", color = c.onDanger, fontSize = 14.sp)
            ready.dirs.isEmpty() && ready.files.isEmpty() -> Text("Здесь нет моделей GGUF или safetensors", color = c.textSecondary, fontSize = 14.sp)
            else -> Column(Modifier.fillMaxWidth().background(c.inset, RoundedCornerShape(22.dp)).padding(5.dp)) {
                ready.files.forEach { file -> PickRow(MindIcons.Models, file.name, formatSize(file.size), true) { onPick(file); dismiss() } }
                ready.dirs.forEach { dir -> PickRow(Icons.Outlined.FolderOpen, dir.name, null, false) { path = dir.path } }
            }
        }
    }
}

@Composable
private fun PickRow(icon: ImageVector, name: String, detail: String?, strong: Boolean, click: () -> Unit) {
    val c = LocalVetroColors.current
    Row(Modifier.fillMaxWidth().vetroClickable(RoundedCornerShape(17.dp), hoverColor = c.fillHover, pressColor = c.fillPressed, pressedScale = .99f, onClick = click)
        .heightIn(min = 50.dp).padding(horizontal = 13.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(12.dp)) {
        Icon(icon, null, Modifier.size(19.dp), tint = if (strong) c.accentText else c.textSecondary)
        Text(name, color = c.textPrimary, fontSize = 14.5.sp, modifier = Modifier.weight(1f), maxLines = 2, overflow = TextOverflow.Ellipsis)
        if (detail != null) Text(detail, color = c.textMuted, fontSize = 12.5.sp)
    }
}
