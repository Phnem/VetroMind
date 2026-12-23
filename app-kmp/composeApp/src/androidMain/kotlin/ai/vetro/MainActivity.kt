package ai.vetro

import ai.vetro.update.AppUpdateManager
import ai.vetro.update.cancelQuietInstall
import ai.vetro.update.scheduleQuietInstall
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
        WindowCompat.setDecorFitsSystemWindows(window, false)
        @Suppress("DEPRECATION")
        window.statusBarColor = Color.TRANSPARENT
        @Suppress("DEPRECATION")
        window.navigationBarColor = Color.TRANSPARENT
        WindowCompat.getInsetsController(window, window.decorView).apply {
            show(WindowInsetsCompat.Type.statusBars())
            isAppearanceLightStatusBars = false
            isAppearanceLightNavigationBars = false
        }
        AndroidPlatformHolder.appContext = WeakReference(applicationContext)
        AndroidPlatformHolder.currentActivity = WeakReference(this)
        receiveRunAlert(intent)
        CrashReport.install(this)
        val report = CrashReport.pending(this)
        if (report != null) CrashReport.show(this, report, ::showApp) else showApp()
    }

    private fun showApp() {
        setContent {
            VetroApp()
        }
    }

    override fun onNewIntent(intent: android.content.Intent) {
        super.onNewIntent(intent)
        receiveRunAlert(intent)
    }

    override fun onResume() {
        super.onResume()
        AndroidPlatformHolder.currentActivity = WeakReference(this)
        AppUpdateManager.onAppResumed()
    }

    override fun onStart() {
        super.onStart()
        cancelQuietInstall()
    }

    override fun onStop() {
        super.onStop()
        if (!isChangingConfigurations) scheduleQuietInstall(applicationContext)
    }
}
