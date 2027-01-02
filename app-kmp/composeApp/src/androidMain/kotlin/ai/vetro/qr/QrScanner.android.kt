package ai.vetro.qr

import ai.vetro.ui.design.isNext
import ai.vetro.ui.screens.NextLinkSheet
import ai.vetro.ui.screens.NextScanner
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.theme.LocalVetroColors
import android.Manifest
import android.content.Context
import android.graphics.BitmapFactory
import android.net.Uri
import android.content.pm.PackageManager
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ImageSearch
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.camera.core.resolutionselector.AspectRatioStrategy
import androidx.camera.core.resolutionselector.ResolutionSelector
import androidx.camera.core.resolutionselector.ResolutionStrategy
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.MultiFormatReader
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.common.HybridBinarizer
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

actual val isLiveCameraQrSupported: Boolean = true

actual fun deviceDisplayName(): String {
    val mfg = Build.MANUFACTURER?.trim().orEmpty()
    val model = Build.MODEL?.trim().orEmpty()
    return when {
        model.startsWith(mfg, ignoreCase = true) -> model.ifEmpty { "Android" }
        mfg.isNotEmpty() && model.isNotEmpty() -> "$mfg $model"
        else -> "Android"
    }
}

actual fun pickAndDecodeQrImage(): String? = null

@Composable
actual fun QrScannerOverlay(
    onScanned: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    val context = LocalContext.current
    val strings = vetroStrings()
    val colors = LocalVetroColors.current

    var hasPermission by remember {
        mutableStateOf(
            ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) ==
                PackageManager.PERMISSION_GRANTED
        )
    }
    var manualUri by remember { mutableStateOf("") }
    var invalidHint by remember { mutableStateOf<String?>(null) }

    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        hasPermission = granted
    }

    LaunchedEffect(Unit) {
        if (!hasPermission) {
            launcher.launch(Manifest.permission.CAMERA)
        }
    }

    // A screenshot works where the camera cannot: the PC may be on this very screen, through a remote desktop.
    val scope = rememberCoroutineScope()
    var reading by remember { mutableStateOf(false) }
    var fromPicture by remember { mutableStateOf<String?>(null) }
    val pictures = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        invalidHint = null
        reading = true
        scope.launch {
            val code = withContext(Dispatchers.Default) { decodeQrFromUri(context, uri) }
            reading = false
            when {
                code == null -> invalidHint = strings.qrNotFoundInImage
                parsePairingInput(code) == null -> invalidHint = strings.qrInvalidCode
                else -> fromPicture = code
            }
        }
    }
    val openPicture = { if (!reading) pictures.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) }
    // The camera page tells the code itself, once its own picture is gone.
    if (!(isNext && hasPermission)) LaunchedEffect(fromPicture) { fromPicture?.let(onScanned) }
    val problem = if (reading) strings.qrReadingImage else invalidHint

    val connectByLink = {
        if (parsePairingInput(manualUri) != null) onScanned(manualUri)
        else invalidHint = strings.qrInvalidCode
    }

    if (isNext) {
        if (hasPermission) NextScanner(
            strings.qrScannerTitle, problem ?: strings.qrScannerHint, strings.close, onScanned, onDismiss,
            strings.loadQrImageAction, openPicture, fromPicture,
        ) { CameraFeed(it) }
        else NextLinkSheet(
            strings.qrCameraDeniedTitle, strings.qrCameraDeniedBody, strings.qrGrantPermission, Icons.Rounded.QrCodeScanner,
            { launcher.launch(Manifest.permission.CAMERA) }, manualUri, { manualUri = it; invalidHint = null }, problem, connectByLink, onDismiss, openPicture,
        )
        return
    }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(Color(0xFF0E1014))
            .systemBarsPadding(),
    ) {
        if (hasPermission) {
            CameraFeed(onScanned)

            // Viewfinder reticle overlay
            Canvas(modifier = Modifier.fillMaxSize()) {
                val frameSide = size.minDimension * 0.66f
                val left = (size.width - frameSide) / 2f
                val top = (size.height - frameSide) / 2f
                val r = 28.dp.toPx()

                // Soft dark veil outside the scanning box
                drawRect(Color(0x99000000))
                drawRoundRect(
                    color = Color.Transparent,
                    topLeft = Offset(left, top),
                    size = Size(frameSide, frameSide),
                    cornerRadius = CornerRadius(r, r),
                    blendMode = BlendMode.Clear,
                )
                // Crisp subtle border around scan area
                drawRoundRect(
                    color = Color.White.copy(alpha = 0.85f),
                    topLeft = Offset(left, top),
                    size = Size(frameSide, frameSide),
                    cornerRadius = CornerRadius(r, r),
                    style = Stroke(width = 2.5.dp.toPx(), cap = StrokeCap.Round),
                )
            }

            // Bottom pill hint, and the way in for a saved picture
            Column(
                modifier = Modifier.align(Alignment.BottomCenter).padding(horizontal = 24.dp, vertical = 36.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = spacedBy(14.dp),
            ) {
            Box(
                modifier = Modifier
                    .clip(RoundedCornerShape(24.dp))
                    .background(Color(0xCC14161A))
                    .border(1.dp, Color.White.copy(alpha = 0.16f), RoundedCornerShape(24.dp))
                    .padding(horizontal = 20.dp, vertical = 14.dp),
            ) {
                Text(
                    text = problem ?: strings.qrScannerHint,
                    color = Color.White.copy(alpha = 0.92f),
                    fontSize = 13.sp,
                    textAlign = TextAlign.Center,
                )
            }
            Row(
                modifier = Modifier
                    .height(48.dp)
                    .clip(CircleShape)
                    .background(Color(0xCC14161A))
                    .border(1.dp, Color.White.copy(alpha = 0.16f), CircleShape)
                    .clickable(onClick = openPicture)
                    .padding(horizontal = 20.dp),
                horizontalArrangement = spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(Icons.Rounded.ImageSearch, null, tint = Color.White, modifier = Modifier.size(20.dp))
                Text(strings.loadQrImageAction, color = Color.White, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
            }
            }
        } else {
            // Permission denied / fallback UI
            Column(
                modifier = Modifier
                    .align(Alignment.Center)
                    .widthIn(max = 420.dp)
                    .padding(24.dp)
                    .clip(RoundedCornerShape(24.dp))
                    .background(colors.surface)
                    .border(1.dp, colors.rim, RoundedCornerShape(24.dp))
                    .padding(24.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = spacedBy(14.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.QrCodeScanner,
                    contentDescription = null,
                    tint = colors.accentText,
                    modifier = Modifier.size(36.dp),
                )
                Text(
                    strings.qrCameraDeniedTitle,
                    color = colors.textPrimary,
                    fontSize = 18.sp,
                    fontWeight = FontWeight.SemiBold,
                )
                Text(
                    strings.qrCameraDeniedBody,
                    color = colors.textSecondary,
                    fontSize = 13.sp,
                    textAlign = TextAlign.Center,
                )
                Button(
                    onClick = { launcher.launch(Manifest.permission.CAMERA) },
                    shape = androidx.compose.foundation.shape.CircleShape,
                    colors = ButtonDefaults.buttonColors(containerColor = colors.accent),
                ) {
                    Text(strings.qrGrantPermission, color = colors.textOnAccent)
                }
                TextButton(onClick = openPicture) {
                    Icon(Icons.Rounded.ImageSearch, null, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(8.dp))
                    Text(strings.loadQrImageAction)
                }
                HorizontalDivider(color = colors.separator)
                ai.vetro.ui.components.SpringyOutlinedField(
                    value = manualUri,
                    onValueChange = { manualUri = it; invalidHint = null },
                    modifier = Modifier.fillMaxWidth(),
                    singleLine = true,
                    placeholder = { Text(strings.qrPasteUriFallback, fontSize = 13.sp) },
                    shape = androidx.compose.foundation.shape.CircleShape,
                )
                if (problem != null) {
                    Text(problem, color = colors.danger, fontSize = 12.sp)
                }
                Button(
                    onClick = connectByLink,
                    enabled = manualUri.isNotBlank(),
                    modifier = Modifier.fillMaxWidth(),
                    shape = androidx.compose.foundation.shape.CircleShape,
                ) {
                    Text(strings.connect)
                }
            }
        }

        // Top floating header bar
        Row(
            modifier = Modifier
                .align(Alignment.TopCenter)
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 14.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .clip(RoundedCornerShape(20.dp))
                    .background(Color(0xB814161A))
                    .border(1.dp, Color.White.copy(alpha = 0.16f), RoundedCornerShape(20.dp))
                    .padding(horizontal = 16.dp, vertical = 10.dp),
            ) {
                Text(
                    strings.qrScannerTitle,
                    color = Color.White,
                    fontWeight = FontWeight.SemiBold,
                    fontSize = 15.sp,
                )
            }
            Box(
                modifier = Modifier
                    .size(42.dp)
                    .clip(CircleShape)
                    .background(Color(0xB814161A))
                    .border(1.dp, Color.White.copy(alpha = 0.16f), CircleShape)
                    .clickable(onClick = onDismiss),
                contentAlignment = Alignment.Center,
            ) {
                Icon(Icons.Rounded.Close, contentDescription = strings.close, tint = Color.White)
            }
        }
    }
}

/** The code in a picked picture. A large photo is opened reduced, so it cannot use up the memory. */
private fun decodeQrFromUri(context: Context, uri: Uri): String? = runCatching {
    val size = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    context.contentResolver.openInputStream(uri).use { BitmapFactory.decodeStream(it, null, size) }
    val options = BitmapFactory.Options().apply {
        inSampleSize = 1
        while (maxOf(size.outWidth, size.outHeight) / inSampleSize > QR_PICTURE_SIDE) inSampleSize *= 2
    }
    val picture = context.contentResolver.openInputStream(uri).use { BitmapFactory.decodeStream(it, null, options) } ?: return null
    val pixels = IntArray(picture.width * picture.height)
    picture.getPixels(pixels, 0, picture.width, 0, 0, picture.width, picture.height)
    decodeQrPixels(pixels, picture.width, picture.height).also { picture.recycle() }
}.getOrNull()

/** The live picture; [onScanned] is told the first code in it, once. */
@Composable
private fun CameraFeed(onScanned: (String) -> Unit) {
    val lifecycleOwner = LocalLifecycleOwner.current
    val haptic = LocalHapticFeedback.current
    val handled = remember { AtomicBoolean(false) }
    val executor = remember { Executors.newSingleThreadExecutor() }
    val reader = remember {
        MultiFormatReader().apply {
            setHints(
                mapOf(
                    DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE),
                    DecodeHintType.TRY_HARDER to true,
                )
            )
        }
    }
    DisposableEffect(Unit) {
        onDispose { executor.shutdown() }
    }

    AndroidView(
        modifier = Modifier.fillMaxSize(),
        factory = { ctx ->
            val previewView = PreviewView(ctx).apply {
                scaleType = PreviewView.ScaleType.FILL_CENTER
            }
            val providerFuture = ProcessCameraProvider.getInstance(ctx)
            providerFuture.addListener({
                runCatching {
                    val provider = providerFuture.get()
                    val preview = Preview.Builder()
                        .setResolutionSelector(scanResolution)
                        .build()
                        .also { it.surfaceProvider = previewView.surfaceProvider }
                    val analysis = ImageAnalysis.Builder()
                        // The default 640x480 gives a pairing code held in the frame
                        // under two pixels per module, which cannot be read.
                        .setResolutionSelector(scanResolution)
                        .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                        .build()
                    analysis.setAnalyzer(executor) { proxy ->
                        val decoded = decodeQrFromImageProxy(proxy, reader)
                        proxy.close()
                        if (decoded != null && handled.compareAndSet(false, true)) {
                            previewView.post {
                                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                                onScanned(decoded)
                            }
                        }
                    }
                    provider.unbindAll()
                    provider.bindToLifecycle(
                        lifecycleOwner,
                        CameraSelector.DEFAULT_BACK_CAMERA,
                        preview,
                        analysis,
                    )
                }
            }, ContextCompat.getMainExecutor(ctx))
            previewView
        },
    )
}

/** 1920x1080 for both streams, so the preview and the decoder see the same field of view. */
private val scanResolution = ResolutionSelector.Builder()
    .setAspectRatioStrategy(AspectRatioStrategy.RATIO_16_9_FALLBACK_AUTO_STRATEGY)
    .setResolutionStrategy(
        ResolutionStrategy(
            android.util.Size(1920, 1080),
            ResolutionStrategy.FALLBACK_RULE_CLOSEST_HIGHER_THEN_LOWER,
        )
    )
    .build()

private fun decodeQrFromImageProxy(proxy: ImageProxy, reader: MultiFormatReader): String? {
    return runCatching {
        val plane = proxy.planes.firstOrNull() ?: return null
        val buffer = plane.buffer
        val data = ByteArray(buffer.remaining())
        buffer.get(data)
        // Only the centre square: it covers the on-screen frame and halves the work per image.
        val side = minOf(proxy.width, proxy.height)
        val source = PlanarYUVLuminanceSource(
            data,
            plane.rowStride,
            proxy.height,
            (proxy.width - side) / 2,
            (proxy.height - side) / 2,
            side,
            side,
            false,
        )
        val bitmap = BinaryBitmap(HybridBinarizer(source))
        reader.decodeWithState(bitmap)?.text
    }.getOrNull().also {
        reader.reset()
    }
}
