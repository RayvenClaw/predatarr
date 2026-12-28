package at.linuxio.predatarr.ui

import androidx.compose.foundation.border
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.BuildConfig
import at.linuxio.predatarr.data.Status
import at.linuxio.predatarr.data.Theme
import at.linuxio.predatarr.notify.WatchJob

@Composable
fun SetupPage() = SubPage("The app") {
    val shell = shell
    val settings = settings
    Card(spacing = 0.dp, title = "Server") {
        NavRow(shell.api.server.host, parts("signed in", shell.home.link.user.ifEmpty { null }?.let { "as $it" }).replaceFirstChar(Char::uppercase).replace(" · ", " "), Icons.Server) { shell.go(Page.Server) }
        NavRow("Settings of the server", "Account, connections, users, backups and the system", Icons.Sliders) { shell.go(Page.SettingsGroup("")) }
    }
    Card(spacing = 0.dp, title = "App") {
        NavRow("Notifications", if (!settings.watch) "Off" else if (shell.app.notices.allowed()) "On, about twice an hour" else "Not allowed by the phone", Icons.Bell, hintColor = if (settings.watch && !shell.app.notices.allowed()) look.warn else look.muted) { shell.go(Page.Alerts) }
        NavRow("About", "Version ${BuildConfig.VERSION_NAME}, licences, source code", Icons.Info) { shell.go(Page.About) }
    }
    Card(spacing = 0.dp, title = "What it shows") {
        NavRow("Home page", settings.partsHidden(), Icons.Home) { shell.go(Page.HomeParts) }
        NavRow("Pages", settings.pagesHidden(), Icons.List) { shell.go(Page.PagesShown) }
    }
    val opening = mains.filter { settings.shows(it.page) }
    if (opening.size > 1) Choice("Opens with", opening.map { it.page to it.name }, settings.first) { page -> shell.app.store.settings { it.copy(opens = mains.first { main -> main.page == page }.name) } }
    Card(title = "Look") {
        Segments(listOf("System", "Light", "Dark"), settings.theme.ordinal) { i -> shell.app.store.settings { it.copy(theme = Theme.entries[i]) } }
        HuePicker(settings.hue) { hue -> shell.app.store.settings { it.copy(hue = hue) } }
    }
}

@Composable
private fun HuePicker(hue: Int, onPick: (Int) -> Unit) = Chips {
    val dark = look.dark
    for ((i, name) in Look.HUES.withIndex()) {
        val own = Look(dark, i)
        Box(
            Modifier.size(44.dp).tap(CircleShape) { onPick(i) }.then(if (i == hue) Modifier.border(2.dp, own.accent, CircleShape) else Modifier).semantics { contentDescription = name; selected = i == hue }, Alignment.Center,
        ) {
            Box(Modifier.size(32.dp).background(own.accent, CircleShape), Alignment.Center) { if (i == hue) Pic(Icons.Check, own.onAccent, 18.dp) }
        }
    }
}

@Composable
fun AlertsPage() = SubPage("Notifications") {
    val shell = shell
    val settings = settings
    val store = shell.app.store
    val context = LocalContext.current
    fun turn(on: Boolean) {
        store.settings { it.copy(watch = on) }
        WatchJob.arrange(context, on)
    }
    val ask = rememberNotificationAsk { ok -> if (ok) turn(true) else { shell.say("Allow notifications for Predatarr in the phone's settings."); notificationSettings(context) } }
    if (settings.watch && !shell.app.notices.allowed()) Notice("The phone does not let the app notify. Tap to allow it.", Icons.Bell) { notificationSettings(context) }
    Card(spacing = 4.dp) {
        Toggle("Tell me what is new", settings.watch, hint = "The app looks at your server about twice an hour") { on -> if (on) ask() else turn(false) }
        if (settings.watch) {
            Toggle("Downloads to review", settings.watchDownloads) { on -> store.settings { it.copy(watchDownloads = on) } }
            Toggle("Problems", settings.watchProblems) { on -> store.settings { it.copy(watchProblems = on) } }
            Toggle("Upcoming titles to review", settings.watchUpcoming) { on -> store.settings { it.copy(watchUpcoming = on) } }
        }
    }
    Muted("Nothing goes through Google or anybody else, so a message can come late, and only while the phone can reach your server. For messages at once, set up a channel in predatarr itself, such as ntfy or Telegram.", Modifier.padding(horizontal = 6.dp))
}

@Composable
fun ServerPage() = SubPage("Server") {
    val shell = shell
    val context = LocalContext.current
    val home = shell.home
    val status = rememberLoaded<Status>("status") { get("system/status") }.value
    Card(spacing = 2.dp) {
        Fact("Address", home.link.server.trimEnd('/'))
        FactIf("Signed in as", home.link.user)
        FactIf("Version", status?.version)
        Fact("Certificate", if (home.link.pin != null) "Its own, which you have compared" else "Known to this phone")
        Fact("Key", if (home.link.keyId != null) "Made by this app; signing out deletes it" else "One you have entered")
    }
    Card(spacing = 0.dp) { NavRow("Open the web interface", null, Icons.Outside) { shell.site(context, "/") } }
    Button("Sign out", icon = Icons.Leave, danger = true) {
        shell.question = Question(
            "Sign out?", if (home.link.keyId != null) "The app's key is deleted on the server, and this phone forgets the address." else "This phone forgets the address and the key. The key itself stays valid; delete it under Users and keys if nothing else uses it.", "Sign out", danger = true,
        ) {
            shell.run {
                val gone = shell.app.leave()
                WatchJob.arrange(context, false)
                shell.app.store.settings { it.copy(watch = false) }
                shell.anew()
                if (!gone) shell.say("Signed out here, but the server could not be reached. Delete the app's key in the web interface.")
            }
        }
    }
}

// ---- about ----

@Composable
fun AboutPage() = SubPage("About") {
    val shell = shell
    val context = LocalContext.current
    val licences = remember { context.assets.list("licences").orEmpty().toList() }
    Card(title = "Predatarr for Android") {
        Muted("A remote control for a predatarr on your own server. It speaks with that server and with nobody else, collects nothing, and has no ads.")
        Fact("Version", BuildConfig.VERSION_NAME)
    }
    Card(spacing = 0.dp, title = "Licences") {
        Muted("Copyright (C) 2026 RayvenClaw", Modifier.padding(top = 6.dp))
        Muted("Predatarr is free software under the GNU General Public License, version 3 only: you may use it, change it and pass it on under the same terms. It comes without any warranty.", Modifier.padding(top = 6.dp))
        NavRow("Source code", BuildConfig.SOURCE_URL.removePrefix("https://"), Icons.Outside) { shell.web(context, BuildConfig.SOURCE_URL) }
        licences.forEachIndexed { i, file -> NavRow(titles[file] ?: file, icon = Icons.Doc) { shell.go(Page.OneLicence(i)) } }
    }
}

private val titles = mapOf(
    "predatarr.txt" to "Predatarr: GPL, version 3", "apache-2.0.txt" to "Android, Compose, Media3, Kotlin and OkHttp: Apache License 2.0", "kotlin.txt" to "Kotlin: notices", "lucide.txt" to "Icons: Lucide, ISC",
    "public-suffix-list.txt" to "Public Suffix List: MPL 2.0", "anime4k.txt" to "Anime4K shaders: MIT and Unlicense", "fidelityfx.txt" to "AMD FidelityFX FSR and CAS: MIT",
)

/** The text of a licence. Some are long: only what is seen is made. */
@Composable
fun LicencePage(at: Int) {
    val shell = shell
    val context = LocalContext.current
    val file = remember(at) { context.assets.list("licences").orEmpty().getOrNull(at) } ?: return
    val paragraphs = remember(file) { context.assets.open("licences/$file").bufferedReader().use { it.readText() }.split(Regex("\n\\s*\n")).map { it.trim('\n') }.filter(String::isNotBlank) }
    Column(Modifier.fillMaxSize()) {
        TopBar(titles[file] ?: file, { shell.back() })
        LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(Sizes.pad)) { items(paragraphs) { Muted(it, Modifier.padding(bottom = 12.dp)) } }
    }
}
