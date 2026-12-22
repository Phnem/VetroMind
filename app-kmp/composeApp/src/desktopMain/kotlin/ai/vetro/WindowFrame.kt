package ai.vetro

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import com.sun.jna.Library
import com.sun.jna.Native
import com.sun.jna.Pointer
import com.sun.jna.ptr.IntByReference

internal interface DesktopWindowManager : Library {
    fun DwmSetWindowAttribute(window: Pointer, attribute: Int, value: IntByReference, size: Int): Int
}

private val dwm by lazy { Native.load("dwmapi", DesktopWindowManager::class.java) }

/** Windows draws the title bar itself, white unless told otherwise. Colours need Windows 11; older ones only go dark. */
internal fun paintTitleBar(window: java.awt.Window, dark: Boolean, top: Color) {
    if (!System.getProperty("os.name").startsWith("Windows") || !window.isDisplayable) return
    runCatching {
        val handle = Native.getWindowPointer(window)
        fun set(attribute: Int, value: Int) { dwm.DwmSetWindowAttribute(handle, attribute, IntByReference(value), 4) }
        fun colorRef(color: Color): Int = color.toArgb().let { (it and 0xFF00) or (it shr 16 and 0xFF) or (it and 0xFF shl 16) }
        set(20, if (dark) 1 else 0) // immersive dark mode: light text and buttons
        set(34, colorRef(top)) // border
        set(35, colorRef(top)) // caption
        set(36, colorRef(if (dark) Color(0xFFE8EAED) else Color(0xFF141416))) // caption text
    }
}
