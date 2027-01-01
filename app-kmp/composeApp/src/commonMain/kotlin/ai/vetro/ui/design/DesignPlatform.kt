package ai.vetro.ui.design

import androidx.compose.ui.graphics.ImageBitmap

/** ARGB pixels, alpha not multiplied in, row by row. */
internal expect fun pixelsToImage(pixels: IntArray, width: Int, height: Int): ImageBitmap
