package ai.vetro.ui.screens

import ai.vetro.AppMeta
import ai.vetro.ToolKind
import ai.vetro.copyToClipboard
import ai.vetro.model.ChatMessageRecord
import ai.vetro.model.ChatSession
import ai.vetro.model.RunningModelInfo
import ai.vetro.model.cloudName
import ai.vetro.model.isRemoteGpu
import ai.vetro.ui.components.VetroGlassPopover
import ai.vetro.ui.components.VetroIconAction
import ai.vetro.ui.components.VetroMessageRenderer
import ai.vetro.ui.components.VetroSectionLabel
import ai.vetro.ui.components.VetroStatusPill
import ai.vetro.ui.components.VetroSurfaceCard
import ai.vetro.ui.glass.GlassSurfaceKind
import ai.vetro.ui.glass.VetroBackdropState
import ai.vetro.ui.glass.rememberVetroBackdrop
import ai.vetro.ui.glass.vetroFrostedGlass
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.theme.VetroRadii
import ai.vetro.ui.theme.VetroStack
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.VolumeUp
import androidx.compose.material.icons.automirrored.rounded.Send
import androidx.compose.material.icons.outlined.*
import androidx.compose.material.icons.rounded.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex

/**
 * Vetro Fixik–inspired Chat Screen for Vetro Mind:
 * - Centered editorial reading column (maxWidth 780dp) over the atmospheric canvas
 * - Calm welcome card with 3 interactive starter rows + chevrons when empty
 * - Neutral Vetro Fixik user & assistant bubbles with 1px hairline rim, leading avatar, copy & TTS actions
 * - Floating frosted glass composer dock (24dp continuous corners) with size-morphed model selector popover,
 *   generation parameters popover, tools/modules integration, and circular Vetro Azure send/stop button.
 */
@Composable
internal fun ChatScreen(
    toolsEnabled: Boolean,
    onPlanTool: (suspend (String) -> String)?,
    onSaveTool: suspend (String) -> Unit,
    chats: List<ChatSession>,
    selectedChatId: String?,
    messages: List<ChatMessageRecord>,
    streamingReply: String,
    isStreaming: Boolean,
    onStopGeneration: (() -> Unit)?,
    runningModels: List<RunningModelInfo>,
    selectedModelId: String?,
    onSelectModel: (String) -> Unit,
    onCreateChat: () -> Unit,
    onSelectChat: (String) -> Unit,
    onDeleteChat: (String) -> Unit,
    onSendMessage: (text: String, temperature: Float, topP: Float, maxTokens: Int) -> Unit,
    onInsertRendererDemo: () -> Unit,
    modulesSheet: (@Composable (close: () -> Unit, insert: (String) -> Unit) -> Unit)? = null,
    onSpeakMessage: ((String) -> Unit)? = null,
    backdrop: VetroBackdropState = rememberVetroBackdrop(),
    compactMode: Boolean = false,
    onOpenModels: (() -> Unit)? = null,
) {
    val colors = LocalVetroColors.current
    val strings = vetroStrings()
    val density = LocalDensity.current
    val hairline = with(density) { 1f.toDp() }

    val cloudProvider = selectedModelId
        ?.substringBefore(':')
        ?.takeIf { it in listOf("vast", "runpod", "tpu", "colab") }
        ?.let(::cloudName)

    var inputText by remember { mutableStateOf("") }
    var temperature by remember { mutableStateOf(0.7f) }
    var topP by remember { mutableStateOf(0.9f) }
    var maxTokens by remember { mutableStateOf(2048) }

    var showModelPopover by remember { mutableStateOf(false) }
    var showParamsPopover by remember { mutableStateOf(false) }
    var showHistorySheet by remember { mutableStateOf(false) }
    var showToolsChooser by remember { mutableStateOf(false) }
    var showModulesSheet by remember { mutableStateOf(false) }
    var activeTool by remember { mutableStateOf<ToolKind?>(null) }

    val listState = rememberLazyListState()
    LaunchedEffect(messages.size, streamingReply.length) {
        val target = messages.size + if (streamingReply.isNotEmpty() || isStreaming) 1 else 0
        if (target > 0) {
            runCatching { listState.animateScrollToItem(target - 1) }
        }
    }

    val activeModelLabel = remember(selectedModelId, runningModels, cloudProvider) {
        val running = runningModels.firstOrNull { it.modelId == selectedModelId }
        when {
            running != null -> running.modelName
            cloudProvider != null -> "$cloudProvider · ${selectedModelId.substringAfter(':')}"
            selectedModelId != null -> selectedModelId
            else -> null
        }
    }

    fun submitInput() {
        val text = inputText.trim()
        if (text.isEmpty() || isStreaming) return
        inputText = ""
        onSendMessage(text, temperature, topP, maxTokens)
    }

    // Sub-sheets
    if (showModulesSheet && modulesSheet != null) {
        modulesSheet({ showModulesSheet = false }) { inserted ->
            inputText = if (inputText.isBlank()) inserted else "$inputText\n\n$inserted"
        }
    }
    if (showToolsChooser) {
        CollectionSheet(strings.quickTools, { showToolsChooser = false }) {
            ToolChoices { kind ->
                showToolsChooser = false
                activeTool = kind
            }
        }
    }
    activeTool?.let { kind ->
        ToolSheet(
            kind = kind,
            initial = inputText,
            generate = onPlanTool,
            close = { activeTool = null },
            insert = { inserted -> inputText = if (inputText.isBlank()) inserted else "$inputText\n\n$inserted" },
            save = onSaveTool,
        )
    }
    if (showHistorySheet) {
        CollectionSheet(strings.navChat, { showHistorySheet = false }) {
            VetroSurfaceCard(contentPadding = PaddingValues(8.dp)) {
                if (chats.isEmpty()) {
                    Text(
                        strings.noChatsYet,
                        color = colors.textMuted,
                        fontSize = 13.sp,
                        modifier = Modifier.padding(12.dp),
                    )
                } else {
                    chats.forEach { session ->
                        val isSelected = session.id == selectedChatId
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(VetroRadii.Row))
                                .background(if (isSelected) colors.fillSelected else Color.Transparent)
                                .vetroClickable(
                                    shape = RoundedCornerShape(VetroRadii.Row),
                                    hoverColor = colors.fillHover,
                                    pressColor = colors.fillPressed,
                                    onClick = {
                                        onSelectChat(session.id)
                                        showHistorySheet = false
                                    },
                                )
                                .padding(horizontal = 12.dp, vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = session.title.ifBlank { strings.newChat },
                                color = colors.textPrimary,
                                fontSize = 14.sp,
                                fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Normal,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f),
                            )
                            VetroIconAction(
                                icon = Icons.Outlined.DeleteOutline,
                                contentDescription = strings.deleteChat,
                                size = 30.dp,
                                iconSize = 16.dp,
                                onClick = { onDeleteChat(session.id) },
                            )
                        }
                    }
                }
            }
        }
    }

    Box(modifier = Modifier.fillMaxSize()) {
        // 1) Conversation timeline or Vetro Fixik welcome empty state
        val bottomClearance = if (compactMode) 168.dp else 112.dp
        val topClearance = if (compactMode) 72.dp else 20.dp

        if (messages.isEmpty() && streamingReply.isEmpty() && !isStreaming) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .verticalScroll(rememberScrollState())
                    .padding(start = 20.dp, end = 20.dp, top = topClearance, bottom = bottomClearance),
                contentAlignment = Alignment.Center,
            ) {
                VetroWelcomeCard(
                    activeModelLabel = activeModelLabel,
                    onPickStarter = { prompt ->
                        if (selectedModelId != null) {
                            onSendMessage(prompt, temperature, topP, maxTokens)
                        } else {
                            inputText = prompt
                        }
                    },
                    onOpenModels = onOpenModels,
                )
            }
        } else {
            LazyColumn(
                state = listState,
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(
                    start = if (compactMode) 14.dp else 28.dp,
                    end = if (compactMode) 14.dp else 28.dp,
                    top = topClearance,
                    bottom = bottomClearance,
                ),
                verticalArrangement = Arrangement.spacedBy(14.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                items(messages, key = { it.id }) { msg ->
                    Box(modifier = Modifier.widthIn(max = 780.dp).fillMaxWidth()) {
                        if (msg.role == "user") {
                            VetroUserBubble(text = msg.content)
                        } else {
                            VetroAssistantBubble(
                                text = msg.content,
                                isStreaming = false,
                                onSpeak = onSpeakMessage,
                            )
                        }
                    }
                }
                if (isStreaming || streamingReply.isNotEmpty()) {
                    item(key = "__streaming__") {
                        Box(modifier = Modifier.widthIn(max = 780.dp).fillMaxWidth()) {
                            VetroAssistantBubble(
                                text = streamingReply,
                                isStreaming = isStreaming,
                                onSpeak = null,
                            )
                        }
                    }
                }
            }
        }

        // Invisible scrim for size-morphed popovers (drawn inside screen, never separate window!)
        if (showModelPopover || showParamsPopover) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .zIndex(VetroStack.Dropdown - 1f)
                    .clickable(
                        interactionSource = remember { MutableInteractionSource() },
                        indication = null,
                    ) {
                        showModelPopover = false
                        showParamsPopover = false
                    }
            )
        }

        // 2) Size-morphed Frosted Glass Model Picker Popover (Pattern B from Vetro Modules)
        val modelPopoverHeight = ((runningModels.size.coerceAtLeast(1) + 1) * 46 + 24).coerceIn(120, 320).dp
        VetroGlassPopover(
            expanded = showModelPopover,
            backdrop = backdrop,
            width = 284.dp,
            height = modelPopoverHeight,
            anchorAlignment = Alignment.BottomStart,
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .widthIn(max = 740.dp)
                .fillMaxWidth()
                .padding(
                    start = if (compactMode) 14.dp else 24.dp,
                    bottom = if (compactMode) 150.dp else 84.dp,
                )
                .wrapContentWidth(Alignment.Start)
                .zIndex(VetroStack.Popover),
        ) { progress ->
            val rowAlpha = ((progress - 0.15f) / 0.45f).coerceIn(0f, 1f)
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(horizontal = 8.dp),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = strings.modelPickerTitle,
                    color = colors.textMuted.copy(alpha = rowAlpha),
                    fontSize = 11.sp,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                )
                if (runningModels.isEmpty()) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(10.dp))
                            .vetroClickable(
                                shape = RoundedCornerShape(10.dp),
                                hoverColor = colors.fillHover,
                                pressColor = colors.fillPressed,
                                onClick = {
                                    showModelPopover = false
                                    onOpenModels?.invoke()
                                },
                            )
                            .padding(horizontal = 10.dp, vertical = 10.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            strings.noActiveModel,
                            color = colors.textSecondary.copy(alpha = rowAlpha),
                            fontSize = 13.sp,
                        )
                        if (onOpenModels != null) {
                            Text(
                                strings.openModelsHub,
                                color = colors.accentText.copy(alpha = rowAlpha),
                                fontSize = 12.sp,
                                fontWeight = FontWeight.SemiBold,
                            )
                        }
                    }
                } else {
                    runningModels.forEach { m ->
                        val isPicked = m.modelId == selectedModelId
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(10.dp))
                                .background(if (isPicked) colors.fillSelected else Color.Transparent)
                                .vetroClickable(
                                    shape = RoundedCornerShape(10.dp),
                                    hoverColor = colors.fillHover,
                                    pressColor = colors.fillPressed,
                                    onClick = {
                                        onSelectModel(m.modelId)
                                        showModelPopover = false
                                    },
                                )
                                .padding(horizontal = 10.dp, vertical = 9.dp),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(
                                imageVector = if (m.isRemoteGpu) Icons.Rounded.Cloud else Icons.Rounded.Memory,
                                contentDescription = null,
                                tint = (if (isPicked) colors.accentText else colors.textSecondary).copy(alpha = rowAlpha),
                                modifier = Modifier.size(16.dp),
                            )
                            Text(
                                text = m.modelName,
                                color = colors.textPrimary.copy(alpha = rowAlpha),
                                fontSize = 13.sp,
                                fontWeight = if (isPicked) FontWeight.SemiBold else FontWeight.Normal,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f),
                            )
                            if (isPicked) {
                                Icon(
                                    Icons.Rounded.Check,
                                    null,
                                    tint = colors.accentText.copy(alpha = rowAlpha),
                                    modifier = Modifier.size(15.dp),
                                )
                            }
                        }
                    }
                }
            }
        }

        // 3) Size-morphed Generation Parameters Popover
        VetroGlassPopover(
            expanded = showParamsPopover,
            backdrop = backdrop,
            width = 290.dp,
            height = 228.dp,
            anchorAlignment = Alignment.BottomStart,
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .widthIn(max = 740.dp)
                .fillMaxWidth()
                .padding(
                    start = if (compactMode) 14.dp else 24.dp,
                    bottom = if (compactMode) 150.dp else 84.dp,
                )
                .wrapContentWidth(Alignment.Start)
                .zIndex(VetroStack.Popover),
        ) { progress ->
            val a = ((progress - 0.15f) / 0.45f).coerceIn(0f, 1f)
            Column(
                modifier = Modifier.fillMaxSize().padding(horizontal = 14.dp, vertical = 6.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    Text("Temperature", color = colors.textPrimary.copy(alpha = a), fontSize = 12.sp, fontWeight = FontWeight.Medium)
                    Text("%.2f".format(temperature), color = colors.accentText.copy(alpha = a), fontSize = 12.sp, style = TextStyle(fontFeatureSettings = "tnum"))
                }
                Slider(value = temperature, onValueChange = { temperature = it }, valueRange = 0f..1.5f)
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    Text("Top-P", color = colors.textPrimary.copy(alpha = a), fontSize = 12.sp, fontWeight = FontWeight.Medium)
                    Text("%.2f".format(topP), color = colors.accentText.copy(alpha = a), fontSize = 12.sp, style = TextStyle(fontFeatureSettings = "tnum"))
                }
                Slider(value = topP, onValueChange = { topP = it }, valueRange = 0.1f..1f)
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    Text("Max Tokens", color = colors.textPrimary.copy(alpha = a), fontSize = 12.sp, fontWeight = FontWeight.Medium)
                    Text("$maxTokens", color = colors.accentText.copy(alpha = a), fontSize = 12.sp, style = TextStyle(fontFeatureSettings = "tnum"))
                }
            }
        }

        // 4) Floating Frosted Glass Composer Dock (Vetro Fixik §9.12 — 2-row on phones, 1-row on desktop)
        val composerShape = RoundedCornerShape(VetroRadii.Composer)
        val composerBottomPadding = if (compactMode) 82.dp else 16.dp
        val canSend = inputText.isNotBlank() && !isStreaming
        val btnFill = when {
            isStreaming -> colors.dangerActionFill
            canSend -> colors.accent
            else -> colors.accent.copy(alpha = 0.28f)
        }
        val pillShape = RoundedCornerShape(VetroRadii.Control)

        Box(
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .fillMaxWidth()
                .padding(horizontal = if (compactMode) 12.dp else 24.dp)
                .padding(bottom = composerBottomPadding)
                .zIndex(VetroStack.Dock),
            contentAlignment = Alignment.Center,
        ) {
            if (compactMode) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .vetroFrostedGlass(backdrop, composerShape, GlassSurfaceKind.Dock, colors.isDark)
                        .padding(horizontal = 10.dp, vertical = 8.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Box(
                            modifier = Modifier
                                .weight(1f)
                                .padding(horizontal = 6.dp, vertical = 4.dp),
                            contentAlignment = Alignment.CenterStart,
                        ) {
                            if (inputText.isEmpty()) {
                                Text(
                                    text = strings.composerPlaceholder,
                                    color = colors.textMuted,
                                    fontSize = 14.sp,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                            BasicTextField(
                                value = inputText,
                                onValueChange = { inputText = it },
                                textStyle = TextStyle(
                                    color = colors.textPrimary,
                                    fontSize = 14.sp,
                                    lineHeight = 20.sp,
                                ),
                                cursorBrush = SolidColor(colors.accentText),
                                maxLines = 4,
                                modifier = Modifier.fillMaxWidth(),
                            )
                        }
                        Box(
                            modifier = Modifier
                                .size(38.dp)
                                .clip(CircleShape)
                                .background(btnFill, CircleShape)
                                .vetroClickable(
                                    shape = CircleShape,
                                    hoverColor = Color.White.copy(alpha = 0.12f),
                                    pressColor = Color.White.copy(alpha = 0.20f),
                                    pressedScale = 0.90f,
                                    enabled = isStreaming || canSend,
                                    onClick = {
                                        if (isStreaming) onStopGeneration?.invoke()
                                        else submitInput()
                                    },
                                ),
                            contentAlignment = Alignment.Center,
                        ) {
                            Icon(
                                imageVector = if (isStreaming) Icons.Rounded.Stop else Icons.AutoMirrored.Rounded.Send,
                                contentDescription = if (isStreaming) strings.sendingStop else strings.composerPlaceholder,
                                tint = (if (isStreaming) Color.White else colors.textOnAccent).copy(alpha = if (isStreaming || canSend) 1f else 0.55f),
                                modifier = Modifier.size(18.dp),
                            )
                        }
                    }

                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Row(
                            modifier = Modifier
                                .height(30.dp)
                                .clip(pillShape)
                                .background(if (showModelPopover) colors.fillSelected else colors.inset, pillShape)
                                .border(hairline, colors.rim, pillShape)
                                .vetroClickable(
                                    shape = pillShape,
                                    hoverColor = colors.fillHover,
                                    pressColor = colors.fillPressed,
                                    onClick = {
                                        showParamsPopover = false
                                        showModelPopover = !showModelPopover
                                    },
                                )
                                .padding(horizontal = 9.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(5.dp),
                        ) {
                            Box(
                                modifier = Modifier
                                    .size(6.dp)
                                    .clip(CircleShape)
                                    .background(if (activeModelLabel != null) colors.onSuccess else colors.textMuted)
                            )
                            Text(
                                text = activeModelLabel ?: strings.selectModel,
                                color = if (activeModelLabel != null) colors.textPrimary else colors.textSecondary,
                                fontSize = 12.sp,
                                fontWeight = FontWeight.Medium,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.widthIn(max = 160.dp),
                            )
                            Icon(Icons.Rounded.KeyboardArrowUp, null, tint = colors.textMuted, modifier = Modifier.size(14.dp))
                        }
                        Spacer(Modifier.weight(1f))
                        VetroIconAction(
                            icon = Icons.Rounded.History,
                            contentDescription = strings.chatsHistory,
                            size = 30.dp,
                            iconSize = 17.dp,
                            shape = CircleShape,
                            onClick = { showHistorySheet = true },
                        )
                        if (modulesSheet != null || toolsEnabled) {
                            VetroIconAction(
                                icon = Icons.Rounded.Extension,
                                contentDescription = strings.attachFiles,
                                size = 30.dp,
                                iconSize = 17.dp,
                                shape = CircleShape,
                                onClick = {
                                    if (modulesSheet != null) showModulesSheet = true
                                    else showToolsChooser = true
                                },
                            )
                        }
                        VetroIconAction(
                            icon = Icons.Rounded.Tune,
                            contentDescription = "Parameters",
                            size = 30.dp,
                            iconSize = 17.dp,
                            shape = CircleShape,
                            tint = if (showParamsPopover) colors.accentText else colors.textSecondary,
                            onClick = {
                                showModelPopover = false
                                showParamsPopover = !showParamsPopover
                            },
                        )
                    }
                }
            } else {
                Row(
                    modifier = Modifier
                        .widthIn(max = 740.dp)
                        .fillMaxWidth()
                        .vetroFrostedGlass(backdrop, composerShape, GlassSurfaceKind.Dock, colors.isDark)
                        .padding(horizontal = 8.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    if (modulesSheet != null || toolsEnabled) {
                        VetroIconAction(
                            icon = Icons.Rounded.Extension,
                            contentDescription = strings.attachFiles,
                            size = 34.dp,
                            iconSize = 18.dp,
                            shape = CircleShape,
                            onClick = {
                                if (modulesSheet != null) showModulesSheet = true
                                else showToolsChooser = true
                            },
                        )
                    }

                    VetroIconAction(
                        icon = Icons.Rounded.Tune,
                        contentDescription = "Parameters",
                        size = 34.dp,
                        iconSize = 18.dp,
                        shape = CircleShape,
                        tint = if (showParamsPopover) colors.accentText else colors.textSecondary,
                        onClick = {
                            showModelPopover = false
                            showParamsPopover = !showParamsPopover
                        },
                    )

                    Row(
                        modifier = Modifier
                            .height(32.dp)
                            .clip(pillShape)
                            .background(if (showModelPopover) colors.fillSelected else colors.inset, pillShape)
                            .border(hairline, colors.rim, pillShape)
                            .vetroClickable(
                                shape = pillShape,
                                hoverColor = colors.fillHover,
                                pressColor = colors.fillPressed,
                                onClick = {
                                    showParamsPopover = false
                                    showModelPopover = !showModelPopover
                                },
                            )
                            .padding(horizontal = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Box(
                            modifier = Modifier
                                .size(6.dp)
                                .clip(CircleShape)
                                .background(if (activeModelLabel != null) colors.onSuccess else colors.textMuted)
                        )
                        Text(
                            text = activeModelLabel ?: strings.selectModel,
                            color = if (activeModelLabel != null) colors.textPrimary else colors.textSecondary,
                            fontSize = 12.sp,
                            fontWeight = FontWeight.Medium,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.widthIn(max = 160.dp),
                        )
                        Icon(
                            imageVector = Icons.Rounded.KeyboardArrowUp,
                            contentDescription = null,
                            tint = colors.textMuted,
                            modifier = Modifier.size(15.dp),
                        )
                    }

                    Box(
                        modifier = Modifier
                            .weight(1f)
                            .padding(horizontal = 8.dp, vertical = 6.dp),
                        contentAlignment = Alignment.CenterStart,
                    ) {
                        if (inputText.isEmpty()) {
                            Text(
                                text = strings.composerPlaceholder,
                                color = colors.textMuted,
                                fontSize = 14.sp,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        BasicTextField(
                            value = inputText,
                            onValueChange = { inputText = it },
                            textStyle = TextStyle(
                                color = colors.textPrimary,
                                fontSize = 14.sp,
                                lineHeight = 20.sp,
                            ),
                            cursorBrush = SolidColor(colors.accentText),
                            maxLines = 5,
                            modifier = Modifier
                                .fillMaxWidth()
                                .onPreviewKeyEvent { ev ->
                                    if (ev.type == KeyEventType.KeyDown && ev.key == Key.Enter && !ev.isShiftPressed) {
                                        submitInput()
                                        true
                                    } else {
                                        false
                                    }
                                },
                        )
                    }

                    Box(
                        modifier = Modifier
                            .size(38.dp)
                            .clip(CircleShape)
                            .background(btnFill, CircleShape)
                            .vetroClickable(
                                shape = CircleShape,
                                hoverColor = Color.White.copy(alpha = 0.12f),
                                pressColor = Color.White.copy(alpha = 0.20f),
                                pressedScale = 0.90f,
                                enabled = isStreaming || canSend,
                                onClick = {
                                    if (isStreaming) onStopGeneration?.invoke()
                                    else submitInput()
                                },
                            ),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            imageVector = if (isStreaming) Icons.Rounded.Stop else Icons.AutoMirrored.Rounded.Send,
                            contentDescription = if (isStreaming) strings.sendingStop else strings.composerPlaceholder,
                            tint = Color.White.copy(alpha = if (isStreaming || canSend) 1f else 0.55f),
                            modifier = Modifier.size(18.dp),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun VetroWelcomeCard(
    activeModelLabel: String?,
    onPickStarter: (String) -> Unit,
    onOpenModels: (() -> Unit)?,
) {
    val colors = LocalVetroColors.current
    val strings = vetroStrings()

    VetroSurfaceCard(
        modifier = Modifier.widthIn(max = 520.dp).fillMaxWidth(),
        radius = VetroRadii.CardOuter,
        contentPadding = PaddingValues(26.dp),
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(
                    modifier = Modifier
                        .size(40.dp)
                        .clip(CircleShape)
                        .background(colors.accent),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(Icons.Rounded.AutoAwesome, null, tint = colors.textOnAccent, modifier = Modifier.size(20.dp))
                }
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = AppMeta.NAME,
                        color = colors.textPrimary,
                        fontSize = 15.sp,
                        fontWeight = FontWeight.SemiBold,
                    )
                    Text(
                        text = activeModelLabel ?: "${AppMeta.VERSION} · ${strings.welcomeSubtitle}",
                        color = colors.textMuted,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Medium,
                    )
                }
            }

            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(
                    text = strings.chatWelcomeHeadline,
                    color = colors.textPrimary,
                    fontSize = 21.sp,
                    fontWeight = FontWeight.SemiBold,
                )
                Text(
                    text = strings.chatWelcomeSubtitle,
                    color = colors.textSecondary,
                    fontSize = 13.sp,
                    lineHeight = 19.sp,
                )
            }

            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                VetroSectionLabel(strings.chatStarterHeading, modifier = Modifier.padding(bottom = 4.dp))
                StarterPromptRow(Icons.Rounded.Architecture, strings.chatStarter1) {
                    onPickStarter(strings.chatStarter1)
                }
                StarterPromptRow(Icons.Rounded.Code, strings.chatStarter2) {
                    onPickStarter(strings.chatStarter2)
                }
                StarterPromptRow(Icons.Rounded.Description, strings.chatStarter3) {
                    onPickStarter(strings.chatStarter3)
                }
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    modifier = Modifier.weight(1f),
                ) {
                    Icon(Icons.Outlined.Shield, null, tint = colors.textMuted, modifier = Modifier.size(14.dp))
                    Text(
                        text = strings.chatWelcomeFooter,
                        color = colors.textMuted,
                        fontSize = 11.sp,
                        lineHeight = 15.sp,
                    )
                }
                if (activeModelLabel == null && onOpenModels != null) {
                    Text(
                        text = strings.openModelsHub,
                        color = colors.accentText,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold,
                        modifier = Modifier
                            .clip(RoundedCornerShape(8.dp))
                            .vetroClickable(
                                shape = RoundedCornerShape(8.dp),
                                hoverColor = colors.fillHover,
                                pressColor = colors.fillPressed,
                                onClick = onOpenModels,
                            )
                            .padding(horizontal = 8.dp, vertical = 4.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun StarterPromptRow(
    icon: ImageVector,
    text: String,
    onClick: () -> Unit,
) {
    val colors = LocalVetroColors.current
    val shape = RoundedCornerShape(VetroRadii.Row)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .vetroClickable(
                shape = shape,
                hoverColor = colors.fillHover,
                pressColor = colors.fillPressed,
                pressedScale = 0.985f,
                onClick = onClick,
            )
            .padding(horizontal = 10.dp, vertical = 9.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, null, tint = colors.textSecondary, modifier = Modifier.size(18.dp))
        Text(
            text = text,
            color = colors.textPrimary,
            fontSize = 13.sp,
            fontWeight = FontWeight.Medium,
            modifier = Modifier.weight(1f),
        )
        Icon(Icons.Rounded.ChevronRight, null, tint = colors.textMuted, modifier = Modifier.size(16.dp))
    }
}

@Composable
private fun VetroUserBubble(text: String) {
    val colors = LocalVetroColors.current
    val bubbleShape = RoundedCornerShape(topStart = 18.dp, topEnd = 18.dp, bottomEnd = 6.dp, bottomStart = 18.dp)
    Box(modifier = Modifier.fillMaxWidth(), contentAlignment = Alignment.CenterEnd) {
        SelectionContainer {
            Box(
                modifier = Modifier
                    .widthIn(max = 520.dp)
                    .clip(bubbleShape)
                    .background(colors.bubbleUser, bubbleShape)
                    .padding(horizontal = 15.dp, vertical = 10.dp),
            ) {
                Text(
                    text = text,
                    color = colors.textPrimary,
                    fontSize = 14.sp,
                    lineHeight = 20.sp,
                )
            }
        }
    }
}

@Composable
private fun VetroAssistantBubble(
    text: String,
    isStreaming: Boolean,
    onSpeak: ((String) -> Unit)?,
) {
    val colors = LocalVetroColors.current
    val strings = vetroStrings()
    val density = LocalDensity.current
    val hairline = with(density) { 1f.toDp() }
    val bubbleShape = RoundedCornerShape(topStart = 18.dp, topEnd = 18.dp, bottomEnd = 18.dp, bottomStart = 6.dp)
    var copied by remember { mutableStateOf(false) }

    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.Top,
    ) {
        // Leading Vetro Mind avatar medallion
        Box(
            modifier = Modifier
                .size(30.dp)
                .clip(CircleShape)
                .background(colors.accent),
            contentAlignment = Alignment.Center,
        ) {
            Icon(Icons.Rounded.AutoAwesome, null, tint = colors.textOnAccent, modifier = Modifier.size(15.dp))
        }

        Column(
            modifier = Modifier
                .widthIn(max = 680.dp)
                .clip(bubbleShape)
                .background(colors.bubbleAssistant, bubbleShape)
                .border(hairline, colors.rim, bubbleShape)
                .padding(horizontal = 15.dp, vertical = 11.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (text.isNotEmpty()) {
                SelectionContainer {
                    VetroMessageRenderer(markdown = text)
                }
            }
            if (isStreaming) {
                StreamingShimmerLine(label = strings.thinkingLabel)
            } else if (text.isNotEmpty()) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    VetroIconAction(
                        icon = if (copied) Icons.Rounded.Check else Icons.Outlined.ContentCopy,
                        contentDescription = strings.copyMessage,
                        size = 28.dp,
                        iconSize = 15.dp,
                        tint = if (copied) colors.onSuccess else colors.textMuted,
                        onClick = {
                            copyToClipboard(text)
                            copied = true
                        },
                    )
                    if (onSpeak != null) {
                        VetroIconAction(
                            icon = Icons.AutoMirrored.Outlined.VolumeUp,
                            contentDescription = "TTS",
                            size = 28.dp,
                            iconSize = 15.dp,
                            tint = colors.textMuted,
                            onClick = { onSpeak(text) },
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun StreamingShimmerLine(label: String) {
    val colors = LocalVetroColors.current
    val transition = rememberInfiniteTransition(label = "streamShimmer")
    val shift by transition.animateFloat(
        initialValue = 0f,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(
            animation = tween(1100, easing = LinearEasing),
            repeatMode = RepeatMode.Restart,
        ),
        label = "shimmerOffset",
    )
    Column(verticalArrangement = Arrangement.spacedBy(5.dp)) {
        Text(label, color = colors.textMuted, fontSize = 12.sp, fontWeight = FontWeight.Medium)
        Box(
            modifier = Modifier
                .width(120.dp)
                .height(2.dp)
                .clip(CircleShape)
                .background(
                    Brush.horizontalGradient(
                        0f to Color.Transparent,
                        shift.coerceIn(0.05f, 0.95f) to colors.accentText,
                        1f to Color.Transparent,
                    )
                )
        )
    }
}
