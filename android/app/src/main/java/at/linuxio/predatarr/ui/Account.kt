package at.linuxio.predatarr.ui

import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Api
import at.linuxio.predatarr.data.Refused
import at.linuxio.predatarr.data.SignIn
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.gen.*
import java.io.IOException
import kotlinx.coroutines.DelicateCoroutinesApi
import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.launch

// Who may sign in, and how. The server lets a password, a second step and a passkey only be changed by a person who is
// signed in, not by a key. So the password is asked for once, and the session it gives lasts as long as the page.

/** A group of settings, and what is in it. */
private class Group(val title: String, val parts: List<Part>)
private class Part(val id: String, val title: String, val hint: String, val icon: androidx.compose.ui.graphics.vector.ImageVector, val body: @Composable ColumnScope.() -> Unit)

private val groups by lazy {
    mapOf(
        "account" to Group("Account", listOf(
            Part("password", "Password and second step", "Change them, and look after your passkeys", Icons.Lock) { AccountSettings() },
            Part("sessions", "Sessions", "Browsers that are signed in", Icons.Screen) { SessionSettings() },
        )),
        "connections" to Group("Connections", listOf(
            Part("usenet", "Usenet", "Providers, limits of streams, and how many connections you need", Icons.Server) { UsenetSettings() },
            Part("proxies", "Proxies", "For indexers and Usenet traffic, VPNs too", Icons.Shield) { ProxySettings() },
            Part("download-clients", "Download clients", "SABnzbd and NZBGet", Icons.Download) { ClientSettings() },
            Part("notifications", "Messages", "By ntfy, a webhook or email", Icons.Bell) { ChannelSettings() },
            Part("media-servers", "Media servers", "Jellyfin, Emby and Plex", Icons.Tv) { MediaServerSettings() },
        )),
        "access" to Group("Users and keys", listOf(
            Part("users", "Users", "Who can sign in, and what they may do", Icons.Users) { UserSettings() },
            Part("api-keys", "API keys", "For scripts and other tools", Icons.Key) { KeySettings("api-keys") },
            Part("ai-keys", "AI keys", "For an AI agent that may only read", Icons.Sparkles) { KeySettings("ai-keys") },
        )),
        "data" to Group("Data and backups", listOf(
            Part("backup", "Backup", "Save the configuration or the database, and restore one", Icons.Archive) { BackupSettings() },
            Part("snapshots", "Scheduled snapshots", "Copies of the database, written by themselves", Icons.Clock) { SnapshotSettings() },
            Part("storage", "Storage", "How full the volume is, and what uses the space", Icons.Disk) { StorageSettings() },
            Part("retention", "How long records are kept", "Logs, statistics and history", Icons.History) { RetentionSettings() },
        )),
        "system" to Group("System", listOf(
            Part("updates", "Updates", "Look for new versions, and see what is new", Icons.Up) { UpdateSettings() },
            Part("status", "Status", "Version, jobs, the check of the database, and what is logged", Icons.Gauge) { StatusSettings() },
            Part("install", "Certificate", "For other devices that shall trust this server", Icons.Lock) { CertificateSettings() },
            Part("audit", "Audit log", "Sign-ins and changes, by whom", Icons.List) { },
        )),
    )
}
/** Other names the web interface has for the same place. */
private val aliases = mapOf("two-factor" to "password", "passkeys" to "password", "parts" to "storage", "database" to "data")

/** A group of settings, or one part of it. Anything else is the list of all groups. */
@Composable
fun SettingsGroupPage(id: String) {
    val shell = shell
    val at = aliases[id] ?: id
    if (at == "audit") { AuditPage(); return }
    val group = groups[at]
    val part = groups.values.flatMap { it.parts }.firstOrNull { it.id == at }
    SubPage(group?.title ?: part?.title ?: "Settings") {
        if (part != null) part.body(this)
        else for (one in if (group != null) listOf(group) else groups.values) Card(spacing = 0.dp, title = one.title.takeIf { group == null }) {
            for (p in one.parts) NavRow(p.title, p.hint, p.icon) { shell.go(Page.SettingsGroup(p.id)) }
        }
    }
}

// ---- oneself ----

@OptIn(DelicateCoroutinesApi::class)
@Composable
private fun ColumnScope.AccountSettings() {
    val shell = shell
    val context = LocalContext.current
    val link = shell.home.link
    var me by remember { mutableStateOf<Api?>(null) }
    // signed out again when the page is left; the page's own scope is gone by then
    DisposableEffect(me) { val used = me; onDispose { if (used != null) GlobalScope.launch { runCatching { used.order("auth/logout") } } } }
    val api = me
    if (api != null) { PasswordCard(api); SecondStep(api); Passkeys(api); return }
    val signIn = remember { SignIn(shell.api.server, link.pin) }
    var user by rememberSaveable { mutableStateOf(link.user) }
    var password by remember { mutableStateOf("") }
    var code by remember { mutableStateOf("") }
    var asked by remember { mutableStateOf(false) }
    var trouble by remember { mutableStateOf<String?>(null) }
    fun enter() = shell.run {
        trouble = null
        try { if (asked) me = signIn.enter(code) else { me = signIn.enter(user, password); asked = me == null; password = "" } }
        catch (e: IOException) { trouble = e.message; code = ""; if ((e as? Refused)?.code == "two_factor_expired") asked = false }
    }
    Card(title = "Is it you?") {
        Muted("The server lets only a person change these, not the key this app has. The password is used once and not kept.")
        if (!asked) {
            Field(user, { user = it }, "User name", typed = Typed.ADDRESS)
            Field(password, { password = it }, "Password", typed = Typed.SECRET, last = true, error = trouble, onDone = { enter() })
        } else Field(code, { code = it }, "Code", hint = "From your authenticator app, or a recovery code.", last = true, now = true, error = trouble, onDone = { enter() })
        Button("Go on", Modifier.fillMaxWidth(), primary = true, enabled = !shell.busy && if (asked) code.isNotBlank() else user.isNotBlank() && password.isNotEmpty()) { enter() }
    }
    Card(spacing = 0.dp) { NavRow("In the browser instead", "If you sign in with a passkey or through a proxy", Icons.Outside) { shell.site(context, "/settings/account") } }
}

private fun passwordFault(text: String) = "12 to 256 characters. A passphrase works well.".takeIf { text.codePointCount(0, text.length) !in 12..256 }

@Composable
private fun PasswordCard(api: Api) = Card(title = "Password") {
    val shell = shell
    var now by remember { mutableStateOf("") }
    var next by remember { mutableStateOf("") }
    var again by remember { mutableStateOf("") }
    Field(now, { now = it }, "Current password", typed = Typed.SECRET)
    Field(next, { next = it }, "New password", hint = "12 to 256 characters. A passphrase works well.", error = passwordFault(next).takeIf { next.isNotEmpty() }, typed = Typed.SECRET)
    Field(again, { again = it }, "New password once more", error = "They are not the same.".takeIf { again.isNotEmpty() && again != next }, typed = Typed.SECRET, last = true)
    Button("Change the password", Modifier.fillMaxWidth(), Icons.Check, enabled = !shell.busy && now.isNotEmpty() && passwordFault(next) == null && again == next) {
        shell.run { api.change("POST", "auth/password", PasswordChange(currentPassword = now, newPassword = next)); now = ""; next = ""; again = ""; shell.say("Changed. Every other session was signed out. This app stays signed in.") }
    }
}

@Composable
private fun SecondStep(api: Api) {
    val shell = shell
    val context = LocalContext.current
    val copy = rememberCopy()
    var status by remember { mutableStateOf<TwoFactorStatus?>(null) }
    var setup by remember { mutableStateOf<TwoFactorSetup?>(null) }
    var doing by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var code by remember { mutableStateOf("") }
    var codes by remember { mutableStateOf<List<String>>(emptyList()) }
    suspend fun look() { status = api.get("auth/2fa"); doing = ""; setup = null; password = ""; code = "" }
    LaunchedEffect(api) { shell.run { look() } }
    Card(title = "Second step") {
        if (codes.isNotEmpty()) {
            Notice("They are shown only once. Keep them away from the device your authenticator app is on. Each one signs you in once if you lose that app.", title = "Save your recovery codes")
            Text(codes.joinToString("\n"))
            Button("Copy them", Modifier.fillMaxWidth(), Icons.Copy) { copy(codes.joinToString("\n"), "Copied.") }
            Button("I have saved them", Modifier.fillMaxWidth(), Icons.Check, primary = true) { codes = emptyList() }
            return@Card
        }
        val now = status ?: return@Card Muted("Loading…")
        val plan = setup
        when {
            plan != null -> {
                Muted("Add it to an authenticator app, then type the six digits the app shows.")
                Button("Open it in an app on this phone", Modifier.fillMaxWidth(), Icons.Outside, primary = true) {
                    try { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(plan.uri))) } catch (_: ActivityNotFoundException) { shell.say("There is no authenticator app on this phone. Scan the code with another one.") }
                }
                QrCode(plan.qr)
                Secret(plan.secret, "Key")
                Field(code, { code = it }, "Code from the app", typed = Typed.NUMBER, last = true)
                Button("Turn it on", Modifier.fillMaxWidth(), Icons.Check, primary = true, enabled = !shell.busy && code.trim().length == 6) {
                    shell.run { try { val r: RecoveryCodes = api.send("POST", "auth/2fa/enable", TwoFactorEnableRequest(code.trim())); codes = r.recoveryCodes; look() } catch (e: Refused) { code = ""; throw e } }
                }
                TextButton("Cancel") { setup = null }
            }
            doing.isNotEmpty() -> {
                Muted(when (doing) { "on" -> "Confirm your password first."; "off" -> "From then on your password alone signs you in."; else -> "The codes you have now stop working." })
                Field(password, { password = it }, "Password", typed = Typed.SECRET, last = doing == "on")
                if (doing != "on") Field(code, { code = it }, "Code", hint = "From your authenticator app, or a recovery code.", last = true)
                Button(when (doing) { "on" -> "Go on"; "off" -> "Turn it off"; else -> "Make new codes" }, Modifier.fillMaxWidth(), primary = doing != "off", danger = doing == "off", enabled = !shell.busy && password.isNotEmpty() && (doing == "on" || code.isNotBlank())) {
                    shell.run {
                        val sure = TwoFactorConfirm(code = code.trim(), password = password)
                        try {
                            when (doing) {
                                "on" -> { setup = api.send("POST", "auth/2fa/setup", TwoFactorSetupRequest(password)); doing = "" }
                                "off" -> { api.change("POST", "auth/2fa/disable", sure); look(); shell.say("It is off.") }
                                else -> { val r: RecoveryCodes = api.send("POST", "auth/2fa/recovery-codes", sure); codes = r.recoveryCodes; look() }
                            }
                        } finally { password = ""; code = "" }
                    }
                }
                TextButton("Cancel") { doing = "" }
            }
            now.enabled -> {
                Text("On${now.enabledAt?.let { " since ${day(it)}" }.orEmpty()}. ${count(now.recoveryCodesLeft, "recovery code")} left.")
                if (now.recoveryCodesLeft < 3) Notice("Make new ones before you run out.", title = "Few recovery codes are left")
                Button("New recovery codes", Modifier.fillMaxWidth(), Icons.Refresh) { doing = "codes" }
                Button("Turn it off", Modifier.fillMaxWidth(), danger = true) { doing = "off" }
            }
            else -> {
                Muted("Asks for a code from an authenticator app after your password, so a stolen password alone signs nobody in.")
                Button("Turn it on", Modifier.fillMaxWidth(), Icons.Shield) { doing = "on" }
            }
        }
    }
}

/** Dark on white whatever the look is, with the quiet edge around it: that is how scanners want it. */
@Composable
private fun ColumnScope.QrCode(rows: List<String>) = Canvas(Modifier.size(220.dp).align(Alignment.CenterHorizontally).background(Color.White).semantics { contentDescription = "Code to scan with an authenticator app" }) {
    val one = size.width / (rows.size + 8)
    rows.forEachIndexed { y, row -> row.forEachIndexed { x, cell -> if (cell == '1') drawRect(Color.Black, Offset((x + 4) * one, (y + 4) * one), Size(one + 0.5f, one + 0.5f)) } }
}

@Composable
private fun Passkeys(api: Api) {
    val shell = shell
    val context = LocalContext.current
    var all by remember { mutableStateOf<List<PasskeyOut>?>(null) }
    var opened by remember { mutableStateOf<PasskeyOut?>(null) }
    var naming by remember { mutableStateOf<PasskeyOut?>(null) }
    suspend fun look() { all = api.get("auth/passkeys") }
    LaunchedEffect(api) { shell.run { look() } }
    Card(spacing = 4.dp, title = "Passkeys") {
        Muted("Sign in to the web interface with a fingerprint, a face or a PIN. The password keeps working.")
        for (one in all.orEmpty()) NavRow(one.name, parts("added ${day(one.createdAt)}", one.lastUsedAt?.let { "used ${day(it)}" }, if (one.backedUp) "synced" else null, "for ${one.rpId}").upper(), Icons.Finger) { opened = one }
        NavRow("Add one in the browser", "A passkey belongs to a web address, so only a browser can make it", Icons.Outside) { shell.site(context, "/settings/account#settings-passkeys") }
    }
    DeedSheet(opened?.name, { opened = null }, opened?.let { one -> listOf(
        Deed(Icons.Pencil, "Rename", null) { naming = one },
        Deed(Icons.Trash, "Remove", "It no longer signs you in", danger = true) { shell.question = Question("Remove ${one.name}?", "It stops signing you in here. The passkey on the device itself stays, so remove it there too.", "Remove", danger = true) { shell.run { api.delete("auth/passkeys/${one.id}"); look() } } },
    ) }.orEmpty())
    AskText(naming != null, "Rename the passkey", "Name", naming?.name.orEmpty(), may = { it.trim().length in 1..64 }, onClose = { naming = null }) { name -> val one = naming; if (one != null) shell.run { api.change("PATCH", "auth/passkeys/${one.id}", PasskeyRename(name)); look() } }
}

@Composable
private fun ColumnScope.SessionSettings() {
    val shell = shell
    val now = now
    val loaded = rememberLoaded<List<SessionInfo>>("sessions", Topic.SETUP) { get("sessions") }
    Note("Browsers that are signed in to Predatarr. This app is not among them, as it has a key of its own.")
    Await(loaded) { all ->
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            fun end(some: List<SessionInfo>, said: String) = shell.run {
                try { for (one in some) try { shell.api.delete("sessions/${one.id}") } catch (e: Refused) { if (e.status != 404) throw e } } finally { shell.app.live.bump(Topic.SETUP) }
                shell.say(said)
            }
            if (all.isEmpty()) Muted("No browser is signed in.")
            else Card(spacing = 12.dp) {
                for (one in all.sortedByDescending { it.lastSeenAt }) Row(verticalAlignment = Alignment.CenterVertically) {
                    Lines(parts(one.username, one.device), parts("seen ${ago(one.lastSeenAt, now)}", one.ip), "Signed in ${moment(one.createdAt)}, until ${moment(one.expiresAt)}")
                    TextButton("End", ends = true) { shell.question = Question("End this session?", "The browser that signed in as ${one.username} on ${moment(one.createdAt)} is signed out at once.", "End it", danger = true) { end(listOf(one), "Signed out.") } }
                }
            }
            val mine = all.filter { it.username == shell.home.link.user }
            if (mine.isNotEmpty() && mine.size < all.size) Button("End my own (${mine.size})", Modifier.fillMaxWidth(), Icons.Leave) { shell.question = Question("Sign yourself out of ${count(mine.size, "browser")}?", "Keys are not affected.", "Sign out", danger = true) { end(mine, "Signed out.") } }
            if (all.size > 1) Button("End all of them (${all.size})", Modifier.fillMaxWidth(), Icons.Leave, danger = true) { shell.question = Question("End ${count(all.size, "session")}, of every user?", "Every browser is signed out at once. Keys are not affected, so this app stays signed in.", "End them", danger = true) { end(all, "Every browser is signed out.") } }
        }
    }
}

// ---- others ----

@Composable
private fun ColumnScope.UserSettings() {
    val shell = shell
    val now = now
    val loaded = rememberLoaded<List<UserInfo>>("users", Topic.SETUP) { get("users") }
    var opened by remember { mutableStateOf<UserInfo?>(null) }
    var naming by remember { mutableStateOf<UserInfo?>(null) }
    var locking by remember { mutableStateOf<UserInfo?>(null) }
    var adding by remember { mutableStateOf(false) }
    val nameRule = Regex("[A-Za-z0-9._@+-]{1,256}")
    fun act(said: String, work: suspend () -> Unit) = shell.run { try { work() } finally { shell.app.live.bump(Topic.SETUP) }; shell.say(said) }
    Note("Admins can change everything. Viewers only watch the NZB library, in the browser. You cannot delete yourself or the last admin.")
    Await(loaded) { all ->
        Card(spacing = 12.dp) {
            for (u in all) NavRow(u.username, parts("signed in ${ago(u.lastLoginAt, now)}", if (u.twoFactor) "second step on" else null, if (u.passkeys > 0) count(u.passkeys, "passkey") else null, if (u.sessions > 0) count(u.sessions, "session") else null).upper(), Icons.User, trailing = { Tag(if (u.role == "admin") "Admin" else "Viewer") }) { opened = u }
        }
    }
    Button("Add a user", Modifier.fillMaxWidth(), Icons.Plus) { adding = true }
    DeedSheet(opened?.username, { opened = null }, opened?.let { u ->
        val me = u.username == shell.home.link.user
        val admin = u.role == "admin"
        listOfNotNull(
            Deed(Icons.Pencil, "Rename", null) { naming = u },
            Deed(Icons.Lock, "New password", if (me) "Your browsers are signed out" else "They are signed out everywhere") { locking = u },
            if (u.twoFactor) Deed(Icons.Shield, "Turn off the second step", "If they lost their codes") { shell.question = Question("Turn off the second step of ${u.username}?", "Use this when they lost their codes. They can turn it on again.", "Turn it off", danger = true) { act("It is off.") { shell.api.delete("users/${u.id}/two-factor") } } } else null,
            if (u.passkeys > 0) Deed(Icons.Finger, "Remove the passkeys", "If a device was lost") { shell.question = Question("Remove the passkeys of ${u.username}?", "The password still signs them in, and they can add passkeys again.", "Remove them", danger = true) { act("They are gone.") { shell.api.delete("users/${u.id}/passkeys") } } } else null,
            if (!me) Deed(Icons.Users, if (admin) "Make a viewer" else "Make an admin", null) { shell.question = Question("Make ${u.username} ${if (admin) "a viewer" else "an admin"}?", (if (admin) "They can then only watch the NZB library." else "They can then see and change everything, users and keys too.") + " They are signed out everywhere.", if (admin) "Make a viewer" else "Make an admin") { act("Done.") { shell.api.change("PATCH", "users/${u.id}", UpdateUser(role = if (admin) "viewer" else "admin")) } } } else null,
            if (!me) Deed(Icons.Trash, "Delete", "Their sessions end at once", danger = true) { shell.question = Question("Delete ${u.username}?", "Their sessions end at once. This cannot be undone.", "Delete", danger = true) { act("${u.username} is deleted.") { shell.api.delete("users/${u.id}") } } } else null,
        )
    }.orEmpty())
    AskText(naming != null, "Rename ${naming?.username}", "User name", naming?.username.orEmpty(), hint = "Letters, digits and . _ - @ +", typed = Typed.ADDRESS, may = { nameRule.matches(it.trim()) }, onClose = { naming = null }) { name -> naming?.let { u -> act("Renamed.") { shell.api.change("PATCH", "users/${u.id}", UpdateUser(username = name)) } } }
    AskText(locking != null, "New password for ${locking?.username}", "Password", hint = "12 to 256 characters.", typed = Typed.SECRET, may = { passwordFault(it) == null }, onClose = { locking = null }) { text -> locking?.let { u -> act("The password is changed.") { shell.api.change("PATCH", "users/${u.id}", UpdateUser(password = text)) } } }
    BottomSheet(Unit.takeIf { adding }, { "Add a user" }, { adding = false }) {
        var name by rememberSaveable { mutableStateOf("") }
        var password by remember { mutableStateOf("") }
        var role by rememberSaveable { mutableStateOf("viewer") }
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
            Field(name, { name = it }, "User name", hint = "Letters, digits and . _ - @ +", typed = Typed.ADDRESS)
            Field(password, { password = it }, "Password", hint = "12 to 256 characters.", error = passwordFault(password).takeIf { password.isNotEmpty() }, typed = Typed.SECRET, last = true)
            Choice("Role", listOf("viewer" to "Viewer", "admin" to "Admin"), role) { role = it }
            Muted(if (role == "viewer") "Watches the NZB library and looks after their own sign-in. Nothing else." else "Can see and change everything.")
            Button("Add", Modifier.fillMaxWidth(), Icons.Check, primary = true, enabled = !shell.busy && nameRule.matches(name.trim()) && passwordFault(password) == null) {
                act("${name.trim()} can sign in now.") { shell.api.change("POST", "users", CreateUser(password = password, role = role, username = name.trim())); adding = false }
            }
        }
    }
}

@Composable
private fun ColumnScope.KeySettings(path: String) {
    val shell = shell
    val now = now
    val context = LocalContext.current
    val ai = path == "ai-keys"
    val loaded = rememberLoaded<List<ApiKeyInfo>>(path, Topic.SETUP) { get(path) }
    var adding by remember { mutableStateOf(false) }
    var made by remember { mutableStateOf<CreatedApiKey?>(null) }
    Note(if (ai) "For an AI agent that looks for faults in this installation. Such a key can only read, and never sees a stored key or password. The agent calls /api/v1/ai with “Authorization: Bearer” and the key." else "For scripts and other tools, which send it in the X-Api-Key header. A key may do everything unless it can only read, and it can expire.")
    made?.let { key ->
        Card(title = key.name) {
            Notice("It is shown only once. A lost key cannot be recovered, only deleted.", title = "Copy this key now")
            Secret(key.key, "Key")
            Button("I have saved it", Modifier.fillMaxWidth(), Icons.Check, primary = true) { made = null }
        }
    }
    Await(loaded) { all ->
        if (all.isEmpty()) Muted(if (ai) "No AI keys yet." else "No API keys yet.")
        else Card(spacing = 12.dp) {
            for (k in all) Row(verticalAlignment = Alignment.CenterVertically) {
                val own = !ai && k.id == shell.home.link.keyId
                Lines(k.name + if (own) " (this app)" else "", parts("used ${ago(k.lastUsedAt, now)}", if (!ai && k.scope == "read") "only reads" else null, if (k.expired) "expired" else k.expiresAt?.let { "until ${day(it)}" }).upper(), "Made ${moment(k.createdAt)}")
                if (!own) TextButton("Delete", ends = true) {
                    shell.question = Question("Delete ${k.name}?", "Whatever uses this key is refused from now on. This cannot be undone.", "Delete", danger = true) { shell.run { try { shell.api.delete("$path/${k.id}") } catch (e: Refused) { if (e.status != 404) throw e }; shell.app.live.bump(Topic.SETUP) } }
                }
            }
        }
    }
    Button(if (ai) "Make an AI key" else "Make an API key", Modifier.fillMaxWidth(), Icons.Plus) { adding = true }
    if (!ai) Card(spacing = 0.dp) { NavRow("Every route of the API", "The reference, in the browser", Icons.Book) { shell.site(context, "/api/v1/reference") } }
    BottomSheet(Unit.takeIf { adding }, { if (ai) "New AI key" else "New API key" }, { adding = false }) {
        var name by rememberSaveable { mutableStateOf("") }
        var days by rememberSaveable { mutableLongStateOf(0) }
        var reads by rememberSaveable { mutableStateOf(false) }
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
            Field(name, { name = it }, "Name", hint = if (ai) "Which agent uses it." else "Where it is used, such as “backup script”.", last = true)
            if (!ai) {
                Choice("Expires", listOf(0L to "Never", 30L to "In 30 days", 90L to "In 90 days", 365L to "In a year"), days) { days = it }
                Toggle("It can only read", reads, hint = "And never change anything.") { reads = it }
            }
            Button("Make it", Modifier.fillMaxWidth(), Icons.Check, primary = true, enabled = !shell.busy && name.trim().length in 1..64) {
                shell.run { made = shell.api.send("POST", path, CreateApiKey(expiresInDays = days.takeIf { it > 0 }, name = name.trim(), scope = "read".takeIf { reads })); adding = false; shell.app.live.bump(Topic.SETUP) }
            }
        }
    }
}
