package ai.vetro.ui.components

import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.toComposeImageBitmap
import javax.imageio.ImageIO

@Composable
actual fun rememberOnboardingHeroBitmap(): ImageBitmap? = remember {
    runCatching {
        val stream = Thread.currentThread().contextClassLoader?.getResourceAsStream("onboarding_hero.jpg")
            ?: object {}.javaClass.classLoader?.getResourceAsStream("onboarding_hero.jpg")
        stream?.use { ImageIO.read(it)?.toComposeImageBitmap() }
    }.getOrNull()
}
