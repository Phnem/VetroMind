package ai.vetro.ui.components

import ai.vetro.PendingAttachment
import ai.vetro.formatFileSize
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

private val TileShape = RoundedCornerShape(18.dp)

@Composable
internal fun AttachmentTray(
    items: List<PendingAttachment>,
    en: Boolean,
    onRemove: (PendingAttachment) -> Unit,
    modifier: Modifier = Modifier,
) {
    if (items.isEmpty()) return
    val colors = LocalVetroColors.current
    val rim = colors.textPrimary.copy(alpha = .23f)
    Row(modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 11.dp),
        horizontalArrangement = Arrangement.spacedBy(11.dp)) {
        items.forEach { item ->
            androidx.compose.runtime.key(item.id) {
                val photo = item.thumbnail
                val error = item.error
                val stroke = if (error != null) colors.onDanger else rim
                val name = item.name
                Box(Modifier.size(112.dp).clip(TileShape)
                    .background(if (colors.isDark) Color(0xFF242424) else Color(0xFFF9F9F9))
                    .border(1.dp, stroke, TileShape)
                    .semantics { contentDescription = "$name, " + formatFileSize(item.size, en) }) {
                    if (photo != null) {
                        Image(photo, name, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
                    } else {
                        Column(Modifier.fillMaxSize().padding(10.dp)) {
                            Text(fileExtensionLabel(name, item.mime),
                                Modifier.border(1.dp, rim, RoundedCornerShape(8.dp)).padding(horizontal = 7.dp, vertical = 3.dp),
                                fontWeight = FontWeight.SemiBold, color = colors.textSecondary, fontSize = 12.sp,
                                lineHeight = 16.sp, maxLines = 1)
                            Spacer(Modifier.height(7.dp))
                            Text(name, color = colors.textPrimary, fontWeight = FontWeight.Medium,
                                fontSize = 14.sp, lineHeight = 20.sp, maxLines = if (item.isReady) 3 else 2,
                                overflow = TextOverflow.Ellipsis)
                        }
                    }
                    if (error != null || item.isUploading) {
                        Row(Modifier.align(Alignment.BottomCenter).fillMaxWidth().background(Color(0xDD191919))
                            .padding(horizontal = 9.dp, vertical = 5.dp),
                            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                            if (item.isUploading) CircularProgressIndicator(Modifier.size(11.dp), color = Color.White, strokeWidth = 1.5.dp)
                            Text(if (error != null) (if (en) "Failed" else "Ошибка") else (if (en) "Uploading" else "Загрузка"),
                                color = if (error != null) Color(0xFFFFB5A9) else Color.White, fontSize = 11.sp, maxLines = 1,
                                modifier = Modifier.semantics { if (error != null) contentDescription = error })
                        }
                    }
                    ComposerRemove(if (en) "Remove $name" else "Удалить $name", { onRemove(item) }, Modifier.align(Alignment.TopEnd))
                }
            }
        }
    }
}

@Composable
internal fun ComposerRemove(label: String, onClick: () -> Unit, modifier: Modifier = Modifier) {
    Box(modifier.size(42.dp).semantics { contentDescription = label; role = Role.Button }
        .vetroClickable(shape = CircleShape, onClick = onClick), contentAlignment = Alignment.Center) {
        Box(Modifier.size(28.dp).background(Color(0xFFF5F5F5), CircleShape)
            .border(1.dp, Color.Black.copy(alpha = .07f), CircleShape), contentAlignment = Alignment.Center) {
            Icon(MindIcons.Close, null, tint = Color(0xFF191919), modifier = Modifier.size(16.dp))
        }
    }
}

internal fun fileExtensionLabel(name: String, mime: String): String {
    val ext = name.substringAfterLast('.', "").trim().uppercase()
    if (ext.isNotEmpty() && ext.length <= 5 && ext != name.uppercase()) return ext
    return when {
        mime.startsWith("image/") -> "IMG"
        mime == "application/pdf" -> "PDF"
        mime.startsWith("audio/") -> "AUDIO"
        mime.startsWith("video/") -> "VIDEO"
        mime.startsWith("text/") -> "TXT"
        mime.contains("json") -> "JSON"
        mime.contains("zip") || mime.contains("archive") -> "ZIP"
        else -> "FILE"
    }
}
