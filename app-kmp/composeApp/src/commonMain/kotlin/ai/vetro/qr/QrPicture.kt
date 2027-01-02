package ai.vetro.qr

import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.LuminanceSource
import com.google.zxing.RGBLuminanceSource
import com.google.zxing.common.GlobalHistogramBinarizer
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader

/** Larger pictures are read at a smaller size: a code that fills a part of the screen stays readable. */
internal const val QR_PICTURE_SIDE = 4096

private val hints = mapOf(
    DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE),
    DecodeHintType.TRY_HARDER to true,
)

/**
 * The text of a QR code in a still picture (ARGB pixels), or null. A screenshot of a remote desktop shows the code
 * small and blurred by scaling, a photo shows it large and noisy, so the picture is also tried enlarged and reduced.
 */
internal fun decodeQrPixels(pixels: IntArray, width: Int, height: Int): String? {
    read(RGBLuminanceSource(width, height, pixels))?.let { return it }
    for (scale in listOf(2f, .5f, 3f, .25f)) {
        val w = (width * scale).toInt()
        val h = (height * scale).toInt()
        if (minOf(w, h) < 40 || w.toLong() * h > 24_000_000L) continue
        read(RGBLuminanceSource(w, h, resized(pixels, width, height, w, h)))?.let { return it }
    }
    return null
}

private fun read(source: LuminanceSource): String? {
    for (binarizer in listOf(HybridBinarizer(source), GlobalHistogramBinarizer(source))) {
        runCatching { QRCodeReader().decode(BinaryBitmap(binarizer), hints).text }.getOrNull()?.let { return it }
    }
    return null
}

/** Grey picture of another size: the mean of what a pixel covers when reducing, bilinear when enlarging. */
private fun resized(from: IntArray, width: Int, height: Int, w: Int, h: Int): IntArray {
    fun grey(x: Int, y: Int): Int {
        val p = from[y * width + x]
        return ((p shr 16 and 255) + 2 * (p shr 8 and 255) + (p and 255)) / 4
    }
    val step = width.toFloat() / w
    return IntArray(w * h) { at ->
        val x = at % w
        val y = at / w
        val g = if (step > 1f) {
            val n = step.toInt()
            var sum = 0
            for (dy in 0 until n) for (dx in 0 until n) sum += grey((x * n + dx).coerceAtMost(width - 1), (y * n + dy).coerceAtMost(height - 1))
            sum / (n * n)
        } else {
            val fx = ((x + .5f) * step - .5f).coerceIn(0f, width - 1f)
            val fy = ((y + .5f) * step - .5f).coerceIn(0f, height - 1f)
            val x0 = fx.toInt(); val y0 = fy.toInt()
            val x1 = (x0 + 1).coerceAtMost(width - 1); val y1 = (y0 + 1).coerceAtMost(height - 1)
            val kx = fx - x0; val ky = fy - y0
            ((grey(x0, y0) * (1 - kx) + grey(x1, y0) * kx) * (1 - ky) + (grey(x0, y1) * (1 - kx) + grey(x1, y1) * kx) * ky).toInt()
        }
        (0xFF shl 24) or (g shl 16) or (g shl 8) or g
    }
}
