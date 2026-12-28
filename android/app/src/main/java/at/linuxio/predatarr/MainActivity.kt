package at.linuxio.predatarr

import android.app.UiModeManager
import android.content.Intent
import android.content.res.Configuration
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.toArgb
import androidx.core.graphics.drawable.toDrawable
import at.linuxio.predatarr.data.Theme
import at.linuxio.predatarr.notify.DOWNLOADS
import at.linuxio.predatarr.notify.PROBLEMS
import at.linuxio.predatarr.notify.UPCOMING
import at.linuxio.predatarr.notify.WatchJob
import at.linuxio.predatarr.ui.Frame
import at.linuxio.predatarr.ui.Look
import at.linuxio.predatarr.ui.Nav
import at.linuxio.predatarr.ui.Page
import at.linuxio.predatarr.ui.Shell
import at.linuxio.predatarr.ui.first

class MainActivity : ComponentActivity() {
    /** What a notification has opened the app for, until it is shown. */
    private var order by mutableStateOf<String?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val app = application as App
        if (savedInstanceState == null) order = intent.action
        dress(app.store.settings.value.theme.dark(resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES))
        swift()
        WatchJob.arrange(this, app.store.settings.value.watch && app.home.value != null)
        setContent {
            val settings by app.store.settings.collectAsState()
            val dark = settings.theme.dark(isSystemInDarkTheme())
            LaunchedEffect(dark) { dress(dark) }
            LaunchedEffect(settings.theme) { tell(settings.theme) }
            val nav = rememberSaveable(saver = Nav.saver) { Nav().apply { choose(settings.first) } }
            val scope = rememberCoroutineScope()
            val shell = remember { Shell(app, nav, scope) }
            LaunchedEffect(order) {
                if (app.home.value != null) when (order?.removePrefix(OPEN)) {
                    DOWNLOADS -> { shell.downloads = 0; shell.go(Page.Downloads) }
                    PROBLEMS -> shell.go(Page.Problems)
                    UPCOMING -> shell.go(Page.Upcoming)
                }
                order = null
            }
            Frame(shell)
        }
    }

    /** What is seen around the pages: the signs in the phone's bars, and the ground before the first page. */
    private fun dress(dark: Boolean) {
        val style = if (dark) SystemBarStyle.dark(0) else SystemBarStyle.light(0, 0)
        enableEdgeToEdge(style, style)
        window.setBackgroundDrawable(Look(dark, 0).bg.toArgb().toDrawable())
    }

    /** The phone itself draws what is seen while the app starts. Since Android 12 it remembers whether that shall be dark. */
    private fun tell(theme: Theme) {
        if (Build.VERSION.SDK_INT >= 31) getSystemService(UiModeManager::class.java).setApplicationNightMode(
            when (theme) {
                Theme.SYSTEM -> UiModeManager.MODE_NIGHT_AUTO
                Theme.LIGHT -> UiModeManager.MODE_NIGHT_NO
                Theme.DARK -> UiModeManager.MODE_NIGHT_YES
            },
        )
    }

    /** Some phones show an app like this one 60 pictures a second though they can do 120. They may still go lower to save power. */
    private fun swift() {
        @Suppress("DEPRECATION") val screen = windowManager.defaultDisplay ?: return
        val now = screen.mode
        val best = screen.supportedModes.filter { it.physicalWidth == now.physicalWidth && it.physicalHeight == now.physicalHeight }.maxByOrNull { it.refreshRate } ?: return
        window.attributes = window.attributes.apply { preferredDisplayModeId = best.modeId }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        order = intent.action
    }

    companion object {
        const val OPEN = "at.linuxio.predatarr.OPEN."
    }
}
