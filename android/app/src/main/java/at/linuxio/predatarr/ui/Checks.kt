package at.linuxio.predatarr.ui

import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Instance
import at.linuxio.predatarr.data.Named
import at.linuxio.predatarr.data.Refused
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.gen.*
import kotlinx.coroutines.delay
import kotlinx.serialization.Serializable

// Whether an instance would take what a hunt finds, what Predatarr can change in it for that, and what else it is connected to.

/** "0, then 1000", or only the value where nothing changes. */
internal fun change(before: Any?, after: Any?): String = if (before == after) "${before ?: "none"}" else "${before ?: "none"}, then ${after ?: "none"}"

@Composable
fun InstanceChecksPage(id: Long) {
    val one = rememberLoaded<Instance>("instance $id", Topic.INSTANCES) { get("instances/$id") }
    val shell = shell
    SubPage("Checks") {
        Await(one) { instance ->
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                val app = app(instance.kind)
                ProfileCheck(instance, app)
                if (isMain(instance.kind)) Formats(instance, app) { shell.go(Page.InstanceSettings(id)) }
                if (isMain(instance.kind)) Delay(instance, app) { shell.go(Page.InstanceSettings(id)) }
            }
        }
    }
}

@Composable
private fun ProfileCheck(one: Instance, app: String) {
    val loaded = rememberLoaded<PreflightReport>("preflight ${one.id}", Topic.INSTANCES) { get("instances/${one.id}/preflight") }
    Await(loaded) { report ->
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            if (!report.loaded) { Muted("The checks run with every sync. Sync the instance once to see them."); return@Await }
            Note("A search only helps if $app downloads the release and takes it as an upgrade. Each row is a quality profile and a language that your targets want.")
            for (w in report.warnings) Card {
                Notice(
                    WARNING.of(w).replace("the *arr", app).replace("The *arr", app) + if (w == "propers_preferred") " ${count(report.heldByRevision, "item")} with the wrong audio ${if (report.heldByRevision == 1L) "waits" else "wait"} behind such a file now." else "",
                    title = BLOCKED[w]?.replace("The *arr", app)?.replace("the *arr", app),
                )
                if (w == "propers_preferred") PropersFix(one)
                if (w == "extras_not_imported") ExtraFilesFix(one)
            }
            if (report.rows.isEmpty()) Card { Muted("No assigned target wants a language yet, so there is nothing to check.") }
            else Card(title = "Profiles and languages") {
                for (r in report.rows) Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Lines("${r.profileName}, ${r.languageName}") {
                        Muted(count(r.items, "item"))
                        if (r.reason != null) Text(BLOCKED.of(r.reason).replace("The *arr", app), color = look.warn, style = Type.small)
                        if (r.fix != null) Muted(r.fix)
                        Muted(parts("upgrades ${if (r.upgradeAllowed) "allowed" else "disabled"}", "cutoff score ${number(r.cutoffFormatScore)}", r.languageFormats.takeIf { it.isNotEmpty() }?.let { "formats: ${it.joinToString(", ")}" }).upper())
                    }
                    MoodTag(if (r.ok) "Good" else "Blocked", if (r.ok) Mood.GOOD else Mood.BAD)
                }
            }
        }
    }
}

private val revisions = mapOf("preferAndUpgrade" to "Prefer and Upgrade", "doNotUpgrade" to "Do not Upgrade", "doNotPrefer" to "Do not Prefer")

/** Sets "Propers and Repacks" of the instance, after showing what it is and will be. It can be undone. */
@Composable
fun PropersFix(one: Instance) {
    val shell = shell
    val loaded = rememberLoaded<PropersOut>("propers ${one.id}", Topic.INSTANCES) { get("instances/${one.id}/propers") }
    val d = loaded.value ?: return
    fun after(d: PropersOut) { loaded.value = d; shell.app.live.bump(Topic.INSTANCES) }
    val to = d.proposed
    if (to != null) Button("Mend it in ${one.name}", Modifier.fillMaxWidth(), Icons.Wand, enabled = !shell.busy) {
        shell.question = Question("Change the media management of ${one.name}?", "Propers and Repacks: ${revisions.of(d.current)}, then ${revisions.of(to)}. Nothing else changes, and it can be undone here.", "Change it") {
            shell.run { after(shell.api.send("POST", "instances/${one.id}/propers/fix", PropersFix(d.current.orEmpty()))) }
        }
    }
    if (d.changedAt != null) Button("Undo the change", Modifier.fillMaxWidth(), Icons.Replace, enabled = !shell.busy) {
        shell.question = Question("Undo it in ${one.name}?", "Propers and Repacks goes back to what it was, unless someone changed it since.", "Undo it") {
            shell.run { val now: PropersOut = shell.api.make("POST", "instances/${one.id}/propers/undo"); after(now); if (now.left) shell.say("It stays as it is, as someone changed it since.") }
        }
    }
}

/** The same for the two fields that let Radarr take subtitle files along. */
@Composable
fun ExtraFilesFix(one: Instance, note: String? = null) {
    if (one.kind != "radarr") return
    val shell = shell
    val loaded = rememberLoaded<ExtraFilesOut>("extra files ${one.id}", Topic.INSTANCES) { get("instances/${one.id}/extra-files") }
    val d = loaded.value?.takeIf { it.applies } ?: return
    fun after(d: ExtraFilesOut) { loaded.value = d; shell.app.live.bump(Topic.INSTANCES) }
    val to = d.proposed
    if (note != null && to != null) Notice(note)
    fun on(yes: Boolean) = if (yes) "on" else "off"
    if (to != null) Button("Mend it in ${one.name}", Modifier.fillMaxWidth(), Icons.Wand, enabled = !shell.busy) {
        shell.question = Question("Change the media management of ${one.name}?", "Import Extra Files: ${change(on(d.current.importExtraFiles), on(to.importExtraFiles))}. Extra File Extensions: ${change(d.current.extraFileExtensions.ifEmpty { "none" }, to.extraFileExtensions)}. Nothing else changes.", "Change it") {
            shell.run { after(shell.api.send("POST", "instances/${one.id}/extra-files/fix", ExtraFilesFix(d.current))) }
        }
    }
    if (d.changedAt != null) Button("Undo the change", Modifier.fillMaxWidth(), Icons.Replace, enabled = !shell.busy) {
        shell.question = Question("Undo it in ${one.name}?", "Both fields go back to what they were, unless someone changed them since.", "Undo it") {
            shell.run { val now: ExtraFilesOut = shell.api.make("POST", "instances/${one.id}/extra-files/undo"); after(now); if (now.left.isNotEmpty()) shell.say("Left, as someone changed them since: ${now.left.joinToString(", ")}") }
        }
    }
}

/** Runs a change of which the plan was seen, and loads the plan again if it is no longer the same. */
private fun Shell.apply(loaded: Loaded<*>, act: suspend () -> Unit) = run {
    try { act() } catch (e: Refused) {
        if (e.code != "plan_changed") throw e
        loaded.again()
        say("The instance or its settings changed meanwhile. Look at the new plan, then apply it again.")
    }
}

@Composable
private fun Formats(one: Instance, app: String, onSettings: () -> Unit) {
    val shell = shell
    val now = now
    val loaded = rememberLoaded<FormatsOut>("formats ${one.id}", Topic.INSTANCES) { get("instances/${one.id}/formats") }
    Card(title = "Language formats") {
        Await(loaded) { p ->
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                val some = p.rows.count { it.fixableAfter }
                Muted(when (p.mode) {
                    "off" -> if (p.inSync || p.rows.isEmpty()) "They are off." else "They are off. Predatarr can make ${number(some)} of these profiles and languages work by adding a custom format for the language to $app and scoring it."
                    "auto" -> "Applied by itself after every sync. The last change was ${ago(p.lastAppliedAt, now)}."
                    else -> "This changes how $app ranks every release in the profiles below. Nothing is written until you apply it."
                })
                if (p.mode == "off") TextButton("Switch them on in the settings", onClick = onSettings)
                p.lastError?.let { Notice(SYNC_ERROR.of(it), danger = true, title = "The last change failed") }
                for (r in p.rows) Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    fun on(yes: Boolean) = if (yes) "on" else "off"
                    Lines("${r.profileName}, ${r.languageName}") {
                        Muted(parts(count(r.items, "item"), if (r.scoredBy != null) "scored by ${r.scoredBy}" else "score ${change(r.scoreBefore, r.scoreAfter)}"))
                        Muted(parts("Cutoff score ${change(r.cutoffBefore, r.cutoffAfter)}", "upgrades ${change(on(r.upgradeAllowedBefore), on(r.upgradeAllowedAfter))}", if (r.languageBefore != null || r.languageAfter != null) "language of the profile ${change(r.languageBefore, r.languageAfter)}" else null))
                    }
                    MoodTag(if (r.fixableAfter) "Works then" else "Still blocked", if (r.fixableAfter) Mood.GOOD else Mood.WARN)
                }
                if (!p.inSync && p.formats.size + p.profiles.size > 0) Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    CardTitle("What would change")
                    for (f in p.formats) Text("${if (f.action == "create") "Create" else "Delete"} the custom format ${f.name}", style = Type.small)
                    for (q in p.profiles) Text("Profile ${q.name}: ${q.changes.joinToString("; ")}", style = Type.small)
                }
                if (p.left.isNotEmpty()) Muted("Left as they are, as someone else changed them since: ${p.left.joinToString(", ")}")
                if (p.unmanaged.isNotEmpty()) Muted("Not made by Predatarr and never touched: ${p.unmanaged.joinToString(", ")}. Rename them in $app if Predatarr should make its own.")
                for (reason in p.skipped) Muted("Skipped: $reason")
                if (p.mode == "propose" && !p.inSync) Button("Apply the formats", Modifier.fillMaxWidth(), Icons.Check, primary = true, enabled = !shell.busy) {
                    shell.question = Question("Change the profiles of ${one.name}?", "Predatarr writes exactly the changes listed. They can be taken back later.", "Apply them") {
                        shell.apply(loaded) { loaded.value = shell.api.send("POST", "instances/${one.id}/formats/apply", FormatsApply(p.planHash)); shell.app.live.bump(Topic.INSTANCES); shell.say("The formats are in $app.") }
                    }
                }
                if (p.mode != "off" || p.managed) Button("Take Predatarr's formats out", Modifier.fillMaxWidth(), Icons.Trash, danger = true, enabled = !shell.busy) {
                    shell.question = Question("Take the language formats out of ${one.name}?", "Deletes the custom formats of Predatarr and puts back each field of a profile it changed, unless someone changed it since.", "Take them out", danger = true) {
                        shell.run { loaded.value = shell.api.make("POST", "instances/${one.id}/formats/remove"); shell.app.live.bump(Topic.INSTANCES) }
                    }
                }
            }
        }
    }
}

@Composable
private fun Delay(one: Instance, app: String, onSettings: () -> Unit) {
    val shell = shell
    val now = now
    val loaded = rememberLoaded<DelayOut>("delay ${one.id}", Topic.INSTANCES) { get("instances/${one.id}/delay") }
    Card(title = "Delay for the wanted language") {
        Await(loaded) { p ->
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                if (p.blocked == "no_language_score") Muted("No custom format scores a wanted language yet, so a delay would hold those releases too. Set up the language formats above first.")
                Muted("${if (p.mode == "off") "The delay is off. Switched on, $app would wait" else if (p.inSync) "$app waits" else "Once applied, $app waits"} ${duration(p.minutes * 60)} before it grabs a release for these tags. One that scores at least ${p.bypassScore?.let { number(it) } ?: "the score needed"} for the language goes at once.")
                if (p.mode == "off") TextButton("Switch it on in the settings", onClick = onSettings)
                for (t in p.tags) Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) { Lines("${t.label} (${t.target})", t.whyNot); MoodTag(if (t.covered) "Covered" else "Not covered", if (t.covered) Mood.GOOD else Mood.WARN) }
                if (p.defaultUncovered) Muted("Items without a tag want another language too. Their delay is the one of the default profile, which “Also change the default delay profile” in the settings covers.")
                if (!p.inSync && p.changes.isNotEmpty()) Column(verticalArrangement = Arrangement.spacedBy(6.dp)) { CardTitle("What would change"); for (c in p.changes) Text(c, style = Type.small) }
                if (p.left.isNotEmpty()) Muted("Left as they are, as someone else changed them since: ${p.left.joinToString(", ")}")
                p.lastError?.let { Notice(SYNC_ERROR.of(it), danger = true, title = "The last change failed") }
                p.lastAppliedAt?.let { Muted("Last changed in $app ${ago(it, now)}") }
                if (p.mode == "propose" && !p.inSync) Button("Apply the delay", Modifier.fillMaxWidth(), Icons.Check, primary = true, enabled = !shell.busy) {
                    shell.question = Question("Change the delay profiles of ${one.name}?", "Predatarr writes exactly the changes listed. They can be taken back later.", "Apply it") {
                        shell.apply(loaded) { loaded.value = shell.api.send("POST", "instances/${one.id}/delay/apply", DelayApply(p.planHash)); shell.say("The delay is in $app.") }
                    }
                }
                if (p.mode != "off" || p.managed) Button("Take Predatarr's delay out", Modifier.fillMaxWidth(), Icons.Trash, danger = true, enabled = !shell.busy) {
                    shell.question = Question("Take the delay out of ${one.name}?", "Deletes the delay profile of Predatarr and puts back the fields of the default one it changed, unless someone changed them since.", "Take it out", danger = true) {
                        shell.run { loaded.value = shell.api.make("POST", "instances/${one.id}/delay/remove") }
                    }
                }
            }
        }
    }
}

// ---- what it is connected to ----

@Composable
fun InstanceLinksPage(id: Long) {
    val one = rememberLoaded<Instance>("instance $id", Topic.INSTANCES) { get("instances/$id") }
    SubPage("Connections") {
        Await(one) { instance ->
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) { Webhook(instance); if (isMain(instance.kind)) Bazarr(instance); QueueClient(instance) }
        }
    }
}

private val hookStates = mapOf("off" to ("Off" to Mood.QUIET), "pending" to ("Being set up" to Mood.BUSY), "synced" to ("Works" to Mood.GOOD), "missing" to ("Not there" to Mood.WARN), "error" to ("Failed" to Mood.BAD))
private val hookEvents = mapOf(
    "Test" to "Test", "Grab" to "Grab", "Download" to "Import", "ImportComplete" to "Import complete", "Rename" to "Rename", "MovieAdded" to "Movie added", "MovieDelete" to "Movie deleted", "MovieFileDelete" to "Movie file deleted", "SeriesAdd" to "Series added",
    "SeriesDelete" to "Series deleted", "EpisodeFileDelete" to "Episode file deleted", "ArtistAdd" to "Artist added", "ArtistDelete" to "Artist deleted", "AlbumDelete" to "Album deleted", "AuthorAdded" to "Author added", "AuthorDelete" to "Author deleted", "BookDelete" to "Book deleted", "BookFileDelete" to "Book file deleted", "DownloadFailure" to "Download failed", "ImportFailure" to "Import failed", "Retag" to "Tags written", "ManualInteractionRequired" to "Manual interaction required", "Health" to "Health issue", "HealthIssue" to "Health issue", "HealthRestored" to "Health restored", "ApplicationUpdate" to "Application update",
)

/** The connection with which the instance tells Predatarr of what happens. */
@Composable
private fun Webhook(one: Instance) {
    val shell = shell
    val now = now
    val app = app(one.kind)
    val path = "instances/${one.id}/webhook"
    val loaded = rememberLoaded<WebhookOut>("webhook ${one.id}", Topic.INSTANCES) { get(path) }
    val hook = loaded.value
    val preview = rememberLoaded<WebhookPreview>("webhook preview ${one.id} ${hook?.level} ${hook?.address} ${hook?.entry?.state}") { get("$path/preview") }.value
    // the server sets it up on its own: often for the first minute, then rarely
    LaunchedEffect(hook?.entry?.state) { var turn = 0; while (hook?.entry?.state == "pending") { delay(if (turn++ < 40) 1500 else 15_000); loaded.again() } }
    Card(title = "Webhook") {
        Muted("The connection “Webhook (predatarr)” in $app tells Predatarr of grabs, imports and new ${appOf(one.kind).titles} as they happen, instead of at the next look.")
        Await(loaded) { d ->
            var address by remember(d.address) { mutableStateOf(d.address.orEmpty()) }
            val typed = address.trim()
            val wrong = if (typed.isEmpty()) (if (d.address != null) "Enter the address." else null) else if (!Regex("(?i)^https?://[^\\s/?#@]+.*").matches(typed)) "An address with http:// or https://, without a name to sign in." else if (typed.length > 512) "At most 512 characters." else null
            val (state, mood) = hookStates[d.entry.state] ?: (d.entry.state to Mood.QUIET)
            fun save(level: String) = shell.run { loaded.value = shell.api.send("PUT", path, WebhookIn(address = typed.takeIf { it.isNotEmpty() }, level = level)); shell.app.live.bump(Topic.SETUP) }
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Field(address, { address = it }, "Address of Predatarr, as $app sees it", placeholder = "http://predatarr:9797", hint = "Index sync uses it too.", error = wrong, typed = Typed.ADDRESS, last = true)
                if (typed != d.address.orEmpty() && typed.isNotEmpty() && wrong == null) Button("Save the address", Modifier.fillMaxWidth(), Icons.Check, primary = true, enabled = !shell.busy) { save(d.level) }
                Toggle("Webhook on", d.level == "on", hint = if (typed.isEmpty()) "It needs the address above." else null) { on -> if (on && typed.isEmpty()) shell.say("Enter the address first.") else if (wrong != null) shell.say(wrong) else save(if (on) "on" else "off") }
                val plan = when (preview?.blocked) {
                    "address_required" -> "Enter the address at which $app reaches Predatarr first."
                    "name_taken" -> "$app has a connection named “Webhook (predatarr)” already that Predatarr did not make. Rename it there."
                    else -> when (preview?.action) {
                        "create" -> "Switching it on creates “Webhook (predatarr)” in $app."
                        "update" -> if (d.level == "on") "Predatarr would mend the entry in $app: ${preview.changes.map { when (it) { "url" -> "address"; "password" -> "secret"; "name", "method" -> it; else -> "events" } }.distinct().joinToString(", ")}." else null
                        "delete" -> if (d.level == "on") "Predatarr would remove it from $app." else null
                        else -> null
                    }
                }
                if (plan != null) Muted(plan)
                Column {
                    Fact("State", state, trailing = { MoodTag(state, mood) })
                    d.entry.lastError?.let { Fact("Last error", SYNC_ERROR.of(it)) }
                    Fact("Last event", d.lastEventAt?.let { "${hookEvents.of(d.lastEventType)}, ${ago(it, now)}" } ?: "Never")
                    d.lastTestAt?.let { Fact("Last test", ago(it, now)) }
                    Fact("Calls received", number(d.eventsReceived) + if (d.eventsIgnored > 0) " (${number(d.eventsIgnored)} not needed)" else "")
                }
                if (d.level == "on") {
                    Button("Write it into $app now", Modifier.fillMaxWidth(), Icons.Refresh, enabled = !shell.busy) { shell.run { val r: WebhookSyncOut = shell.api.make("POST", "$path/sync"); loaded.again(); shell.say(if (r.ok) "$app has it." else r.error ?: "$app refused the webhook.") } }
                    TextButton("Make a new secret") {
                        shell.question = Question("Make a new secret for the webhook?", "Predatarr puts it into the connection in $app. The old one stops working once $app has the new one.", "Make one") {
                            shell.run { val r: WebhookSyncOut = shell.api.make("POST", "$path/rotate"); loaded.again(); shell.say(if (r.ok) "The new secret is in $app." else r.error ?: "$app refused the new secret.") }
                        }
                    }
                }
            }
        }
    }
}

@Serializable private data class Reach(val url: String, val key: String = "", val http: Boolean)

/** Where a missing subtitle can be fetched without a whole new release. */
@Composable
private fun Bazarr(one: Instance) {
    val shell = shell
    val now = now
    val b = one.bazarr
    val path = "instances/${one.id}/bazarr"
    val used = one.settings.subtitleFix == "bazarr"
    var editing by rememberSaveable { mutableStateOf(false) }
    val start = Reach(b.baseUrl.orEmpty(), "", b.allowHttp)
    var draft by rememberDraft(start) { start }
    var tried by rememberSaveable { mutableStateOf(false) }
    val url = draft.url.trim()
    val badUrl = addressFault(url, draft.http)
    val badKey = if (draft.key.length > 128) "At most 128 characters." else if (draft.key.isNotBlank() || b.configured && url == b.baseUrl) null else if (b.configured) "Another address needs the key again." else "Enter the key from its Settings, General."
    fun said(r: BazarrTestResult) = if (r.ok) "Bazarr ${r.version.orEmpty()} answered." else "The test failed. ${r.message ?: HUNT_NOTE.of(r.code)}"
    Card(title = "Bazarr") {
        Muted("Fetches a missing subtitle instead of a whole new release. Choose it in the settings under Hunting, Subtitle-only findings.")
        if (b.configured && !editing) {
            Column {
                Fact("Address", b.baseUrl.orEmpty() + if (b.allowHttp) " (plain HTTP allowed)" else "")
                FactIf("Version", b.version)
                val (state, mood) = if (b.lastError != null) HUNT_NOTE.of(b.lastError) to Mood.BAD else if (b.lastOkAt != null) "Answered ${ago(b.lastOkAt, now)}" to Mood.GOOD else "Not used yet" to Mood.QUIET
                Fact("State", state, trailing = { MoodTag(if (mood == Mood.GOOD) "Works" else if (mood == Mood.BAD) "Failed" else "New", mood) })
                Fact("Used for subtitles", if (used) "Yes" else "No")
            }
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Button("Edit", Modifier.weight(1f), Icons.Pencil) { editing = true }
                Button("Test", Modifier.weight(1f), Icons.Refresh, enabled = !shell.busy) { shell.run { shell.say(said(shell.api.send("POST", "$path/test", BazarrTest(allowHttp = b.allowHttp, baseUrl = b.baseUrl.orEmpty())))); shell.app.live.bump(Topic.INSTANCES) } }
            }
            TextButton("Remove it") {
                shell.question = Question("Remove the connection to Bazarr?", (if (used) "Items that lack only a subtitle go back to being reported. " else "") + "Nothing changes in Bazarr.", "Remove", danger = true) { shell.run { shell.api.delete(path); shell.app.live.bump(Topic.INSTANCES) } }
            }
        } else if (!editing) Button("Connect Bazarr", Modifier.fillMaxWidth(), Icons.Plus) { editing = true }
        else {
            Guard(draft != start)
            Field(draft.url, { draft = draft.copy(url = it) }, "Address of Bazarr", placeholder = "https://bazarr.example.com", hint = "With the URL base if it has one.", error = badUrl.takeIf { tried }, typed = Typed.ADDRESS)
            Field(draft.key, { draft = draft.copy(key = it) }, "Its API key", hint = if (b.apiKeySet) "One is stored. Enter another to replace it." else "In Bazarr under Settings, General, Security.", error = badKey.takeIf { tried }, typed = Typed.SECRET, last = true)
            Toggle("Allow plain HTTP", draft.http, hint = "Sends the key unencrypted. Only for one on the same host or Docker network.") { draft = draft.copy(http = it) }
            fun key() = draft.key.trim().takeIf { it.isNotEmpty() }
            Button("Test", Modifier.fillMaxWidth(), Icons.Refresh, enabled = !shell.busy) { tried = true; if (badUrl == null && badKey == null) shell.run { shell.say(said(shell.api.send("POST", "$path/test", BazarrTest(allowHttp = draft.http, apiKey = key(), baseUrl = url)))) } }
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Button("Cancel", Modifier.weight(1f)) { draft = start; tried = false; editing = false }
                Button("Save", Modifier.weight(1f), Icons.Check, primary = true, enabled = !shell.busy) {
                    tried = true
                    if (badUrl == null && badKey == null) shell.run { shell.api.change("PUT", path, BazarrPut(allowHttp = draft.http, apiKey = key(), baseUrl = url)); editing = false; tried = false; shell.app.live.bump(Topic.INSTANCES); shell.say("Bazarr is connected.") }
                }
            }
        }
        ExtraFilesFix(one, WARNING.of("extras_not_imported"))
    }
}

/** Which download client's queue is looked at for the instance. */
@Composable
private fun QueueClient(one: Instance) {
    val shell = shell
    val now = now
    val loaded = rememberLoaded<QueueClientOut>("queue client ${one.id}", Topic.QUEUE, Topic.SETUP) { get("instances/${one.id}/queue-client") }
    val clients = rememberLoaded<List<Named>>("client names", Topic.SETUP) { get("download-clients") }.value.orEmpty()
    fun link(id: Long?) = shell.run { loaded.value = shell.api.send("PUT", "instances/${one.id}/queue-client", QueueClientIn(clientId = id)); shell.say("Saved.") }
    Card(title = "Queue of the download client") {
        Muted("Predatarr looks at the queue of a saved SABnzbd or NZBGet, never changes it, and holds searches back while it is paused or out of space.")
        Await(loaded) { d ->
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                if (clients.isEmpty()) NavRow("No download client yet", "Add one under Connections in the settings", Icons.Plus) { shell.go(Page.SettingsGroup("connections")) }
                else Pick("Client", listOf<Pair<Long?, String>>(null to "None") + clients.map { it.id to it.name }, d.clientId) { link(it) }
                clients.firstOrNull { it.id == d.suggestedClientId }?.let { Button("Use ${it.name}, as ${one.name} does", Modifier.fillMaxWidth(), Icons.Link, enabled = !shell.busy) { link(it.id) } }
                if (d.clientId != null) {
                    if (d.error != null) Notice(d.error, danger = true, title = "Its queue could not be read")
                    else if (d.readAt != null) {
                        when (d.held) { "paused" -> Notice("Searches wait until it goes on.", Icons.Pause, title = "It is paused"); "disk_full" -> Notice("Searches wait until there is room.", title = "It is out of space") }
                        Muted("${number(d.items ?: 0)} in its queue, ${size(d.leftBytes ?: 0)} left, ${size(d.speedBps ?: 0)} a second${d.freeBytes?.let { ", ${size(it)} free" }.orEmpty()}. Read ${ago(d.readAt, now)}.")
                    }
                }
            }
        }
    }
}
