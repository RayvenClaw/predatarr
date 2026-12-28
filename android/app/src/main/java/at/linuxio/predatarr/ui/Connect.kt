package at.linuxio.predatarr.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.activity.compose.BackHandler
import at.linuxio.predatarr.data.Link
import at.linuxio.predatarr.data.Seen
import at.linuxio.predatarr.data.SignIn
import at.linuxio.predatarr.data.Untrusted
import at.linuxio.predatarr.data.address
import java.io.IOException
import okhttp3.HttpUrl

private enum class Step { ADDRESS, CERTIFICATE, PASSWORD, CODE, KEY }

/**
 * The way to a server: its address, its certificate if this phone does not know who made it, and who signs in. [why] is there if
 * the app was in already and is not let in any more.
 */
@Composable
fun ConnectPage(old: Link?, why: IOException?) {
    val shell = shell
    val app = shell.app
    var step by remember { mutableStateOf(if (why is Untrusted) Step.CERTIFICATE else Step.ADDRESS) }
    var typed by rememberSaveable { mutableStateOf(old?.server?.trimEnd('/').orEmpty()) }
    var user by rememberSaveable { mutableStateOf(old?.user.orEmpty()) }
    // these are never written down, not even for a turned phone
    var password by remember { mutableStateOf("") }
    var code by remember { mutableStateOf("") }
    var key by remember { mutableStateOf("") }
    var trouble by remember { mutableStateOf<String?>(null) }
    var server by remember { mutableStateOf<HttpUrl?>(null) }
    var pin by remember { mutableStateOf(old?.pin) }
    var seen by remember { mutableStateOf((why as? Untrusted)?.seen) }
    var way by remember { mutableStateOf<SignIn?>(null) }

    /** What goes wrong here is said at the field, not in passing. */
    fun attempt(work: suspend () -> Unit) {
        if (shell.busy) return
        trouble = null
        shell.run {
            try {
                work()
            } catch (e: Untrusted) {
                seen = e.seen
                step = Step.CERTIFICATE
            } catch (e: IOException) {
                trouble = e.message ?: "That did not work."
            }
        }
    }

    fun enter(answer: Pair<Link, String>) {
        app.enter(answer.first, answer.second)
        shell.anew()
    }

    fun look() = attempt {
        val url = address(typed)
        server = url // before the probe: the page about the certificate names it
        val next = SignIn(url, pin)
        next.probe()
        way = next
        step = Step.PASSWORD
    }

    fun back() {
        trouble = null
        step = when (step) { Step.CODE, Step.KEY -> Step.PASSWORD; else -> Step.ADDRESS }
    }
    BackHandler(step != Step.ADDRESS) { back() }

    Box(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing), Alignment.TopCenter) {
        Column(Modifier.fillMaxSize().widthIn(max = 560.dp).verticalScroll(rememberScrollState()).padding(Sizes.pad), Arrangement.spacedBy(14.dp)) {
            if (step != Step.ADDRESS) IconButton(Icons.Back, "Back", ground = look.surface) { back() }
            BusyLine()
            when (step) {
                Step.ADDRESS -> {
                    if (why != null) Notice("The key this app had does not work any more. It may have been deleted, or has run out. Sign in again.", title = "Signed out")
                    else IconTile(Icons.Server, 72.dp)
                    Head("Connect to your Predatarr", "This app is a remote control for a predatarr that runs on your own server. Nothing goes anywhere else.")
                    Field(typed, { typed = it; pin = null }, "Address", placeholder = "https://192.168.1.10:9797", hint = "As it is in the browser on your computer.", error = trouble, typed = Typed.ADDRESS, last = true, now = old == null, onDone = { look() })
                    Next("Continue") { look() }
                }
                Step.CERTIFICATE -> seen?.let { Certificate(it, changed = why is Untrusted, server = server?.host ?: old?.server.orEmpty()) {
                    pin = it.pin
                    if (why is Untrusted) attempt { app.trust(it.pin); shell.shut = null } else look()
                } }
                Step.PASSWORD -> {
                    Head("Sign in", "With the name and password of an administrator, as in the browser.")
                    Field(user, { user = it }, "User name", typed = Typed.CODE, now = user.isEmpty())
                    val go = {
                        if (user.isBlank() || password.isEmpty()) trouble = "Type both, the name and the password." else attempt {
                            val answer = way!!.password(user, password, app.device)
                            if (answer != null) enter(answer) else { code = ""; step = Step.CODE }
                            password = ""
                        }
                    }
                    Field(password, { password = it }, "Password", typed = Typed.SECRET, last = true, error = trouble, onDone = go)
                    Next("Sign in", go)
                    Muted("The password is used once and not kept. The app gets an API key of its own, “Android app (${app.device})”, which you can delete at any time under Settings, Users and keys.")
                    TextButton("Use an API key instead") { trouble = null; step = Step.KEY }
                }
                Step.CODE -> {
                    Head("Second step", "The code from your authenticator app, or one of your recovery codes.")
                    val go = { attempt { enter(way!!.code(code, app.device)) } }
                    Field(code, { code = it }, "Code", typed = Typed.CODE, last = true, now = true, error = trouble, onDone = go)
                    Next("Continue", go)
                }
                Step.KEY -> {
                    Head("Use an API key", "For a predatarr behind a proxy that signs people in, or if this phone shall only look: a key that can only read is enough for that. Make one in the web interface under Settings, Users and keys.")
                    val go = { attempt { enter(way!!.key(key)) } }
                    Field(key, { key = it }, "API key", placeholder = "pdt_…", typed = Typed.SECRET, last = true, now = true, error = trouble, onDone = go)
                    Next("Continue", go)
                }
            }
        }
    }
}

@Composable
private fun Head(title: String, text: String) {
    Text(title, Modifier.semantics { heading() }, look.text, style = Type.main.atMost(34.dp))
    Muted(text)
}

@Composable
private fun Next(text: String, onClick: () -> Unit) = Button(text, Modifier.fillMaxWidth(), primary = true, enabled = !shell.busy, onClick = onClick)

/** The one moment in which somebody could step in between: so the person compares. */
@Composable
private fun Certificate(seen: Seen, changed: Boolean, server: String, onTrust: () -> Unit) {
    if (changed) Notice("The server shows another certificate than before. That is right if you have replaced it or set predatarr up anew. If not, somebody may be reading along.", danger = true, title = "The certificate has changed")
    Head("Is this your server?", "Predatarr has made its certificate itself, so this phone cannot tell on its own whether $server is really yours.")
    Card(title = "Fingerprint of the certificate (SHA-256)") {
        SelectionContainer { Text(seen.fingerprint.chunked(24).joinToString("\n") { it.trimEnd(':') }, style = Type.label.copy(fontFamily = FontFamily.Monospace)) }
    }
    Muted("Compare it: open predatarr in the browser on your computer, click the sign left of the address, and look at the certificate. If the fingerprint is the same, it is your server. The app then remembers it and does not ask again.")
    Next("It is the same", onTrust)
}
