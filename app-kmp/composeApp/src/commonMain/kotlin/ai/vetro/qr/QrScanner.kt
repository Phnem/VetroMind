package ai.vetro.qr

import androidx.compose.runtime.Composable

expect val isLiveCameraQrSupported: Boolean

expect fun deviceDisplayName(): String

/** Opens a native file dialog (Desktop) to pick a PNG/JPG image and decode any QR code in it. */
expect fun pickAndDecodeQrImage(): String?

/** Full-screen live camera QR scanner (Android) or QR image/URI scanner dialog (Desktop). */
@Composable
expect fun QrScannerOverlay(
    onScanned: (String) -> Unit,
    onDismiss: () -> Unit,
)
