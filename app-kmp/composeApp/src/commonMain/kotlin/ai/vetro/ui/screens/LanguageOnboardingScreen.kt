package ai.vetro.ui.screens

import ai.vetro.AppMeta
import ai.vetro.ui.components.VetroPrimaryButton
import ai.vetro.ui.components.VetroStatusPill
import ai.vetro.ui.glass.GlassSurfaceKind
import ai.vetro.ui.glass.rememberVetroBackdrop
import ai.vetro.ui.glass.vetroBackdropSource
import ai.vetro.ui.glass.vetroFrostedGlass
import ai.vetro.ui.i18n.EnStrings
import ai.vetro.ui.i18n.RuStrings
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.theme.VetroAtmosphericCanvas
import ai.vetro.ui.theme.VetroRadii
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AutoAwesome
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Language
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * First-launch Language Selection Screen (shown on ALL devices — Desktop & Android — before role/host setup).
 */
@Composable
fun LanguageOnboardingScreen(
    initialLanguage: String = "ru",
    onSelectLanguage: (String) -> Unit,
) {
    val colors = LocalVetroColors.current
    val backdrop = rememberVetroBackdrop()
    var picked by remember { mutableStateOf(if (initialLanguage == "en") "en" else "ru") }
    val previewStrings = if (picked == "en") EnStrings else RuStrings

    var appeared by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { appeared = true }
    val cardScale by animateFloatAsState(
        targetValue = if (appeared) 1f else 0.96f,
        animationSpec = MotionTokens.springSurface(),
        label = "langEntrance",
    )

    VetroAtmosphericCanvas {
        Box(
            modifier = Modifier
                .fillMaxSize()
                .vetroBackdropSource(backdrop)
                .systemBarsPadding(),
        )

        Box(
            modifier = Modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp, vertical = 32.dp),
            contentAlignment = Alignment.Center,
        ) {
            val cardShape = RoundedCornerShape(VetroRadii.CardOuter)
            Column(
                modifier = Modifier
                    .widthIn(max = 460.dp)
                    .fillMaxWidth()
                    .graphicsLayer { scaleX = cardScale; scaleY = cardScale }
                    .vetroFrostedGlass(backdrop, cardShape, GlassSurfaceKind.Thick, colors.isDark)
                    .padding(28.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(20.dp),
            ) {
                // Brand emblem + version
                Row(
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(
                        modifier = Modifier
                            .size(44.dp)
                            .clip(RoundedCornerShape(14.dp))
                            .background(colors.accent),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.AutoAwesome,
                            contentDescription = null,
                            tint = Color.White,
                            modifier = Modifier.size(22.dp),
                        )
                    }
                    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = AppMeta.NAME,
                                color = colors.textPrimary,
                                fontSize = 20.sp,
                                fontWeight = FontWeight.SemiBold,
                            )
                            VetroStatusPill(
                                label = AppMeta.VERSION,
                                color = colors.accentText,
                                backgroundColor = colors.accentSoft,
                            )
                        }
                        Text(
                            text = previewStrings.welcomeSubtitle,
                            color = colors.textSecondary,
                            fontSize = 12.sp,
                        )
                    }
                }

                Column(
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Language,
                            contentDescription = null,
                            tint = colors.accentText,
                            modifier = Modifier.size(18.dp),
                        )
                        Text(
                            text = "Choose language · Выберите язык",
                            color = colors.textPrimary,
                            fontSize = 17.sp,
                            fontWeight = FontWeight.SemiBold,
                            textAlign = TextAlign.Center,
                        )
                    }
                    Text(
                        text = previewStrings.chooseLanguageSubtitle,
                        color = colors.textSecondary,
                        fontSize = 13.sp,
                        textAlign = TextAlign.Center,
                    )
                }

                Column(
                    modifier = Modifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    LanguageOptionCard(
                        code = "EN",
                        title = EnStrings.englishTitle,
                        subtitle = EnStrings.englishSubtitle,
                        selected = picked == "en",
                        onClick = { picked = "en" },
                    )
                    LanguageOptionCard(
                        code = "RU",
                        title = RuStrings.russianTitle,
                        subtitle = RuStrings.russianSubtitle,
                        selected = picked == "ru",
                        onClick = { picked = "ru" },
                    )
                }

                VetroPrimaryButton(
                    text = previewStrings.continueBtn,
                    onClick = { onSelectLanguage(picked) },
                    modifier = Modifier.fillMaxWidth(),
                    height = 46.dp,
                )
            }
        }
    }
}

@Composable
private fun LanguageOptionCard(
    code: String,
    title: String,
    subtitle: String,
    selected: Boolean,
    onClick: () -> Unit,
) {
    val colors = LocalVetroColors.current
    val density = LocalDensity.current
    val hairline = with(density) { 1f.toDp() }
    val shape = RoundedCornerShape(VetroRadii.CardInner)

    val bg by animateColorAsState(
        targetValue = if (selected) colors.accentSoft else colors.inset,
        animationSpec = MotionTokens.tweenFast(),
    )
    val borderColor by animateColorAsState(
        targetValue = if (selected) colors.accent else colors.rim,
        animationSpec = MotionTokens.tweenFast(),
    )

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(bg, shape)
            .border(if (selected) 1.5.dp else hairline, borderColor, shape)
            .vetroClickable(
                shape = shape,
                hoverColor = colors.fillHover,
                pressColor = colors.fillPressed,
                pressedScale = 0.975f,
                onClick = onClick,
            )
            .padding(horizontal = 16.dp, vertical = 14.dp),
        horizontalArrangement = Arrangement.spacedBy(14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier
                .size(38.dp)
                .clip(RoundedCornerShape(10.dp))
                .background(if (selected) colors.accent else colors.fillHover),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = code,
                color = if (selected) Color.White else colors.textPrimary,
                fontSize = 13.sp,
                fontWeight = FontWeight.Bold,
            )
        }
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(title, color = colors.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
            Text(subtitle, color = colors.textSecondary, fontSize = 12.sp, lineHeight = 16.sp)
        }
        Box(
            modifier = Modifier
                .size(22.dp)
                .clip(CircleShape)
                .background(if (selected) colors.accent else Color.Transparent)
                .border(
                    width = if (selected) 0.dp else 1.5.dp,
                    color = if (selected) Color.Transparent else colors.rim,
                    shape = CircleShape,
                ),
            contentAlignment = Alignment.Center,
        ) {
            if (selected) {
                Icon(Icons.Rounded.Check, null, tint = Color.White, modifier = Modifier.size(14.dp))
            }
        }
    }
}
