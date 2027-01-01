package ai.vetro.ui.screens

import ai.vetro.ui.design.NextList
import ai.vetro.ui.design.NextRow
import ai.vetro.ui.design.LinearProgressIndicator
import ai.vetro.ui.design.NextSheet
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.ui.motion.MotionTextButton
import ai.vetro.ui.motion.MotionButton
import ai.vetro.ui.components.MindIcons
import ai.vetro.*
import ai.vetro.ui.motion.MotionTokens
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.MutableTransitionState
import androidx.compose.animation.togetherWith
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import ai.vetro.ui.components.*
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.*
import kotlinx.coroutines.*

internal val ToolKind.symbol get() = when(this) {
    ToolKind.Search -> Icons.Outlined.TravelExplore
    ToolKind.Index -> Icons.Outlined.FindInPage
    ToolKind.Browser -> Icons.Outlined.Web
    ToolKind.Python -> MindIcons.Code
    ToolKind.Bash -> Icons.Outlined.Terminal
}

/** Lets anything inside a [CollectionSheet] close it with the exit animation instead of dropping it. */
internal val LocalSheetDismiss = staticCompositionLocalOf<() -> Unit> { {} }

/**
 * Vetro Collection bottom sheet: a dimmed scrim fades in while the sheet rises from the bottom edge on
 * a spring; it leaves the same way (swipe the handle down, tap the scrim or press Close).
 * [close] runs once the exit animation has finished, so the caller can drop its state then.
 */
@Composable
internal fun CollectionSheet(title:String, close:()->Unit, titleContent:(@Composable () -> Unit)? = null, alert: Boolean = false, content:@Composable ColumnScope.()->Unit) {
    val c=LocalVetroColors.current
    if (isNext) return NextSheet(close, alert, header = { dismiss ->
        Row(Modifier.fillMaxWidth().padding(start = 24.dp, end = if (alert) 24.dp else 16.dp, bottom = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            if (titleContent != null) Box(Modifier.weight(1f)) { titleContent() }
            else Text(title, Modifier.weight(1f), c.textPrimary, style = MaterialTheme.typography.headlineSmall)
            if (!alert) Orb(MindIcons.Close, "Закрыть", size = 44, onClick = dismiss)
        }
    }) { dismiss ->
        CompositionLocalProvider(LocalSheetDismiss provides dismiss) {
            Column(Modifier.padding(start = 24.dp, end = 24.dp, bottom = 24.dp).animateContentSize(MotionTokens.present()),
                verticalArrangement = spacedBy(16.dp), content = content)
        }
    }
    val density = androidx.compose.ui.platform.LocalDensity.current
    val hairline = with(density) { 1f.toDp() }
    val visible = remember { MutableTransitionState(false).apply { targetState = true } }
    val dismiss: () -> Unit = { visible.targetState = false }
    LaunchedEffect(visible.isIdle, visible.targetState) {
        if (visible.isIdle && !visible.targetState) close()
    }
    var drag by remember { mutableFloatStateOf(0f) }
    val settle by androidx.compose.animation.core.animateFloatAsState(drag, MotionTokens.springSurface(), label = "sheetDrag")
    // How far a held back gesture has pulled the sheet down, as a share of its height.
    val pulled = remember { androidx.compose.animation.core.Animatable(0f) }
    val scope = rememberCoroutineScope()
    // The window reaches under the system bars, so the scrim and the sheet do not stop short of the screen edges.
    ai.vetro.FullScreenDialog(androidx.compose.ui.graphics.Color.Transparent, c.isDark, dismiss) {
        // Registered before the content, so a level inside the sheet takes Back first.
        ai.vetro.PageBackGesture(true, drag = { pulled.snapTo(it * .3f) },
            cancel = { scope.launch { pulled.animateTo(0f, MotionTokens.springSurface()) } }, back = dismiss)
        BoxWithConstraints(Modifier.fillMaxSize().imePadding()) {
            val top = WindowInsets.statusBars.asPaddingValues().calculateTopPadding()
            val shape = RoundedCornerShape(topStart = 34.dp, topEnd = 34.dp)
            androidx.compose.animation.AnimatedVisibility(
                visibleState = visible,
                enter = androidx.compose.animation.fadeIn(MotionTokens.easeEnter()),
                exit = androidx.compose.animation.fadeOut(MotionTokens.easeExit()),
            ) {
                Box(Modifier.fillMaxSize().background(androidx.compose.ui.graphics.Color.Black.copy(if (c.isDark) .52f else .34f))
                    .clickable(interactionSource = remember { androidx.compose.foundation.interaction.MutableInteractionSource() },
                        indication = null, onClick = dismiss))
            }
            androidx.compose.animation.AnimatedVisibility(
                visibleState = visible,
                modifier = Modifier.align(Alignment.BottomCenter),
                enter = slideInVertically(MotionTokens.sheetPresent()) { it },
                exit = slideOutVertically(MotionTokens.sheetDismissForced()) { it },
            ) {
                Column(Modifier.widthIn(max=640.dp).fillMaxWidth().heightIn(max=maxHeight - top - 28.dp)
                    .graphicsLayer { translationY = settle.coerceAtLeast(0f) + pulled.value * size.height }
                    .clip(shape).background(c.surfaceElevated, shape).border(hairline, c.rim, shape)
                    .navigationBarsPadding()) {
                    // Handle: drag it down to dismiss.
                    Box(Modifier.fillMaxWidth().height(26.dp).pointerInput(Unit) {
                        detectVerticalDragGestures(
                            onVerticalDrag = { _, delta -> drag = (drag + delta).coerceAtLeast(0f) },
                            onDragEnd = { if (drag > 120.dp.toPx()) dismiss() else drag = 0f },
                            onDragCancel = { drag = 0f },
                        )
                    }, contentAlignment = Alignment.Center) {
                        Box(Modifier.width(40.dp).height(4.dp).background(c.textMuted.copy(.5f), CircleShape))
                    }
                    CompositionLocalProvider(LocalSheetDismiss provides dismiss) {
                        Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState())
                            .padding(start = 20.dp, end = 20.dp, bottom = 22.dp)
                            // Whatever appears or folds away inside moves the sheet's edge instead of jumping it.
                            .animateContentSize(MotionTokens.springSurface()),
                            verticalArrangement=spacedBy(14.dp)) {
                            Row(verticalAlignment=Alignment.CenterVertically) {
                                if (titleContent != null) Box(Modifier.weight(1f)) { titleContent() }
                                else Text(title,style=MaterialTheme.typography.headlineSmall,modifier=Modifier.weight(1f),color=c.textPrimary)
                                Orb(MindIcons.Close,"Закрыть",size=44,onClick=dismiss)
                            }
                            content()
                        }
                    }
                }
            }
        }
    }
}

/**
 * The levels of one sheet: going deeper slides in from the right, coming back slides in from the left.
 * [depth] says which of two levels is the deeper one.
 */
@Composable
internal fun <T> SheetLevels(level: T, depth: (T) -> Int, content: @Composable ColumnScope.(T) -> Unit) {
    val next = isNext
    androidx.compose.animation.AnimatedContent(level, transitionSpec = {
        val side = if (depth(targetState) >= depth(initialState)) 1 else -1
        if (next) (androidx.compose.animation.slideInHorizontally(MotionTokens.push()) { side * it } + androidx.compose.animation.fadeIn(MotionTokens.easeEnter())) togetherWith
            (androidx.compose.animation.slideOutHorizontally(MotionTokens.push()) { -side * it / 3 } + androidx.compose.animation.fadeOut(MotionTokens.easeExit(160))) using
            androidx.compose.animation.SizeTransform(clip = false) { _, _ -> MotionTokens.present() }
        else (androidx.compose.animation.slideInHorizontally(MotionTokens.sheetPresent()) { side * it / 3 } +
            androidx.compose.animation.fadeIn(MotionTokens.easeEnter())) togetherWith
            (androidx.compose.animation.slideOutHorizontally(MotionTokens.springExit()) { -side * it / 3 } +
                androidx.compose.animation.fadeOut(MotionTokens.easeExit())) using
            androidx.compose.animation.SizeTransform(clip = false) { _, _ -> MotionTokens.springSurface() }
    }, label = "sheetLevel") { shown ->
        Column(Modifier.fillMaxWidth(), verticalArrangement = spacedBy(14.dp)) { content(shown) }
    }
}

/** Drop-in replacement for Material's AlertDialog: same glass sheet, pill buttons, Collection motion. */
@Composable
internal fun VetroAlertDialog(
    onDismissRequest: () -> Unit,
    confirmButton: @Composable () -> Unit,
    dismissButton: (@Composable () -> Unit)? = null,
    title: (@Composable () -> Unit)? = null,
    text: (@Composable () -> Unit)? = null,
    @Suppress("UNUSED_PARAMETER") containerColor: androidx.compose.ui.graphics.Color = androidx.compose.ui.graphics.Color.Unspecified,
) {
    CollectionSheet("", onDismissRequest, titleContent = {
        androidx.compose.material3.ProvideTextStyle(MaterialTheme.typography.titleLarge.copy(color = LocalVetroColors.current.textPrimary)) {
            title?.invoke()
        }
    }, alert = true) {
        androidx.compose.material3.ProvideTextStyle(MaterialTheme.typography.bodyMedium.copy(color = LocalVetroColors.current.textSecondary)) {
            text?.invoke()
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = spacedBy(8.dp, Alignment.End),
            verticalAlignment = Alignment.CenterVertically) {
            dismissButton?.invoke()
            confirmButton()
        }
    }
}

private fun about(kind: ToolKind) = when (kind) {
    ToolKind.Search -> "Приватный поиск через SearXNG"
    ToolKind.Index -> "Локальный текст, без интернета"
    ToolKind.Browser -> "Клики и проверка вёрстки"
    ToolKind.Python -> "Обработка данных в песочнице"
    ToolKind.Bash -> "Команды в изолированном Linux"
}

@Composable
internal fun ToolChoices(select:(ToolKind)->Unit) {
    val c=LocalVetroColors.current
    val events by recentTools.collectAsState()
    var history by remember {mutableStateOf(false)}
    if (isNext) NextList { ToolKind.entries.forEach { kind -> NextRow(kind.label, note = about(kind), icon = kind.symbol, arrow = true, onClick = { select(kind) }) } }
    else Column(Modifier.fillMaxWidth(),verticalArrangement=spacedBy(10.dp)) {
        ToolKind.entries.forEach { kind ->
            Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(20.dp)).background(c.card).tap(shape=RoundedCornerShape(20.dp)){ select(kind) }
                .heightIn(min=64.dp).padding(horizontal=18.dp,vertical=14.dp),
                verticalAlignment=Alignment.CenterVertically,horizontalArrangement=spacedBy(12.dp)){
                Box(Modifier.size(42.dp).background(c.accentDecorative.copy(.12f),RoundedCornerShape(14.dp)),contentAlignment=Alignment.Center){
                    Icon(kind.symbol,null,Modifier.size(22.dp),tint=c.accentText)
                }
                Column(Modifier.weight(1f)) {
                    Text(kind.label,style=MaterialTheme.typography.titleMedium,color=c.textPrimary)
                    Text(about(kind),color=c.textSecondary,fontSize=13.sp,lineHeight=18.sp)
                }
                Icon(MindIcons.Right,null,tint=c.textMuted)
            }
        }
    }
    if(events.isNotEmpty()){
        MotionTextButton(onClick={history=!history}) {
            Text(if(history)"Скрыть журнал" else "Журнал сеанса · ${events.size}",color=c.accentText)
        }
        if(history) events.forEach {event ->
            Text("${event.kind.label} · ${event.status} · ${event.duration} мс · #${event.id}",
                fontSize=13.sp,lineHeight=18.sp,color=c.textSecondary)
        }
    }
}

@Composable
internal fun ToolSheet(kind:ToolKind, initial:String, generate:(suspend (String)->String)?,
                       close:()->Unit, insert:(String)->Unit, save:suspend (String)->Unit) {
    val c=LocalVetroColors.current
    val scope=rememberCoroutineScope()
    var code by remember { mutableStateOf(initial) }
    var selectors by remember { mutableStateOf("") }
    var input by remember { mutableStateOf<ToolInput?>(null) }
    var result by remember { mutableStateOf<ToolResult?>(null) }
    var job by remember { mutableStateOf<Job?>(null) }
    var message by remember { mutableStateOf("") }
    var manual by remember { mutableStateOf(true) }
    var attempts by remember { mutableStateOf("") }
    val busy=job!=null
    fun start(action:suspend ()->Unit) {
        if(busy)return
        message=""
        job=scope.launch(start=CoroutineStart.LAZY) {
            try {action()} catch(e:TimeoutCancellationException){message="Время вышло. Запуск остановлен."}
            catch(e:CancellationException){message="Остановлено"; throw e}
            catch(e:Exception){message=e.message?:"Не удалось завершить операцию"}
            finally {job=null}
        }
        job?.start()
    }
    CollectionSheet(kind.label,{ job?.cancel();close() }) {
        val output=result
        if(output==null){
            if(generate!=null) Segments(listOf("Вручную","С помощью модели"),if(manual)0 else 1,!busy){
                manual=it==0;message=""
            }
            Text(if(manual)kind.hint else "Локальная модель подготовит аргументы по задаче. Проверьте их перед запуском.",
                color=c.textSecondary,fontSize=14.sp,lineHeight=20.sp)
            ai.vetro.ui.components.SpringyOutlinedField(code,{code=it},enabled=!busy,modifier=Modifier.fillMaxWidth(),
                shape=RoundedCornerShape(20.dp),minLines=if(manual && kind in listOf(ToolKind.Python,ToolKind.Bash))5 else 2,
                maxLines=9,placeholder={ Text(if(!manual)"Опишите задачу" else when(kind){
                    ToolKind.Python -> "print(2 + 2)"
                    ToolKind.Bash -> "pwd"
                    ToolKind.Browser -> "https://example.org/"
                    else -> "Что найти?"
                }) })
            if(manual && kind==ToolKind.Browser) {
                ai.vetro.ui.components.SpringyOutlinedField(selectors,{selectors=it},enabled=!busy,modifier=Modifier.fillMaxWidth(),maxLines=3,
                    label={Text("Селекторы для кликов")},placeholder={Text("До трёх, по одному на строку")})
            }
            if(manual && kind in listOf(ToolKind.Python,ToolKind.Bash,ToolKind.Index)){
                MotionTextButton(enabled=!busy,onClick={
                    runCatching {input=if(input!=null)null else pickToolInput()}.onFailure {message=it.message?:"Не удалось прочитать файл"}
                }) {Text(input?.let {"Убрать · "+it.name}?:"Выбрать файл до 256 КБ",color=c.accentText)}
            }
            if(attempts.isNotEmpty() && attempts!=message) Text(attempts,color=c.textSecondary,fontSize=13.sp)
            if(!busy) MotionButton(enabled=code.isNotBlank() && (!manual || kind!=ToolKind.Index || input!=null),
                modifier=Modifier.fillMaxWidth().heightIn(min=48.dp),onClick={
                start {
                    if(!manual && generate!=null){
                        val draft=planTool(kind,code,{message=it;attempts=if(it.startsWith("Исправление"))it else ""},generate)
                        code=draft.text;selectors=draft.clicks.joinToString("\n");manual=true
                        message="Черновик готов. Проверьте перед запуском."
                    } else {
                        val call=ToolCall(kind,if(kind==ToolKind.Browser)code.trim() else code,selectors.lines().map {it.trim()}.filter {it.isNotEmpty()})
                        val started=System.currentTimeMillis()
                        result=runLogged(call,input){message=it}
                        message="Время выполнения · "+(System.currentTimeMillis()-started)+" мс"
                    }
                }
            }) { Text(if(!manual)"Подготовить" else when(kind){
                ToolKind.Search->"Отправить запрос"
                ToolKind.Browser->"Открыть и проверить"
                ToolKind.Index->"Найти"
                else->"Выполнить в песочнице"
            }) }
        } else {
            val summary=output.summary(kind)
            SelectionContainer {
                Text(summary,Modifier.fillMaxWidth().heightIn(max=300.dp).background(c.surface,RoundedCornerShape(20.dp))
                    .verticalScroll(rememberScrollState()).padding(16.dp), color=c.textPrimary)
            }
            output.files.forEach { (name,data) ->
                if(kind==ToolKind.Browser) {
                    remember(data){shotPreview(data)}?.let { bmp ->
                        Image(bmp,name,Modifier.fillMaxWidth().heightIn(max=310.dp).clip(RoundedCornerShape(20.dp)))
                    }
                }
                MotionTextButton(onClick={
                    runCatching {if(exportResult(name,data))message="Файл сохранён"}
                        .onFailure {message="Выберите новое имя для файла"}
                }) { Text("Сохранить · $name",color=c.accentText) }
            }
            Text("В чат можно добавить только текст. Для отправки модели вставьте результат в черновик.",fontSize=13.sp,color=c.textSecondary)
            FlowRow(horizontalArrangement=spacedBy(8.dp)){
                MotionButton(enabled=!busy,onClick={start{save(summary);close()}}){Text("Добавить в чат")}
                MotionTextButton(onClick={insert(summary.take(12000));close()}){Text("В черновик",color=c.accentText)}
                MotionTextButton(onClick={result=null;message=""}){Text("К вводу",color=c.textSecondary)}
            }
        }
        if(message.isNotBlank()) ProviderStatusLine(message)
        if(busy) {
            LinearProgressIndicator(Modifier.fillMaxWidth())
            MotionTextButton(onClick={job?.cancel()}){Text("Остановить",color=c.onDanger)}
        }
    }
}
