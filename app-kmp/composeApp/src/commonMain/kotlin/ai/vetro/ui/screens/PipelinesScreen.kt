package ai.vetro.ui.screens

import ai.vetro.ui.design.DesignTones
import ai.vetro.ui.design.LocalDesignTones
import ai.vetro.ui.design.card
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.PaddingValues
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import androidx.compose.ui.graphics.graphicsLayer

import ai.vetro.ui.motion.MotionTokens
import androidx.compose.animation.*
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState

import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.motion.MotionIconButton
import ai.vetro.ui.motion.MotionOutlinedButton
import ai.vetro.ui.motion.MotionTextButton
import ai.vetro.ui.motion.MotionButton
import ai.vetro.ui.components.MindIcons
import ai.vetro.model.*
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.Redo
import androidx.compose.material.icons.automirrored.outlined.Undo
import androidx.compose.material.icons.outlined.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.roundToInt

private const val NODE_WIDTH_DP = 236f
private const val NODE_HEADER_DP = 44f
private const val PORT_ROW_DP = 28f

private val PORT_TYPES = listOf("text", "image", "video", "audio", "file", "json", "list")

/** In the new design a port says by its tone only whether it carries words, a picture or sound, or data; its name has the rest. */
private fun portColor(dataType: String, tones: DesignTones?): Color = if (tones != null) when (dataType) {
    "text" -> tones.signal
    "image", "video", "audio" -> tones.main[90]
    else -> tones.inkSoft
} else when (dataType) {
    "text" -> Color(0xFFF16001)
    "image" -> Color(0xFF4ECDC4)
    "video" -> Color(0xFF9B7EFF)
    "audio" -> Color(0xFFFFC95C)
    "json" -> Color(0xFF66B3FF)
    "list" -> Color(0xFF8BE28B)
    else -> Color(0xFFB8B8B8)
}

private fun areTypesCompatible(src: String, dst: String): Boolean {
    if (src == dst) return true
    return (src == "json" && dst == "text") ||
        (src == "list" && dst == "json") ||
        (src == "text" && dst == "file")
}

/**
 * Vetro Pipelines — визуальный редактор пайплайнов (док. 05, разделы 5, 5.1, 5.2):
 * - Открывается пустым тёмным холстом с миллиметровой точечной сеткой (без навязанных блоков).
 * - Справа — библиотека доступных моделей из реестра пользователя; добавление/перенос на холст
 *   создаёт независимый экземпляр ноды (одна модель может добавляться сколько угодно раз).
 * - Выбор ноды заменяет правую панель на Инспектор ноды (промпт с {{var}}, динамические порты).
 * - Кружки портов видны прямо на блоках; перетаскивание от выходного кружка к входному создаёт
 *   типизированную кривую Безье с проверкой совместимости.
 * - Undo/Redo, предупреждение при удалении связанного порта, сохранение JSON, компиляция и запуск.
 */
@Composable
fun PipelinesScreen(
    availableModels: List<ModelRecord>,
    savedPipelines: List<PipelineRecord>,
    validationPlan: CompiledExecutionPlan?,
    runReport: PipelineRunReport?,
    isRunning: Boolean,
    onSavePipeline: (PipelineGraph) -> Unit,
    onValidatePipeline: (PipelineGraph) -> Unit,
    onRunPipeline: (PipelineGraph, Map<String, String>) -> Unit,
) {
    val colors = LocalVetroColors.current
    val density = LocalDensity.current
    val tones = LocalDesignTones.current.takeIf { isNext }

    var graph by remember {
        mutableStateOf(
            PipelineGraph(
                schemaVersion = 1,
                id = "pipeline-${System.currentTimeMillis()}",
                name = "Новый pipeline",
                description = "",
                nodes = emptyList(),
                edges = emptyList(),
            ),
        )
    }

    // Undo / Redo стек
    val undoStack = remember { mutableStateListOf<PipelineGraph>() }
    val redoStack = remember { mutableStateListOf<PipelineGraph>() }

    fun commitGraph(next: PipelineGraph) {
        undoStack.add(graph)
        if (undoStack.size > 40) undoStack.removeAt(0)
        redoStack.clear()
        graph = next
    }

    var selectedNodeId by remember { mutableStateOf<String?>(null) }
    var forceShowCatalog by remember { mutableStateOf(false) }

    // Панорамирование и зум холста
    var panOffset by remember { mutableStateOf(Offset.Zero) }
    var targetZoom by remember { mutableStateOf(1f) }
    val zoom by androidx.compose.animation.core.animateFloatAsState(
        targetZoom, MotionTokens.springSurface(), label = "canvasZoom")
    var panelOpen by remember { mutableStateOf(false) }

    // Активное перетаскивание связи от выходного порта
    var draggingFrom by remember { mutableStateOf<Triple<String, String, String>?>(null) } // (nodeId, portId, dataType)
    var dragWireWorldPos by remember { mutableStateOf<Offset?>(null) }
    var connectionFeedback by remember { mutableStateOf<String?>(null) }

    // Подтверждение удаления/изменения связанного порта (док. 05, §5.2)
    var pendingPortRemoval by remember { mutableStateOf<Pair<String, PortSpec>?>(null) }
    var nodeSeq by remember { mutableStateOf(1) }

    fun portWorldPosition(node: PipelineNode, portIndex: Int, isOutput: Boolean): Offset {
        val pxW = with(density) { NODE_WIDTH_DP.dp.toPx() }
        val pxHdr = with(density) { NODE_HEADER_DP.dp.toPx() }
        val pxRow = with(density) { PORT_ROW_DP.dp.toPx() }
        val x = if (isOutput) node.x + pxW else node.x
        val y = node.y + pxHdr + 14f + portIndex * pxRow
        return Offset(x, y)
    }

    fun addNodeToCanvas(kind: String, title: String, modelId: String?, modelName: String?, task: String) {
        val id = "node_${nodeSeq++}"
        val offsetIndex = graph.nodes.size
        val defaultInputs = when (kind) {
            "input" -> emptyList()
            else -> listOf(PortSpec(id = "${id}_in_1", name = "input", dataType = "text", required = false))
        }
        val defaultOutType = when {
            task.contains("image") -> "image"
            task.contains("video") -> "video"
            task.contains("audio") || task.contains("speech") -> "audio"
            else -> "text"
        }
        val defaultOutputs = when (kind) {
            "output" -> emptyList()
            else -> listOf(PortSpec(id = "${id}_out_1", name = "output", dataType = defaultOutType, required = false))
        }
        val node = PipelineNode(
            id = id,
            kind = kind,
            title = title,
            modelId = modelId,
            modelName = modelName,
            taskPrompt = if (kind == "model") "{{input}}" else "",
            x = 90f + (offsetIndex % 4) * 290f - panOffset.x,
            y = 90f + (offsetIndex / 4) * 210f - panOffset.y,
            inputs = defaultInputs,
            outputs = defaultOutputs,
        )
        commitGraph(graph.copy(nodes = graph.nodes + node))
        selectedNodeId = id
        panelOpen = false
        forceShowCatalog = false
    }

    BoxWithConstraints(Modifier.fillMaxSize()) {
    val compact = maxWidth < 760.dp
    Column(modifier = Modifier.fillMaxSize()) {
        ai.vetro.PageBack(compact && panelOpen) { panelOpen = false }
        if (compact) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
                horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                Text("Pipelines", color = colors.textPrimary, fontSize = if (tones != null) 32.sp else 22.sp, fontWeight = FontWeight.SemiBold)
                // On an empty canvas the library is the way to begin; with blocks on it the main button is the one that runs them.
                MotionButton(onClick = { panelOpen = !panelOpen }, colors = if (tones == null || graph.nodes.isEmpty()) ButtonDefaults.buttonColors()
                    else ButtonDefaults.buttonColors(tones.active, tones.ink)) {
                    Text(if (panelOpen) "К холсту" else if (selectedNodeId == null || forceShowCatalog) "Библиотека" else "Инспектор")
                }
            }
        }
        // Верхняя панель инструментов пайплайна
        var showActions by remember { mutableStateOf(false) }
        if (showActions && compact) {
            CollectionSheet(graph.name, { showActions = false }) {
                ai.vetro.ui.components.SpringyOutlinedField(
                    value = graph.name, onValueChange = { graph = graph.copy(name = it) },
                    singleLine = true, label = { Text("Название") }, modifier = Modifier.fillMaxWidth(),
                )
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween) {
                    MotionTextButton(onClick = { targetZoom = (targetZoom - .1f).coerceAtLeast(.6f) }) { Text("−") }
                    Text((zoom * 100).roundToInt().toString() + "%", color = colors.textPrimary)
                    MotionTextButton(onClick = { targetZoom = (targetZoom + .1f).coerceAtMost(1.6f) }) { Text("+") }
                    MotionTextButton(onClick = { panOffset = Offset.Zero; targetZoom = 1f }) { Text("Сбросить") }
                }
                if (selectedNodeId != null) ai.vetro.MenuAction(MindIcons.Models, "Открыть библиотеку") {
                    forceShowCatalog = true; panelOpen = true; showActions = false
                }
                ai.vetro.MenuAction(MindIcons.Check, "Проверить граф") { onValidatePipeline(graph); showActions = false }
                ai.vetro.MenuAction(Icons.Outlined.Save, "Сохранить") { onSavePipeline(graph); showActions = false }
            }
        }
        androidx.compose.animation.AnimatedVisibility(visible = compact && !panelOpen) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 4.dp)
                .card(RoundedCornerShape(50), colors.card).padding(horizontal = 6.dp, vertical = 5.dp),
                verticalAlignment = Alignment.CenterVertically) {
                MotionTextButton(onClick = { showActions = true }, modifier = Modifier.weight(1f)) {
                    Text(graph.name.ifBlank { "Пайплайн" }, Modifier.weight(1f), color = colors.textPrimary, maxLines = 1,
                        overflow = TextOverflow.Ellipsis, fontSize = 14.sp)
                    Icon(MindIcons.Down, "Параметры", Modifier.size(17.dp))
                }
                MotionIconButton(enabled = undoStack.isNotEmpty(), onClick = {
                    redoStack.add(graph); graph = undoStack.removeAt(undoStack.lastIndex)
                }) { Icon(Icons.AutoMirrored.Outlined.Undo, "Отменить") }
                MotionIconButton(enabled = redoStack.isNotEmpty(), onClick = {
                    undoStack.add(graph); graph = redoStack.removeAt(redoStack.lastIndex)
                }) { Icon(Icons.AutoMirrored.Outlined.Redo, "Повторить") }
                val ready = graph.nodes.isNotEmpty() && !isRunning
                MotionIconButton(modifier = if (tones != null && ready) Modifier.background(tones.action, CircleShape) else Modifier, enabled = ready,
                    onClick = { onRunPipeline(graph, emptyMap()) }) {
                    if (tones != null && ready) Icon(Icons.Outlined.PlayArrow, "Запустить", tint = tones.onAction) else Icon(Icons.Outlined.PlayArrow, "Запустить")
                }
            }
        }
        androidx.compose.animation.AnimatedVisibility(visible = !compact) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp)
                .card(RoundedCornerShape(32.dp), colors.card)
                .horizontalScroll(rememberScrollState())
                .padding(horizontal = 8.dp, vertical = 5.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(horizontalArrangement = spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                ai.vetro.ui.components.SpringyOutlinedField(
                    value = graph.name,
                    onValueChange = { graph = graph.copy(name = it) },
                    modifier = Modifier.width(if (compact) 152.dp else 220.dp),
                    shape = RoundedCornerShape(22.dp),
                    singleLine = true,
                    textStyle = LocalTextStyle.current.copy(fontSize = 14.sp, fontWeight = FontWeight.Medium),
                )
                MotionIconButton(
                    enabled = undoStack.isNotEmpty(),
                    onClick = {
                        val prev = undoStack.removeAt(undoStack.lastIndex)
                        redoStack.add(graph)
                        graph = prev
                    },
                ) {
                    Icon(Icons.AutoMirrored.Outlined.Undo, contentDescription = "Отменить")
                }
                MotionIconButton(
                    enabled = redoStack.isNotEmpty(),
                    onClick = {
                        val next = redoStack.removeAt(redoStack.lastIndex)
                        undoStack.add(graph)
                        graph = next
                    },
                ) {
                    Icon(Icons.AutoMirrored.Outlined.Redo, contentDescription = "Повторить")
                }
                MotionTextButton(onClick = {
                    targetZoom = (targetZoom - 0.1f).coerceIn(0.6f, 1.6f)
                }) { Text("−", color = colors.textSecondary) }
                Text("${(zoom * 100).roundToInt()}%", color = colors.textSecondary, fontSize = 12.sp)
                MotionTextButton(onClick = {
                    targetZoom = (targetZoom + 0.1f).coerceIn(0.6f, 1.6f)
                }) { Text("+", color = colors.textSecondary) }
                MotionTextButton(onClick = {
                    panOffset = Offset.Zero
                    targetZoom = 1f
                }) { Text("Сброс вида", color = colors.textMuted, fontSize = 12.sp) }
            }

            Row(horizontalArrangement = spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                if (selectedNodeId != null) {
                    MotionOutlinedButton(onClick = { forceShowCatalog = !forceShowCatalog; panelOpen = true }) {
                        Text(if (forceShowCatalog) "К инспектору" else "Каталог моделей", fontSize = 12.sp)
                    }
                }
                MotionOutlinedButton(onClick = { onValidatePipeline(graph) }) {
                    Icon(Icons.Outlined.CheckCircleOutline, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(Modifier.width(6.dp))
                    Text("Проверить DAG", fontSize = 12.sp)
                }
                MotionOutlinedButton(onClick = { onSavePipeline(graph) }) {
                    Icon(Icons.Outlined.Save, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(Modifier.width(6.dp))
                    Text("Сохранить", fontSize = 12.sp)
                }
                MotionButton(
                    enabled = graph.nodes.isNotEmpty() && !isRunning,
                    onClick = { onRunPipeline(graph, emptyMap()) },
                    colors = ButtonDefaults.buttonColors(containerColor = colors.actionFill, contentColor = colors.onActionFill),
                ) {
                    Icon(Icons.Outlined.PlayArrow, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(Modifier.width(6.dp))
                    Text(if (isRunning) "Выполняется..." else "Запустить", fontSize = 12.sp)
                }
            }
        }
        }

        // Информационная строка валидации или соединения
        if (connectionFeedback != null || validationPlan != null || runReport != null) {
            val (bg, fg, msg) = when {
                connectionFeedback != null -> Triple(colors.warningSurface, colors.onWarning, connectionFeedback!!)
                runReport != null && runReport.status == "failed" -> Triple(
                    colors.dangerSurface,
                    colors.onDanger,
                    "Ошибка выполнения: ${runReport.nodeResults.firstOrNull { it.error != null }?.error ?: "см. ноды"}",
                )
                runReport != null -> Triple(
                    colors.successSurface,
                    colors.onSuccess,
                    "Пайплайн выполнен за ${runReport.totalDurationMs} мс (${runReport.nodeResults.size} нод).",
                )
                validationPlan != null && !validationPlan.valid -> Triple(
                    colors.dangerSurface,
                    colors.onDanger,
                    validationPlan.issues.joinToString(" · ") { it.message },
                )
                else -> Triple(
                    colors.successSurface,
                    colors.onSuccess,
                    "DAG скомпилирован успешно. Порядок запуска: ${validationPlan?.topologicalOrder?.joinToString(" → ")}",
                )
            }
            Row(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp).clip(RoundedCornerShape(28.dp)).background(bg).padding(horizontal = 16.dp, vertical = 7.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(msg, color = fg, fontSize = 12.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
                if (connectionFeedback != null) {
                    MotionTextButton(onClick = { connectionFeedback = null }, contentPadding = PaddingValues(0.dp)) {
                        Text("OK", color = fg, fontSize = 11.sp)
                    }
                }
            }
        }

        // Рабочая область: тёмный миллиметровый холст слева + динамическая правая панель (Библиотека / Инспектор)
        Box(modifier = Modifier.weight(1f).fillMaxWidth()) {
            // Холст Vetro Pipelines (док. 05, §5.2: пустой тёмный холст с точечной сеткой наподобие миллиметровки)
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(end = if (compact) 0.dp else 330.dp)
                    .graphicsLayer { alpha = if (compact && panelOpen) 0f else 1f }
                    .clipToBounds()
                    .pointerInput(Unit) {
                        detectTapGestures(onTap = {
                            selectedNodeId = null
                            forceShowCatalog = false
                            draggingFrom = null
                            dragWireWorldPos = null
                        })
                    }
                    .pointerInput(zoom) {
                        detectDragGestures { change, dragAmount ->
                            change.consume()
                            panOffset += dragAmount / zoom
                        }
                    },
            ) {
                // Слой 1: Миллиметровая точечная сетка + кривые Безье соединений
                Canvas(modifier = Modifier.fillMaxSize()) {
                    val minorStep = 24f * zoom
                    val majorStep = minorStep * 5f
                    val offX = (panOffset.x * zoom) % minorStep
                    val offY = (panOffset.y * zoom) % minorStep

                    var x = offX
                    while (x < size.width) {
                        var y = offY
                        while (y < size.height) {
                            val isMajor = (((x - offX) / minorStep).roundToInt() % 5 == 0) &&
                                (((y - offY) / minorStep).roundToInt() % 5 == 0)
                            drawCircle(
                                color = if (tones != null) tones.ink.copy(alpha = if (isMajor) .30f else .14f) else if (isMajor) Color(0x38FFFFFF) else Color(0x18FFFFFF),
                                radius = if (isMajor) 1.7f else 1.0f,
                                center = Offset(x, y),
                            )
                            y += minorStep
                        }
                        x += minorStep
                    }

                    // Существующие связи (кубические кривые Безье)
                    val nodeMap = graph.nodes.associateBy { it.id }
                    for (edge in graph.edges) {
                        val srcNode = nodeMap[edge.fromNode] ?: continue
                        val dstNode = nodeMap[edge.toNode] ?: continue
                        val srcIdx = srcNode.outputs.indexOfFirst { it.id == edge.fromPort }.takeIf { it >= 0 } ?: continue
                        val dstIdx = dstNode.inputs.indexOfFirst { it.id == edge.toPort }.takeIf { it >= 0 } ?: continue
                        val srcType = srcNode.outputs[srcIdx].dataType

                        val p1 = (portWorldPosition(srcNode, srcIdx, true) + panOffset) * zoom
                        val p2 = (portWorldPosition(dstNode, dstIdx, false) + panOffset) * zoom
                        drawBezierWire(p1, p2, portColor(srcType, tones))
                    }

                    // Активная тянущаяся линия при соединении портов
                    val activeDrag = draggingFrom
                    val targetPos = dragWireWorldPos
                    if (activeDrag != null && targetPos != null) {
                        val srcNode = nodeMap[activeDrag.first]
                        val srcIdx = srcNode?.outputs?.indexOfFirst { it.id == activeDrag.second } ?: -1
                        if (srcNode != null && srcIdx >= 0) {
                            val p1 = (portWorldPosition(srcNode, srcIdx, true) + panOffset) * zoom
                            val p2 = (targetPos + panOffset) * zoom
                            drawBezierWire(p1, p2, portColor(activeDrag.third, tones).copy(alpha = 0.85f))
                        }
                    }
                }

                // Подсказка на пустом холсте (без навязывания предсозданных блоков)
                if (graph.nodes.isEmpty()) {
                    Column(
                        modifier = Modifier.align(Alignment.Center).padding(24.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = spacedBy(6.dp),
                    ) {
                        Icon(MindIcons.Pipeline, contentDescription = null, tint = tones?.inkSoft ?: Color(0xFF444448), modifier = Modifier.size(40.dp))
                        Text("Пустой холст Vetro Pipelines", color = tones?.ink ?: Color(0xFF8C8C90), fontSize = 15.sp, fontWeight = FontWeight.Medium)
                        Text(
                            if (compact) "Добавьте первый блок из библиотеки." else "Выберите модель или блок в библиотеке справа.",
                            color = tones?.inkSoft ?: Color(0xFF66666A),
                            fontSize = 12.sp,
                        )
                    }
                }

                // Слой 2: Интерактивные блоки нод с перетаскиванием и кружками портов
                val runByNode = runReport?.nodeResults?.associateBy { it.nodeId } ?: emptyMap()
                graph.nodes.forEach { node ->
                    val isSelected = node.id == selectedNodeId
                    val runRes = runByNode[node.id]
                    val screenX = ((node.x + panOffset.x) * zoom).roundToInt()
                    val screenY = ((node.y + panOffset.y) * zoom).roundToInt()

                    PipelineNodeBlock(
                        node = node,
                        selected = isSelected,
                        runResult = runRes,
                        zoom = zoom,
                        modifier = Modifier.offset { IntOffset(screenX, screenY) },
                        onSelect = {
                            selectedNodeId = node.id
                            forceShowCatalog = false
                        },
                        onDragDelta = { delta ->
                            val updated = graph.nodes.map {
                                if (it.id == node.id) it.copy(x = it.x + delta.x / zoom, y = it.y + delta.y / zoom) else it
                            }
                            graph = graph.copy(nodes = updated)
                        },
                        onStartConnectFromOutput = { port ->
                            val idx = node.outputs.indexOfFirst { it.id == port.id }.coerceAtLeast(0)
                            draggingFrom = Triple(node.id, port.id, port.dataType)
                            dragWireWorldPos = portWorldPosition(node, idx, true)
                            connectionFeedback = "Перетащите линию или нажмите на входной кружок другой ноды (${port.dataType})"
                        },
                        onDragConnectDelta = { delta ->
                            dragWireWorldPos = (dragWireWorldPos ?: Offset.Zero) + delta / zoom
                        },
                        onFinishConnectDrag = {
                            // Проверяем попадание в ближайший входной порт при отпускании линии
                            val drag = draggingFrom
                            val dropPos = dragWireWorldPos
                            if (drag != null && dropPos != null) {
                                var matched: Pair<PipelineNode, PortSpec>? = null
                                for (cand in graph.nodes) {
                                    if (cand.id == drag.first) continue
                                    cand.inputs.forEachIndexed { idx, inp ->
                                        val p = portWorldPosition(cand, idx, false)
                                        if ((p - dropPos).getDistance() < 42f) {
                                            matched = cand to inp
                                        }
                                    }
                                }
                                if (matched != null) {
                                    val (dstNode, dstPort) = matched!!
                                    if (!areTypesCompatible(drag.third, dstPort.dataType)) {
                                        connectionFeedback = "Несовместимые типы портов: ${drag.third} → ${dstPort.dataType}"
                                    } else {
                                        val edge = PipelineEdge(
                                            id = "edge_${System.currentTimeMillis()}",
                                            fromNode = drag.first,
                                            fromPort = drag.second,
                                            toNode = dstNode.id,
                                            toPort = dstPort.id,
                                            selector = "final_text",
                                        )
                                        commitGraph(graph.copy(edges = graph.edges + edge))
                                        connectionFeedback = null
                                    }
                                }
                            }
                            draggingFrom = null
                            dragWireWorldPos = null
                        },
                        onTapInputPort = { dstPort ->
                            val drag = draggingFrom ?: return@PipelineNodeBlock
                            if (drag.first == node.id) {
                                connectionFeedback = "Нельзя соединить ноду саму с собой"
                            } else if (!areTypesCompatible(drag.third, dstPort.dataType)) {
                                connectionFeedback = "Несовместимые типы портов: ${drag.third} → ${dstPort.dataType}"
                            } else {
                                val edge = PipelineEdge(
                                    id = "edge_${System.currentTimeMillis()}",
                                    fromNode = drag.first,
                                    fromPort = drag.second,
                                    toNode = node.id,
                                    toPort = dstPort.id,
                                    selector = "final_text",
                                )
                                commitGraph(graph.copy(edges = graph.edges + edge))
                                connectionFeedback = null
                            }
                            draggingFrom = null
                            dragWireWorldPos = null
                        },
                    )
                }
            }

            // Правая панель: Библиотека моделей ИЛИ Инспектор выбранной ноды (док. 05, §5.2)
            val selectedNode = graph.nodes.find { it.id == selectedNodeId }
            androidx.compose.animation.AnimatedVisibility(
                visible = !compact || panelOpen,
                modifier = Modifier.align(Alignment.CenterEnd),
                enter = slideInHorizontally(MotionTokens.sheetPresent()) { it },
                exit = slideOutHorizontally(MotionTokens.sheetDismissForced()) { it },
            ) {
            Column(
                modifier = Modifier
                    .then(if (compact) Modifier.fillMaxWidth() else Modifier.width(330.dp))
                    .fillMaxHeight()
                    .padding(horizontal = 12.dp)
                    .card(RoundedCornerShape(28.dp), colors.card)
                    .pointerInput(Unit) { detectTapGestures { } }
                    .padding(16.dp),
                verticalArrangement = spacedBy(12.dp),
            ) {
                if (selectedNode != null && !forceShowCatalog) {
                    NodeInspectorPanel(
                        node = selectedNode,
                        connectedEdges = graph.edges.filter { it.fromNode == selectedNode.id || it.toNode == selectedNode.id },
                        onClose = { selectedNodeId = null },
                        onUpdateNode = { updated ->
                            commitGraph(graph.copy(nodes = graph.nodes.map { if (it.id == updated.id) updated else it }))
                        },
                        onRequestRemovePort = { port ->
                            val hasLinks = graph.edges.any {
                                (it.fromNode == selectedNode.id && it.fromPort == port.id) ||
                                    (it.toNode == selectedNode.id && it.toPort == port.id)
                            }
                            if (hasLinks) {
                                pendingPortRemoval = selectedNode.id to port
                            } else {
                                val cleaned = selectedNode.copy(
                                    inputs = selectedNode.inputs.filterNot { it.id == port.id },
                                    outputs = selectedNode.outputs.filterNot { it.id == port.id },
                                )
                                commitGraph(graph.copy(nodes = graph.nodes.map { if (it.id == cleaned.id) cleaned else it }))
                            }
                        },
                        onDeleteEdge = { edgeId ->
                            commitGraph(graph.copy(edges = graph.edges.filterNot { it.id == edgeId }))
                        },
                        onDeleteNode = {
                            commitGraph(
                                graph.copy(
                                    nodes = graph.nodes.filterNot { it.id == selectedNode.id },
                                    edges = graph.edges.filterNot { it.fromNode == selectedNode.id || it.toNode == selectedNode.id },
                                ),
                            )
                            selectedNodeId = null
                        },
                    )
                } else {
                    ModelLibraryPanel(
                        availableModels = availableModels,
                        savedPipelines = savedPipelines,
                        onAddModelNode = { m ->
                            addNodeToCanvas("model", m.displayName, m.id, m.displayName, m.task)
                        },
                        onAddUtilityNode = { kind, title ->
                            addNodeToCanvas(kind, title, null, null, "text-generation")
                        },
                        onLoadSavedPipeline = { rec ->
                            runCatching {
                                kotlinx.serialization.json.Json { ignoreUnknownKeys = true }
                                    .decodeFromString<PipelineGraph>(rec.graphJson)
                            }.onSuccess { loaded ->
                                commitGraph(loaded)
                                panelOpen = false
                                selectedNodeId = null
                            }
                        },
                    )
                }
            }
        }
    }

    }
    }

    // Предупреждение при удалении связанного порта (док. 05, §5.2)
    pendingPortRemoval?.let { (nodeId, port) ->
        VetroAlertDialog(
            onDismissRequest = { pendingPortRemoval = null },
            containerColor = colors.surfaceRaised,
            title = { Text("Удалить связанный порт «${port.name}»?", color = colors.textPrimary) },
            text = {
                Text(
                    "Этот порт участвует в активных соединениях графа. Его удаление также разорвёт все привязанные линии. Действие можно откатить через Undo.",
                    color = colors.textSecondary,
                    fontSize = 13.sp,
                )
            },
            confirmButton = {
                MotionButton(
                    onClick = {
                        val nextNodes = graph.nodes.map { n ->
                            if (n.id == nodeId) {
                                n.copy(
                                    inputs = n.inputs.filterNot { it.id == port.id },
                                    outputs = n.outputs.filterNot { it.id == port.id },
                                )
                            } else n
                        }
                        val nextEdges = graph.edges.filterNot {
                            (it.fromNode == nodeId && it.fromPort == port.id) ||
                                (it.toNode == nodeId && it.toPort == port.id)
                        }
                        commitGraph(graph.copy(nodes = nextNodes, edges = nextEdges))
                        pendingPortRemoval = null
                    },
                    colors = ButtonDefaults.buttonColors(containerColor = colors.dangerActionFill, contentColor = colors.onDangerAction),
                ) {
                    Text("Удалить порт и связи")
                }
            },
            dismissButton = {
                MotionTextButton(onClick = { pendingPortRemoval = null }) {
                    Text("Отмена", color = colors.textSecondary)
                }
            },
        )
    }
}

private fun androidx.compose.ui.graphics.drawscope.DrawScope.drawBezierWire(
    p1: Offset,
    p2: Offset,
    color: Color,
) {
    val dx = ((p2.x - p1.x) * 0.5f).coerceIn(50f, 220f)
    val path = Path().apply {
        moveTo(p1.x, p1.y)
        cubicTo(p1.x + dx, p1.y, p2.x - dx, p2.y, p2.x, p2.y)
    }
    drawPath(path = path, color = color, style = Stroke(width = 2.6f))
}

@Composable
private fun PipelineNodeBlock(
    node: PipelineNode,
    selected: Boolean,
    runResult: NodeExecutionResult?,
    zoom: Float,
    modifier: Modifier,
    onSelect: () -> Unit,
    onDragDelta: (Offset) -> Unit,
    onStartConnectFromOutput: (PortSpec) -> Unit,
    onDragConnectDelta: (Offset) -> Unit,
    onFinishConnectDrag: () -> Unit,
    onTapInputPort: (PortSpec) -> Unit,
) {
    val tones = LocalDesignTones.current.takeIf { isNext }
    val borderColor = if (tones != null) when {
        runResult?.status == "failed" -> tones.signal
        selected -> tones.main[90]
        else -> tones.hairline
    } else when {
        runResult?.status == "failed" -> Color(0xFFFF5A52)
        runResult?.status == "completed" -> Color(0xFF47C97B)
        selected -> Color(0xFFF16001)
        else -> Color(0x33FFFFFF)
    }

    val rowCount = maxOf(node.inputs.size, node.outputs.size, 1)

    Column(
        modifier = modifier
            .width((NODE_WIDTH_DP * zoom).dp)
            .card(RoundedCornerShape(12.dp), tones?.panel?.copy(alpha = .94f) ?: Color(0xFF171719))
            .border(if (selected) 2.dp else 1.dp, borderColor, RoundedCornerShape(12.dp))
            .pointerInput(node.id) {
                detectTapGestures(onTap = { onSelect() })
            }
            .pointerInput(node.id) {
                detectDragGestures(
                    onDragStart = { onSelect() },
                    onDrag = { change, dragAmount ->
                        change.consume()
                        onDragDelta(dragAmount)
                    },
                )
            },
    ) {
        // Заголовок ноды
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(NODE_HEADER_DP.dp)
                .background(tones?.idle ?: Color(0xFF222226))
                .padding(horizontal = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = node.title,
                    color = tones?.ink ?: Color(0xFFF9F9F9),
                    fontSize = 13.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = node.modelName ?: node.kind.uppercase(),
                    color = tones?.inkSoft ?: Color(0xFF9A9AA0),
                    fontSize = 10.sp,
                    maxLines = 1,
                )
            }
            if (runResult != null && tones != null) {
                val failed = runResult.status != "completed"
                Icon(if (failed) MindIcons.Close else MindIcons.Check, if (failed) "Ошибка" else "Выполнено", Modifier.size(16.dp), if (failed) tones.signal else tones.ink)
            } else if (runResult != null) {
                Box(
                    modifier = Modifier
                        .size(8.dp)
                        .clip(CircleShape)
                        .background(if (runResult.status == "completed") Color(0xFF47C97B) else Color(0xFFFF5A52)),
                )
            }
        }

        // Кружки портов прямо на блоке (док. 05, §5.2)
        Column(modifier = Modifier.fillMaxWidth().padding(vertical = 6.dp)) {
            for (i in 0 until rowCount) {
                val inp = node.inputs.getOrNull(i)
                val out = node.outputs.getOrNull(i)
                Row(
                    modifier = Modifier.fillMaxWidth().height(PORT_ROW_DP.dp).padding(horizontal = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    if (inp != null) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = spacedBy(6.dp),
                            modifier = Modifier.vetroClickable(RoundedCornerShape(12.dp)) { onTapInputPort(inp) },
                        ) {
                            Box(
                                modifier = Modifier
                                    .size(12.dp)
                                    .clip(CircleShape)
                                    .background(portColor(inp.dataType, tones))
                                    .border(1.5.dp, tones?.panel ?: Color.White.copy(alpha = 0.8f), CircleShape),
                            )
                            Text("${inp.name} (${inp.dataType})", color = tones?.inkSoft ?: Color(0xFFCCCCCC), fontSize = 11.sp)
                        }
                    } else {
                        Spacer(Modifier.width(1.dp))
                    }

                    if (out != null) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = spacedBy(6.dp),
                            modifier = Modifier.pointerInput(node.id, out.id) {
                                detectDragGestures(
                                    onDragStart = { onStartConnectFromOutput(out) },
                                    onDrag = { change, dragAmount ->
                                        change.consume()
                                        onDragConnectDelta(dragAmount)
                                    },
                                    onDragEnd = { onFinishConnectDrag() },
                                    onDragCancel = { onFinishConnectDrag() },
                                )
                            }.vetroClickable(RoundedCornerShape(12.dp)) { onStartConnectFromOutput(out) },
                        ) {
                            Text("${out.name} (${out.dataType})", color = tones?.inkSoft ?: Color(0xFFCCCCCC), fontSize = 11.sp)
                            Box(
                                modifier = Modifier
                                    .size(12.dp)
                                    .clip(CircleShape)
                                    .background(portColor(out.dataType, tones))
                                    .border(1.5.dp, tones?.panel ?: Color.White.copy(alpha = 0.8f), CircleShape),
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ColumnScope.ModelLibraryPanel(
    availableModels: List<ModelRecord>,
    savedPipelines: List<PipelineRecord>,
    onAddModelNode: (ModelRecord) -> Unit,
    onAddUtilityNode: (kind: String, title: String) -> Unit,
    onLoadSavedPipeline: (PipelineRecord) -> Unit,
) {
    val colors = LocalVetroColors.current
    Text("Библиотека моделей", color = colors.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
    Text(
        "Коснитесь модели или узла, чтобы добавить их на холст.",
        color = colors.textSecondary,
        fontSize = 12.sp,
        lineHeight = 17.sp,
    )

    LazyColumn(
        modifier = Modifier.weight(1f), contentPadding = PaddingValues(bottom = 102.dp),
        verticalArrangement = spacedBy(8.dp),
    ) {
        item {
            Text("Базовые узлы", color = colors.textMuted, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
        }
        item {
            Row(horizontalArrangement = spacedBy(6.dp)) {
                UtilityBlockChip("Вход", Modifier.weight(1f)) { onAddUtilityNode("input", "Входной запрос") }
                UtilityBlockChip("Трансформ", Modifier.weight(1f)) { onAddUtilityNode("transform", "Склейка / Шаблон") }
                UtilityBlockChip("Выход", Modifier.weight(1f)) { onAddUtilityNode("output", "Итоговый артефакт") }
            }
        }

        item {
            Spacer(Modifier.height(6.dp))
            Text("Модели пользователя (${availableModels.size})", color = colors.textMuted, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
        }

        if (availableModels.isEmpty()) {
            item {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(24.dp))
                        .background(colors.surfaceRaised)
                        .padding(12.dp),
                    verticalArrangement = spacedBy(6.dp),
                ) {
                    Text("Реестр моделей пока пуст", color = colors.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                    Text(
                        "Скачайте или импортируйте модель во вкладке «Модели», либо добавьте демонстрационную модельную ноду для проектирования схемы.",
                        color = colors.textSecondary,
                        fontSize = 12.sp,
                    )
                    MotionOutlinedButton(
                        onClick = { onAddUtilityNode("model", "LLM (Планировщик)") },
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text("+ Добавить модельную ноду", fontSize = 12.sp)
                    }
                }
            }
        } else {
            items(availableModels, key = { it.id }) { m ->
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(24.dp))
                        .background(if (isNext) colors.inset else colors.surfaceRaised)
                        .then(if (isNext) Modifier else Modifier.border(1.dp, colors.divider, RoundedCornerShape(24.dp)))
                        .vetroClickable(RoundedCornerShape(if (isNext) 24.dp else 12.dp)) { onAddModelNode(m) }
                        .padding(12.dp),
                    verticalArrangement = spacedBy(3.dp),
                ) {
                    Text(m.displayName, color = colors.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                    Text("${m.task} · ${m.format.uppercase()} ${m.quantization ?: ""}", color = colors.textMuted, fontSize = 11.sp)
                }
            }
        }

        if (savedPipelines.isNotEmpty()) {
            item {
                Spacer(Modifier.height(8.dp))
                Text("Сохранённые пайплайны", color = colors.textMuted, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
            }
            items(savedPipelines, key = { it.id }) { p ->
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(22.dp))
                        .background(if (isNext) colors.inset else colors.surfaceRaised)
                        .vetroClickable(RoundedCornerShape(if (isNext) 24.dp else 12.dp)) { onLoadSavedPipeline(p) }
                        .padding(10.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(p.name, color = colors.textPrimary, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Icon(Icons.Outlined.OpenInNew, contentDescription = null, tint = colors.textMuted, modifier = Modifier.size(15.dp))
                }
            }
        }
    }
}

@Composable
private fun UtilityBlockChip(label: String, modifier: Modifier, onClick: () -> Unit) {
    val colors = LocalVetroColors.current
    Box(
        modifier = modifier
            .clip(RoundedCornerShape(50))
            .background(if (isNext) colors.control else colors.card)
            .then(if (isNext) Modifier else Modifier.border(1.dp, colors.rim, RoundedCornerShape(50)))
            .vetroClickable(RoundedCornerShape(50), onClick = onClick)
            .padding(vertical = 14.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(if (isNext) label else "+ $label", color = colors.textPrimary, fontSize = 11.sp, fontWeight = FontWeight.Medium)
    }
}

@Composable
private fun ColumnScope.NodeInspectorPanel(
    node: PipelineNode,
    connectedEdges: List<PipelineEdge>,
    onClose: () -> Unit,
    onUpdateNode: (PipelineNode) -> Unit,
    onRequestRemovePort: (PortSpec) -> Unit,
    onDeleteEdge: (String) -> Unit,
    onDeleteNode: () -> Unit,
) {
    val colors = LocalVetroColors.current
    var newPortName by remember(node.id) { mutableStateOf("") }
    var newPortType by remember(node.id) { mutableStateOf("text") }
    var newPortIsOutput by remember(node.id) { mutableStateOf(false) }

    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text("Инспектор ноды", color = colors.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
        MotionIconButton(onClick = onClose, modifier = Modifier.size(28.dp)) {
            Icon(MindIcons.Close, contentDescription = "Закрыть инспектор", tint = colors.textSecondary)
        }
    }

    LazyColumn(
        modifier = Modifier.weight(1f), contentPadding = PaddingValues(bottom = 102.dp),
        verticalArrangement = spacedBy(10.dp),
    ) {
        item {
            ai.vetro.ui.components.SpringyOutlinedField(
                value = node.title,
                onValueChange = { onUpdateNode(node.copy(title = it)) },
                label = { Text("Название ноды") },
                modifier = Modifier.fillMaxWidth(),
                singleLine = true,
            )
        }

        item {
            ai.vetro.ui.components.SpringyOutlinedField(
                value = node.taskPrompt,
                onValueChange = { onUpdateNode(node.copy(taskPrompt = it)) },
                label = { Text("Задача / шаблон промпта ({{port}})") },
                modifier = Modifier.fillMaxWidth(),
                minLines = 3,
                maxLines = 6,
            )
        }

        item {
            Text("Входные порты (${node.inputs.size})", color = colors.textMuted, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
        }
        items(node.inputs, key = { it.id }) { p ->
            PortRowEditor(port = p, onRemove = { onRequestRemovePort(p) })
        }

        item {
            Text("Выходные порты (${node.outputs.size})", color = colors.textMuted, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
        }
        items(node.outputs, key = { it.id }) { p ->
            PortRowEditor(port = p, onRemove = { onRequestRemovePort(p) })
        }

        item {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(24.dp))
                    .background(if (isNext) colors.inset else colors.surfaceRaised)
                    .padding(10.dp),
                verticalArrangement = spacedBy(8.dp),
            ) {
                Text("Добавить именованный порт", color = colors.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.Medium)
                ai.vetro.ui.components.SpringyOutlinedField(
                    value = newPortName,
                    onValueChange = { newPortName = it },
                    placeholder = { Text("напр. character_prompts") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                Row(horizontalArrangement = spacedBy(6.dp)) {
                    ai.vetro.ui.components.SelectionPill(
                        selected = !newPortIsOutput,
                        onClick = { newPortIsOutput = false },
                        label = { Text("Вход", fontSize = 11.sp) },
                    )
                    ai.vetro.ui.components.SelectionPill(
                        selected = newPortIsOutput,
                        onClick = { newPortIsOutput = true },
                        label = { Text("Выход", fontSize = 11.sp) },
                    )
                }
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = spacedBy(4.dp)) {
                    PORT_TYPES.take(5).forEach { t ->
                        ai.vetro.ui.components.SelectionPill(
                            selected = newPortType == t,
                            onClick = { newPortType = t },
                            label = { Text(t, fontSize = 10.sp) },
                        )
                    }
                }
                MotionButton(
                    enabled = newPortName.isNotBlank(),
                    onClick = {
                        val spec = PortSpec(
                            id = "${node.id}_${if (newPortIsOutput) "out" else "in"}_${System.currentTimeMillis()}",
                            name = newPortName.trim(),
                            dataType = newPortType,
                            required = false,
                        )
                        val updated = if (newPortIsOutput) {
                            node.copy(outputs = node.outputs + spec)
                        } else {
                            node.copy(inputs = node.inputs + spec)
                        }
                        onUpdateNode(updated)
                        newPortName = ""
                    },
                    colors = if (isNext) ButtonDefaults.buttonColors(colors.fillSelected, colors.textPrimary)
                        else ButtonDefaults.buttonColors(containerColor = colors.actionFill, contentColor = colors.onActionFill),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(if (isNext) "Добавить порт" else "+ Добавить порт", fontSize = 12.sp)
                }
            }
        }

        if (connectedEdges.isNotEmpty()) {
            item {
                Text("Активные связи (${connectedEdges.size})", color = colors.textMuted, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
            }
            items(connectedEdges, key = { it.id }) { e ->
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(22.dp))
                        .background(if (isNext) colors.inset else colors.surfaceRaised)
                        .padding(horizontal = 10.dp, vertical = 6.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("${e.fromNode} → ${e.toNode} (${e.selector})", color = colors.textSecondary, fontSize = 11.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                    MotionIconButton(onClick = { onDeleteEdge(e.id) }, modifier = Modifier.size(22.dp)) {
                        Icon(Icons.Outlined.LinkOff, contentDescription = "Разорвать", tint = colors.textMuted, modifier = Modifier.size(14.dp))
                    }
                }
            }
        }

        item {
            MotionOutlinedButton(
                onClick = onDeleteNode,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Icon(MindIcons.Trash, contentDescription = null, tint = colors.onDanger, modifier = Modifier.size(16.dp))
                Spacer(Modifier.width(6.dp))
                Text("Удалить ноду", color = colors.onDanger, fontSize = 12.sp)
            }
        }
    }
}

@Composable
private fun PortRowEditor(port: PortSpec, onRemove: () -> Unit) {
    val colors = LocalVetroColors.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(22.dp))
            .background(if (isNext) colors.inset else colors.surfaceRaised)
            .padding(horizontal = 10.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(8.dp)) {
            Box(Modifier.size(10.dp).clip(CircleShape).background(portColor(port.dataType, LocalDesignTones.current.takeIf { isNext })))
            Text(port.name, color = colors.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.Medium)
            Text(port.dataType, color = colors.textMuted, fontSize = 11.sp)
        }
        MotionIconButton(onClick = onRemove, modifier = Modifier.size(22.dp)) {
            Icon(MindIcons.Close, contentDescription = "Удалить порт", tint = colors.textMuted, modifier = Modifier.size(14.dp))
        }
    }
}
