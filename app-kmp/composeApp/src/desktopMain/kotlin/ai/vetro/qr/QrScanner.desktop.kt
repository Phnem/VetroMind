package ai.vetro.qr

import ai.vetro.ui.design.isNext
import ai.vetro.ui.screens.NextLinkSheet
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ImageSearch
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.MultiFormatReader
import com.google.zxing.RGBLuminanceSource
import com.google.zxing.common.HybridBinarizer
import java.awt.FileDialog
import java.awt.Frame
import java.io.File
import java.net.InetAddress
import javax.imageio.ImageIO

actual val isLiveCameraQrSupported: Boolean = false

actual fun deviceDisplayName(): String =
    System.getenv("COMPUTERNAME")
        ?: System.getenv("HOSTNAME")
        ?: runCatching { InetAddress.getLocalHost().hostName }.getOrNull()
        ?: "Desktop"

actual fun pickAndDecodeQrImage(): String? {
    val dialog = FileDialog(null as Frame?, "Select QR Code Image", FileDialog.LOAD)
    dialog.setFilenameFilter { _, name ->
        val l = name.lowercase()
        l.endsWith(".png") || l.endsWith(".jpg") || l.endsWith(".jpeg") || l.endsWith(".bmp")
    }
    dialog.isVisible = true
    val dir = dialog.directory ?: return null
    val file = dialog.file ?: return null
    return decodeQrFromFile(File(dir, file))
}

internal fun decodeQrFromFile(file: File): String? = runCatching {
    val image = ImageIO.read(file) ?: return null
    val w = image.width
    val h = image.height
    val pixels = IntArray(w * h)
    image.getRGB(0, 0, w, h, pixels, 0, w)
    val source = RGBLuminanceSource(w, h, pixels)
    val bitmap = BinaryBitmap(HybridBinarizer(source))
    val reader = MultiFormatReader().apply {
        setHints(
            mapOf(
                DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE),
                DecodeHintType.TRY_HARDER to true,
            )
        )
    }
    reader.decode(bitmap)?.text
}.getOrNull()

@Composable
actual fun QrScannerOverlay(
    onScanned: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    val strings = vetroStrings()
    val colors = LocalVetroColors.current
    var uriText by remember { mutableStateOf("") }
    var errorMsg by remember { mutableStateOf<String?>(null) }

    val openPicture = {
        val decoded = pickAndDecodeQrImage()
        if (decoded == null) {
            errorMsg = strings.qrNotFoundInImage
        } else if (parsePairingInput(decoded) == null) {
            errorMsg = strings.qrInvalidCode
        } else {
            onScanned(decoded)
        }
    }
    val connectByLink = {
        if (parsePairingInput(uriText) != null) onScanned(uriText)
        else errorMsg = strings.qrInvalidCode
    }

    if (isNext) return NextLinkSheet(
        strings.qrScannerTitle, null, strings.loadQrImageAction, Icons.Rounded.ImageSearch, openPicture,
        uriText, { uriText = it; errorMsg = null }, errorMsg, connectByLink, onDismiss,
    )

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(colors.scrim)
            .clickable(onClick = onDismiss),
        contentAlignment = Alignment.Center,
    ) {
        Column(
            modifier = Modifier
                .widthIn(max = 460.dp)
                .padding(24.dp)
                .clip(RoundedCornerShape(24.dp))
                .background(colors.surfaceElevated)
                .border(1.dp, colors.rim, RoundedCornerShape(24.dp))
                .clickable(enabled = false) {}
                .padding(24.dp),
            verticalArrangement = spacedBy(16.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Row(
                    horizontalArrangement = spacedBy(10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(Icons.Rounded.QrCodeScanner, null, tint = colors.accentText)
                    Text(
                        strings.qrScannerTitle,
                        color = colors.textPrimary,
                        fontSize = 18.sp,
                        fontWeight = FontWeight.SemiBold,
                    )
                }
                IconButton(onClick = onDismiss) {
                    Icon(Icons.Rounded.Close, strings.close, tint = colors.textSecondary)
                }
            }

            OutlinedButton(
                onClick = openPicture,
                modifier = Modifier.fillMaxWidth().height(46.dp),
                shape = androidx.compose.foundation.shape.CircleShape,
            ) {
                Icon(Icons.Rounded.ImageSearch, null, modifier = Modifier.size(18.dp))
                Spacer(Modifier.width(8.dp))
                Text(strings.loadQrImageAction)
            }

            HorizontalDivider(color = colors.separator)

            ai.vetro.ui.components.SpringyOutlinedField(
                value = uriText,
                onValueChange = { uriText = it; errorMsg = null },
                modifier = Modifier.fillMaxWidth(),
                singleLine = true,
                placeholder = { Text(strings.qrPasteUriFallback, fontSize = 13.sp) },
                shape = androidx.compose.foundation.shape.CircleShape,
            )

            if (errorMsg != null) {
                Text(errorMsg!!, color = colors.danger, fontSize = 12.sp)
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.End,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TextButton(onClick = onDismiss) {
                    Text(strings.cancel, color = colors.textSecondary)
                }
                Spacer(Modifier.width(8.dp))
                Button(
                    onClick = connectByLink,
                    enabled = uriText.isNotBlank(),
                    shape = androidx.compose.foundation.shape.CircleShape,
                    colors = ButtonDefaults.buttonColors(containerColor = colors.accent),
                ) {
                    Text(strings.connect, color = colors.textOnAccent)
                }
            }
        }
    }
}
