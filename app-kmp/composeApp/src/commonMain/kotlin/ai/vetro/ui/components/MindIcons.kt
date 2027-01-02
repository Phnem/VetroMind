package ai.vetro.ui.components

import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.unit.dp

/** A 24-unit outline grid, with the same rounded ends on navigation and message actions. */
internal object MindIcons {
    private fun glyph(name: String, path: String) = ImageVector.Builder(name, 24.dp, 24.dp, 24f, 24f)
        .addPath(pathData = PathParser().parsePathString(path).toNodes(),
            stroke = SolidColor(Color.Black), strokeLineWidth = 1.65f,
            strokeLineCap = StrokeCap.Round, strokeLineJoin = StrokeJoin.Round).build()

    val Chat = glyph("Chat", "M7 3H17Q21 3 21 7V14Q21 18 17 18H10L5 21V18Q3 17 3 14V7Q3 3 7 3Z M8 9H16 M8 13H13")
    val Models = glyph("Models", "M12 2L21 7L12 12L3 7Z M3 12L12 17L21 12 M3 17L12 22L21 17")
    val Pipeline = glyph("Pipeline", "M5 3H8Q10 3 10 5V8Q10 10 8 10H5Q3 10 3 8V5Q3 3 5 3Z M16 14H19Q21 14 21 16V19Q21 21 19 21H16Q14 21 14 19V16Q14 14 16 14Z M10 6H14Q18 6 18 10V14")
    val System = glyph("System", "M3 18A10 10 0 1 1 21 18H3Z M12 14L17 9 M6 13H7 M9 8L9.5 9 M14 7L13.7 8")
    val Tune = glyph("Tune", "M3 7H6 M11 7H21 M3 17H13 M18 17H21 M11 7A2.5 2.5 0 1 1 6 7A2.5 2.5 0 1 1 11 7 M18 17A2.5 2.5 0 1 1 13 17A2.5 2.5 0 1 1 18 17")
    val Scan = glyph("Scan", "M3 8V5Q3 3 5 3H8 M16 3H19Q21 3 21 5V8 M21 16V19Q21 21 19 21H16 M8 21H5Q3 21 3 19V16 M7 7H10V10H7Z M14 7H17V10H14Z M7 14H10V17H7Z M14 14H17V17 M14 17H14.2")
    val Host = glyph("Host", "M5 3H19Q21 3 21 5V13Q21 15 19 15H5Q3 15 3 13V5Q3 3 5 3Z M7 7H13 M7 10H17 M12 15V18 M3 20H10 M14 20H21 M14 20A2 2 0 1 1 10 20A2 2 0 1 1 14 20")
    val Copy = glyph("Copy", "M11 3H17Q20 3 20 6V14Q20 17 17 17H11Q8 17 8 14V6Q8 3 11 3Z M4 8V18Q4 21 7 21H14")
    val Hosts = glyph("Hosts", "M5 3H13Q15 3 15 5V10Q15 12 13 12H8L5 15V12H5Q3 12 3 10V5Q3 3 5 3Z M18.5 8H19Q21 8 21 10V16Q21 18 19 18V21L16 18H11Q9 18 9 16V15.5")
    val Folder = glyph("Folder", "M3 8V6Q3 4 5 4H9L11.5 7H19Q21 7 21 9V17Q21 20 18 20H6Q3 20 3 17Z M3 10H21")
    val Branch = glyph("Branch", "M6 3V15 M6 15A3 3 0 1 0 6 21A3 3 0 1 0 6 15 M18 3A3 3 0 1 0 18 9A3 3 0 1 0 18 3 M18 9Q18 16 9 17")
    val Download = glyph("Download", "M12 3V14 M7.5 10L12 14.5L16.5 10 M3 15V16Q3 20 7 20H17Q21 20 21 16V15")
    val Close = glyph("Close", "M6 6L18 18 M6 18L18 6")
    val Check = glyph("Check", "M4 12L10 18L20 6")
    val Send = glyph("Send", "M12 21V4 M5 11L12 4L19 11")
    val Add = glyph("Add", "M4 12H20 M12 4V20")
    val Edit = glyph("Edit", "M11 4H7Q3 4 3 8V17Q3 21 7 21H16Q20 21 20 17V13 M10 11L18 3Q19 2 20 3L21 4Q22 5 21 6L13 14L9 15Z")
    val Search = glyph("Search", "M17 10A7 7 0 1 1 3 10A7 7 0 1 1 17 10 M15 15L21 21")
    val Trash = glyph("Trash", "M3 6H21 M9 6V4Q9 3 10 3H14Q15 3 15 4V6 M5 6L6 18Q6 21 9 21H15Q18 21 18 18L19 6 M10 10V17 M14 10V17")
    val Spark = glyph("Spark", "M10 4Q11 12 19 13Q11 14 10 22Q9 14 1 13Q9 12 10 4Z M19 2V8 M16 5H22")
    val Info = glyph("Info", "M22 12A10 10 0 1 1 2 12A10 10 0 1 1 22 12 M12 11V17 M12 7V7.3")
    val Left = glyph("Left", "M15 5L8 12L15 19")
    val Right = glyph("Right", "M9 5L16 12L9 19")
    val Down = glyph("Down", "M5 9L12 16L19 9")
    val Up = glyph("Up", "M5 15L12 8L19 15")
    val Code = glyph("Code", "M7 7L2 12L7 17 M17 7L22 12L17 17 M14 4L10 20")
    val File = glyph("File", "M7 2H14L20 8V19Q20 22 17 22H7Q4 22 4 19V5Q4 2 7 2Z M14 2V8H20 M8 12H16 M8 16H13")
}
