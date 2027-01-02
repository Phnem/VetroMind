package ai.vetro.qr

import com.google.zxing.BarcodeFormat
import com.google.zxing.EncodeHintType
import com.google.zxing.qrcode.QRCodeWriter
import com.google.zxing.qrcode.decoder.ErrorCorrectionLevel
import java.awt.Color
import java.awt.RenderingHints
import java.awt.image.BufferedImage
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.util.Base64
import javax.imageio.ImageIO
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

/** A phone reads the pairing code from a screenshot of the PC it sees through a remote desktop. */
class QrPictureTest {
    private val code = "vetromind://tg?d=" + Base64.getUrlEncoder().withoutPadding().encodeToString(
        """{"host_id":"5f0c7e5e-5d0b-4a07-9d0b-0a7d4bb0a111","host_name":"DESKTOP","token":"${"k".repeat(43)}","exp":1798900000000,"tg":{"token":"1234567890:${"A".repeat(35)}","host_bot":"example_host_bot","psk":"${"p".repeat(43)}"}}""".toByteArray())

    /** A dark 2560x1440 desktop with the code on a white plate [plate] pixels wide, off the centre. */
    private fun desktop(plate: Int) = BufferedImage(2560, 1440, BufferedImage.TYPE_INT_RGB).apply {
        val matrix = QRCodeWriter().encode(code, BarcodeFormat.QR_CODE, 0, 0,
            mapOf(EncodeHintType.ERROR_CORRECTION to ErrorCorrectionLevel.L, EncodeHintType.MARGIN to 1))
        val g = createGraphics()
        g.setRenderingHint(RenderingHints.KEY_ANTIALIASING, RenderingHints.VALUE_ANTIALIAS_ON)
        g.color = Color(0x17181B); g.fillRect(0, 0, width, height)
        g.color = Color.WHITE; g.fillRoundRect(1500, 400, plate, plate, 40, 40)
        g.color = Color(0x111317)
        val cell = (plate - 28.0) / matrix.width
        for (y in 0 until matrix.height) for (x in 0 until matrix.width) if (matrix[x, y]) {
            g.fill(java.awt.geom.Rectangle2D.Double(1514 + x * cell, 414 + y * cell, cell, cell))
        }
        g.dispose()
    }

    private fun shrunk(image: BufferedImage, w: Int, h: Int, screenW: Int, screenH: Int) =
        BufferedImage(screenW, screenH, BufferedImage.TYPE_INT_RGB).apply {
            val g = createGraphics()
            g.setRenderingHint(RenderingHints.KEY_INTERPOLATION, RenderingHints.VALUE_INTERPOLATION_BILINEAR)
            g.drawImage(image, (screenW - w) / 2, (screenH - h) / 2, w, h, null)
            g.dispose()
        }

    private fun jpeg(image: BufferedImage): BufferedImage {
        val out = ByteArrayOutputStream()
        ImageIO.write(image, "jpg", out)
        return ImageIO.read(ByteArrayInputStream(out.toByteArray()))
    }

    private fun read(image: BufferedImage) =
        decodeQrPixels(image.getRGB(0, 0, image.width, image.height, null, 0, image.width), image.width, image.height)

    @Test
    fun readsTheScreenItself() = assertEquals(code, read(desktop(480)))

    @Test
    fun readsRemoteDesktopOnALandscapePhone() = assertEquals(code, read(jpeg(shrunk(desktop(480), 1920, 1080, 2400, 1080))))

    @Test
    fun readsRemoteDesktopZoomedOnAPortraitPhone() = assertEquals(code, read(jpeg(shrunk(desktop(480), 1707, 960, 1080, 2400))))

    @Test
    fun aPictureWithoutACodeIsNotAnError() = assertNull(read(BufferedImage(1080, 2400, BufferedImage.TYPE_INT_RGB)))
}
