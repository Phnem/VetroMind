package ai.vetro

import ai.vetro.update.AppUpdateManager
import android.graphics.Color
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import java.lang.ref.WeakReference

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Keep the system status bar visible (no ActionBar header via Theme.Material.NoActionBar).
        WindowCompat.setDecorFitsSystemWindows(window, true)
        @Suppress("DEPRECATION")
        window.statusBarColor = Color.parseColor("#0B0C0E")
        @Suppress("DEPRECATION")
        window.navigationBarColor = Color.parseColor("#0B0C0E")
        WindowCompat.getInsetsController(window, window.decorView).apply {
            show(WindowInsetsCompat.Type.statusBars())
            isAppearanceLightStatusBars = false
            isAppearanceLightNavigationBars = false
        }
        AndroidPlatformHolder.appContext = WeakReference(applicationContext)
        setContent {
            VetroApp()
        }
    }

    override fun onResume() {
        super.onResume()
        AppUpdateManager.onAppResumed()
    }
}
