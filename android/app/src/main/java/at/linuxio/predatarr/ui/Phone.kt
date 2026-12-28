package at.linuxio.predatarr.ui

import android.Manifest
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.os.Build
import android.provider.Settings as PhoneSettings
import android.view.ViewGroup
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.DialogWindowProvider
import androidx.core.net.toUri
import androidx.core.view.WindowCompat

// What the pages need from the phone.

val wholeScreen = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)

@Composable
fun DialogBars(dark: Boolean) {
    val view = LocalView.current
    // before its first picture: how it comes and what it dims is drawn in it, and the phone shall add nothing of its own
    DisposableEffect(view) {
        (view.parent as? DialogWindowProvider)?.window?.run {
            setWindowAnimations(0)
            setDimAmount(0f)
            setLayout(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
        }
        onDispose { }
    }
    LaunchedEffect(view, dark) {
        val window = (view.parent as? DialogWindowProvider)?.window ?: return@LaunchedEffect
        WindowCompat.getInsetsController(window, view).run {
            isAppearanceLightStatusBars = !dark
            isAppearanceLightNavigationBars = !dark
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
val typing: Boolean @Composable get() = WindowInsets.isImeVisible

/** Opens a web page in the browser. */
fun Shell.web(context: Context, address: String) = try {
    context.startActivity(Intent(Intent.ACTION_VIEW, address.toUri()).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
} catch (_: ActivityNotFoundException) {
    say("There is no browser on this phone.")
}

/** The page of the web interface at [path], for what the app does not do. */
fun Shell.site(context: Context, path: String) = web(context, home.link.server.trimEnd('/') + path)

fun notificationSettings(context: Context) = context.startActivity(
    Intent(PhoneSettings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(PhoneSettings.EXTRA_APP_PACKAGE, context.packageName).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
)

/** Asks whether the app may notify. */
@Composable
fun rememberNotificationAsk(onAnswer: (Boolean) -> Unit): () -> Unit {
    val shell = shell
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { onAnswer(it) }
    return { if (shell.app.notices.allowed()) onAnswer(true) else if (Build.VERSION.SDK_INT >= 33) ask.launch(Manifest.permission.POST_NOTIFICATIONS) else onAnswer(false) }
}
