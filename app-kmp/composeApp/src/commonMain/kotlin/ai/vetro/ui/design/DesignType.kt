package ai.vetro.ui.design

import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.foundation.text.InlineTextContent
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.Typography
import androidx.compose.runtime.Composable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.ParagraphStyle
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.isSpecified
import androidx.compose.ui.unit.sp
import androidx.compose.material3.Text as MaterialText

/** The only four text sizes of the new design. */
enum class TextRole(val size: TextUnit, val line: TextUnit, val tracking: TextUnit) {
    Display(32.sp, 40.sp, (-.4).sp),
    Heading(20.sp, 24.sp, (-.2).sp),
    Body(16.sp, 24.sp, 0.sp),
    Caption(13.sp, 20.sp, 0.sp);

    fun style(weight: FontWeight = FontWeight.Normal) =
        TextStyle(fontWeight = weight, fontSize = size, lineHeight = line, letterSpacing = tracking)
}

/** The role that takes the place of a size from the classic look. */
fun textRole(size: TextUnit): TextRole = when {
    !size.isSp -> TextRole.Body
    size.value <= 13.5f -> TextRole.Caption
    size.value <= 17f -> TextRole.Body
    size.value <= 23f -> TextRole.Heading
    else -> TextRole.Display
}

internal fun TextStyle.onRole(): TextStyle = textRole(fontSize).let {
    copy(fontSize = it.size, lineHeight = it.line, letterSpacing = it.tracking)
}

/** True for what stands inside a field of one line: a long hint ends in an ellipsis there instead of taking a second line. */
internal val LocalOneLine = staticCompositionLocalOf { false }

/** For text that is not drawn by [Text]: input fields and measured text. */
@Composable @ReadOnlyComposable
internal fun TextStyle.inDesign(): TextStyle = if (isNext) onRole() else this

internal fun AnnotatedString.onRoles(): AnnotatedString {
    if (spanStyles.none { it.item.fontSize.isSpecified } && paragraphStyles.none { it.item.lineHeight.isSpecified }) return this
    return mapAnnotations { range ->
        when (val style = range.item) {
            is SpanStyle -> if (!style.fontSize.isSpecified) range else range.of(style.copy(
                // A share of the surrounding size would be a fifth size, so such a span keeps its neighbours' size.
                fontSize = if (style.fontSize.isSp) textRole(style.fontSize).size else TextUnit.Unspecified))
            is ParagraphStyle -> if (!style.lineHeight.isSpecified) range else range.of(style.copy(lineHeight = TextUnit.Unspecified))
            else -> range
        }
    }
}

private fun AnnotatedString.Range<out AnnotatedString.Annotation>.of(item: AnnotatedString.Annotation) =
    AnnotatedString.Range(item, start, end, tag)

internal val NextTypography = Typography(
    displayLarge = TextRole.Display.style(FontWeight.SemiBold),
    displayMedium = TextRole.Display.style(FontWeight.SemiBold),
    displaySmall = TextRole.Display.style(FontWeight.SemiBold),
    headlineLarge = TextRole.Display.style(FontWeight.SemiBold),
    headlineMedium = TextRole.Display.style(FontWeight.SemiBold),
    headlineSmall = TextRole.Heading.style(FontWeight.SemiBold),
    titleLarge = TextRole.Heading.style(FontWeight.SemiBold),
    titleMedium = TextRole.Body.style(FontWeight.SemiBold),
    titleSmall = TextRole.Body.style(FontWeight.SemiBold),
    bodyLarge = TextRole.Body.style(),
    bodyMedium = TextRole.Body.style(),
    bodySmall = TextRole.Caption.style(),
    labelLarge = TextRole.Body.style(FontWeight.Medium),
    labelMedium = TextRole.Caption.style(FontWeight.Medium),
    labelSmall = TextRole.Caption.style(FontWeight.Medium),
)

/** Material's Text. In the new design the size, line height and tracking come from the matching [TextRole]. */
@Composable
internal fun Text(
    text: String,
    modifier: Modifier = Modifier,
    color: Color = Color.Unspecified,
    fontSize: TextUnit = TextUnit.Unspecified,
    fontStyle: FontStyle? = null,
    fontWeight: FontWeight? = null,
    fontFamily: FontFamily? = null,
    letterSpacing: TextUnit = TextUnit.Unspecified,
    textDecoration: TextDecoration? = null,
    textAlign: TextAlign? = null,
    lineHeight: TextUnit = TextUnit.Unspecified,
    overflow: TextOverflow = TextOverflow.Clip,
    softWrap: Boolean = true,
    maxLines: Int = Int.MAX_VALUE,
    minLines: Int = 1,
    onTextLayout: ((TextLayoutResult) -> Unit)? = null,
    style: TextStyle = LocalTextStyle.current,
) {
    val role = if (isNext) textRole(if (fontSize.isSpecified) fontSize else style.fontSize) else null
    val single = role != null && maxLines == Int.MAX_VALUE && LocalOneLine.current
    MaterialText(
        text = text, modifier = modifier, color = color, fontSize = role?.size ?: fontSize, fontStyle = fontStyle,
        fontWeight = fontWeight, fontFamily = fontFamily, letterSpacing = role?.tracking ?: letterSpacing,
        textDecoration = textDecoration, textAlign = textAlign, lineHeight = role?.line ?: lineHeight,
        overflow = if (single) TextOverflow.Ellipsis else overflow, softWrap = softWrap, maxLines = if (single) 1 else maxLines,
        minLines = minLines, onTextLayout = onTextLayout, style = style,
    )
}

@Composable
internal fun Text(
    text: AnnotatedString,
    modifier: Modifier = Modifier,
    color: Color = Color.Unspecified,
    fontSize: TextUnit = TextUnit.Unspecified,
    fontStyle: FontStyle? = null,
    fontWeight: FontWeight? = null,
    fontFamily: FontFamily? = null,
    letterSpacing: TextUnit = TextUnit.Unspecified,
    textDecoration: TextDecoration? = null,
    textAlign: TextAlign? = null,
    lineHeight: TextUnit = TextUnit.Unspecified,
    overflow: TextOverflow = TextOverflow.Clip,
    softWrap: Boolean = true,
    maxLines: Int = Int.MAX_VALUE,
    minLines: Int = 1,
    inlineContent: Map<String, InlineTextContent> = mapOf(),
    onTextLayout: (TextLayoutResult) -> Unit = {},
    style: TextStyle = LocalTextStyle.current,
) {
    val role = if (isNext) textRole(if (fontSize.isSpecified) fontSize else style.fontSize) else null
    val shown = remember(text, role) { if (role == null) text else text.onRoles() }
    MaterialText(
        text = shown, modifier = modifier, color = color, fontSize = role?.size ?: fontSize, fontStyle = fontStyle,
        fontWeight = fontWeight, fontFamily = fontFamily, letterSpacing = role?.tracking ?: letterSpacing,
        textDecoration = textDecoration, textAlign = textAlign, lineHeight = role?.line ?: lineHeight, overflow = overflow,
        softWrap = softWrap, maxLines = maxLines, minLines = minLines, inlineContent = inlineContent,
        onTextLayout = onTextLayout, style = style,
    )
}
