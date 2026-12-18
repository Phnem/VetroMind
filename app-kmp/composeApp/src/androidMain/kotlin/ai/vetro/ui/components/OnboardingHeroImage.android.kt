package ai.vetro.ui.components

import ai.vetro.app.R
import android.graphics.BitmapFactory
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext

@Composable
actual fun rememberOnboardingHeroBitmap(): ImageBitmap? {
    val context = LocalContext.current
    return remember(context) {
        runCatching {
            BitmapFactory.decodeResource(context.resources, R.drawable.onboarding_hero)?.asImageBitmap()
        }.getOrNull()
    }
}

@Composable
internal actual fun heroFont() = androidx.compose.ui.text.font.FontFamily(
    androidx.compose.ui.text.font.Font(R.font.bebas_neue)
)
