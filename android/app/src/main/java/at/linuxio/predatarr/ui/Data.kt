package at.linuxio.predatarr.ui

import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.gen.*
import java.time.LocalDate
import kotlinx.coroutines.delay
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

// What the server keeps, how it is saved and brought back, and how the server itself is doing.

@Composable
internal fun ColumnScope.BackupSettings() {
    val shell = shell
    val saveText = rememberSaver("application/json")
    val saveData = rememberSaver("application/vnd.sqlite3")
    val today = LocalDate.now()
    Card(title = "Configuration") {
        Muted("Targets, the settings of instances and indexers, tag assignments, other titles and discovery settings. It holds no key, password or session.")
        Button("Save the configuration", Modifier.fillMaxWidth(), Icons.Download) { saveText("predatarr-config-$today.json", shell.api.url("backup/config")) }
    }
    Card(title = "Database") {
        Muted("Everything but sessions, API and AI keys and caches. The keys and passwords in it are sealed with the secret key file of the server: keep that file too, as a restore needs both.")
        Button("Save the database", Modifier.fillMaxWidth(), Icons.Download) { saveData("predatarr-$today.db", shell.api.url("backup/database")) }
    }
    Restore()
}

/** Whether a file says of itself that it is a configuration this app can send. */
internal fun configuration(text: String): JsonObject? {
    val doc = try { Json.parseToJsonElement(text) as? JsonObject } catch (_: SerializationException) { null } ?: return null
    fun said(key: String) = (doc[key] as? JsonPrimitive)?.contentOrNull
    return doc.takeIf { said("format") == "predatarr-config" && said("version") == "1" }
}

private val secretKinds = mapOf("instance" to "API key of the instance", "indexer" to "API key of the indexer", "usenet_provider" to "Password of the Usenet provider")
private val secretFields = mapOf("instance" to "instance_keys", "indexer" to "indexer_keys", "usenet_provider" to "usenet_passwords")
private val settingNames = mapOf("retention" to "how long records are kept", "snapshot_schedule" to "scheduled snapshots", "stream_settings" to "settings of streams", "update_check" to "the check for new versions")

@Composable
private fun Restore() {
    val shell = shell
    var doc by remember { mutableStateOf<JsonObject?>(null) }
    var plan by remember { mutableStateOf<RestoreReport?>(null) }
    var done by remember { mutableStateOf<RestoreReport?>(null) }
    val typed = remember { mutableStateMapOf<Pair<String, String>, String>() }
    val choose = rememberChooser("application/json", "text/*", "application/octet-stream", most = 4 * 1024 * 1024) { file ->
        plan = null; done = null; typed.clear()
        doc = configuration(file.bytes.decodeToString())
        val read = doc
        if (read == null) shell.say("This is not a configuration of Predatarr.") else shell.run { plan = shell.api.send("POST", "backup/config", read, "dry_run" to true) }
    }
    Card(title = "Bring a configuration back") {
        Muted("Targets are made or, under the same name, replaced. Instances and indexers that are set up here get their saved settings. Nothing is deleted, and you see what it does first.")
        Button("Choose a file", Modifier.fillMaxWidth(), Icons.File, onClick = choose)
        plan?.let { p ->
            CardTitle("What it would write")
            Muted("Nothing has changed yet.")
            Report(p, (doc?.get("title_aliases") as? JsonArray)?.size ?: 0)
            if (p.secretsNeeded.isNotEmpty()) {
                CardTitle("What is missing here")
                Muted("The file holds no key or password. Give one to create that instance, indexer or provider too, or leave it empty.")
                for (n in p.secretsNeeded) Field(typed[n.kind to n.name].orEmpty(), { typed[n.kind to n.name] = it }, "${secretKinds.of(n.kind)} ${n.name}", typed = Typed.SECRET)
            }
            Button("Bring it back", Modifier.fillMaxWidth(), Icons.Check, primary = true, enabled = !shell.busy) {
                shell.question = Question("Bring this configuration back?", "The targets, settings and links above are replaced by the saved ones. Nothing is deleted, and no address, key or password changes.", "Bring it back") {
                    val sent = doc
                    if (sent != null) shell.run {
                        val secrets = secretFields.entries.associate { (kind, field) -> field to JsonObject(typed.filter { it.key.first == kind && it.value.isNotBlank() }.map { it.key.second to JsonPrimitive(it.value) }.toMap()) }
                        done = shell.api.send("POST", "backup/config", if (p.secretsNeeded.isEmpty()) sent else JsonObject(sent + ("secrets" to JsonObject(secrets))))
                        plan = null; doc = null; typed.clear()
                        shell.app.live.bump(*Topic.entries.toTypedArray())
                    }
                }
            }
        }
        done?.let { CardTitle("Done"); Report(it, 0) }
    }
}

/** What a restore writes or wrote, and what it leaves out. */
@Composable
private fun ColumnScope.Report(r: RestoreReport, aliases: Int) {
    val here = mutableListOf<Pair<String, String>>()
    val left = mutableListOf<Pair<String, String>>()
    fun MutableList<Pair<String, String>>.names(label: String, names: List<String>, then: String = "") { if (names.isNotEmpty()) add("$label (${names.size})" to names.joinToString(", ") + then) }
    fun MutableList<Pair<String, String>>.many(label: String, n: Long, then: String = "") { if (n > 0) add(label to number(n) + then) }
    val add = ". Add them with their key, then do it again"
    val needed = r.secretsNeeded.map { it.name.lowercase() }.toSet()
    here.names("New targets", r.targetsCreated)
    here.names("Replaced targets", r.targetsUpdated)
    here.names("Instances with their saved settings", r.instancesRestored)
    here.names("New instances", r.instancesCreated)
    here.names("Indexers with their saved settings", r.indexersRestored)
    here.names("New indexers", r.indexersCreated)
    here.names("Usenet providers with their saved settings", r.usenetProvidersRestored)
    here.names("New Usenet providers", r.usenetProvidersCreated)
    here.names("Channels with their saved events", r.notifyChannelsRestored)
    here.names("Download clients with their saved category", r.downloadClientsRestored)
    here.names("Settings replaced", r.settingsRestored.map { settingNames.of(it) })
    if (r.discoverySettingsRestored) here += "Discovery settings" to "replaced by the saved ones"
    here.many("Other titles and blocks", if (r.dryRun) aliases - r.titleAliasesSkipped else r.titleAliasesRestored, if (r.dryRun) ", if their titles are in the library" else "")
    left.names("Instances not set up here", r.instancesSkipped.filter { it.lowercase() !in needed }, add)
    left.names("Indexers not set up here", r.indexersSkipped.filter { it.lowercase() !in needed }, add)
    left.names("Channels not set up here", r.notifyChannelsSkipped, ". Their address is not in the file")
    left.names("Download clients not set up here", r.downloadClientsSkipped, ". Their address is not in the file")
    left.many("Links of indexers to instances not set up here", r.linksSkipped)
    left.names("Index sync stays off for", r.indexerSyncLeftOff)
    left.names("Subtitles are only reported, as Bazarr is not connected", r.bazarrNotConnected)
    left.many("Discovery rules, which stay as they are", r.discoveryRulesIgnored)
    left.many("Other titles whose instance or title is not here", r.titleAliasesSkipped)
    if (here.isEmpty()) Muted("Nothing in this file applies here.")
    for ((name, text) in here) Fact(name, text)
    if (left.isNotEmpty()) { CardTitle("Left out"); for ((name, text) in left) Fact(name, text) }
}

// ---- copies by themselves ----

private val usual = listOf("17 3 * * *" to "Every night at 03:17", "30 4 * * 0" to "Sundays at 04:30", "0 */6 * * *" to "Every 6 hours", "0 4 1 * *" to "On the 1st at 04:00")

@Composable
internal fun ColumnScope.SnapshotSettings() {
    val shell = shell
    val now = now
    val save = rememberSaver("application/vnd.sqlite3")
    val loaded = rememberLoaded<SnapshotSchedule>("snapshots", Topic.SETUP) { get("backup/schedule") }
    val writing = loaded.value?.running == true
    LaunchedEffect(writing) { while (writing) { delay(2000); loaded.again() } }
    Note("Copies of the database, written to the data volume. They sit on the same disk as the database: mount another volume at their folder to survive losing that disk.")
    Await(loaded) { data ->
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            val was = data.settings
            var set by rememberDraft(was) { was }
            val badCron = "A cron expression, or one of these.".takeIf { set.cron.orEmpty().trim().length !in 1..100 }
            val none = set.keepCount == null && set.keepDays == null
            Card {
                Toggle("Write them by themselves", set.enabled == true) { set = set.copy(enabled = it) }
                Chips { for ((cron, name) in usual) Chip(name, set.cron == cron) { set = set.copy(cron = cron) } }
                Field(set.cron.orEmpty(), { set = set.copy(cron = it) }, "When, as a cron expression", hint = "Minute, hour, day, month, weekday.", error = badCron, typed = Typed.ADDRESS, last = true)
                ZoneField("Time zone", set.timeZone.orEmpty(), "The schedule follows its daylight saving time.") { set = set.copy(timeZone = it) }
                if (set.timeZone.isNullOrEmpty()) OffsetField("Fixed offset", set.utcOffset ?: 0) { set = set.copy(utcOffset = it) }
                NumberField(set.keepCount, "Keep at most so many", least = 1, most = 1000, empty = "No limit") { set = set.copy(keepCount = it) }
                NumberField(set.keepDays, "Delete after so many days", hint = "The newest one always stays.", least = 1, most = 3650, empty = "No limit", last = true) { set = set.copy(keepDays = it) }
                if (none) Text("Keep a number of them, an age, or both.", color = look.danger, style = Type.small)
                Guard(set != was)
                if (set != was) Button("Save", Modifier.fillMaxWidth(), Icons.Check, primary = true, enabled = !shell.busy && !none && badCron == null) {
                    shell.run { loaded.value = shell.api.send("PUT", "backup/schedule", body("enabled" to (set.enabled == true), "cron" to set.cron.orEmpty().trim(), "time_zone" to set.timeZone.orEmpty(), "utc_offset" to (set.utcOffset ?: 0), "keep_count" to set.keepCount, "keep_days" to set.keepDays)); shell.say("Saved.") }
                }
            }
            if (data.lastError != null && !data.running) Notice(if (data.lastError == "disk_full") "The disk is full." else "The log says why.", danger = true, title = "The last snapshot failed") { shell.go(Page.Logs) }
            Card(spacing = 2.dp) {
                Fact("Next one", data.nextRunAt?.let { if (it <= now) "Due now" else "${moment(it)}, ${ago(it, now, true)}" } ?: "Off")
                Fact("Last one", data.lastOkAt?.let { parts(ago(it, now), data.lastBytes?.let(::size)) }?.upper() ?: "None yet")
                Fact("Folder", data.dir)
            }
            Button(if (data.running) "Writing one…" else "Write one now", Modifier.fillMaxWidth(), Icons.Plus, enabled = !data.running && !shell.busy) { shell.run { loaded.value = shell.api.make("POST", "backup/snapshots") } }
            if (data.snapshots.isNotEmpty()) Card(spacing = 12.dp, title = "Snapshots") {
                for (one in data.snapshots) Row(verticalAlignment = Alignment.CenterVertically) {
                    Lines(moment(one.createdAt), parts(size(one.bytes), one.name))
                    IconButton(Icons.Download, "Save ${one.name}") { save(one.name, shell.api.url("backup/snapshots/${one.name}")) }
                    IconButton(Icons.Trash, "Delete ${one.name}") { shell.question = Question("Delete this snapshot?", "The one written on ${moment(one.createdAt)} is deleted from the disk.", "Delete", danger = true) { shell.run { try { shell.api.delete("backup/snapshots/${one.name}") } finally { loaded.again() } } } }
                }
            }
        }
    }
}

// ---- what uses the space, and for how long ----

private val limitPages = mapOf("indexer_cache" to Page.Cache, "scheduled_copies" to Page.SettingsGroup("snapshots")) + listOf("request_log", "statistics", "hunts", "logs", "audit").associateWith { Page.SettingsGroup("retention") }

@Composable
internal fun ColumnScope.StorageSettings() {
    val shell = shell
    val loaded = rememberLoaded<Storage>("server storage") { get("system/storage") }
    Await(loaded) { d ->
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Card {
                Column {
                    Fact("Predatarr keeps", size(d.totalBytes))
                    Fact("Database file", size(d.databaseBytes) + if (d.reusableBytes > 0) ", of which ${size(d.reusableBytes)} is free and used again first" else "")
                }
                d.disk?.let { Meter("Data volume", it.totalBytes - it.freeBytes, it.totalBytes, text = "${size(it.freeBytes)} free of ${size(it.totalBytes)}"); if (it.low) Notice("Make room soon.", danger = true, title = "Little space is left") }
                Muted("When it is full: ${d.whenDiskFull}")
                TextButton("Measure again") { loaded.again() }
            }
            CardTitle("What uses the space")
            for (p in d.parts.sortedByDescending { it.bytes }) Card(title = p.label) {
                Muted(p.what)
                val most = p.limitBytes
                val rows = p.limitRows
                if (most != null) Meter(size(p.bytes), p.countedBytes ?: p.bytes, most, text = "${size(p.countedBytes ?: p.bytes)} of ${size(most)}")
                else if (rows != null && p.rows != null) Meter(size(p.bytes), p.rows, rows)
                else Text(parts(size(p.bytes), p.rows?.let { count(it, "row") }))
                Muted(parts(if (p.place == "database") "in the database" else "in files", if (d.totalBytes > 0) share(p.bytes.toDouble() / d.totalBytes) else null).upper())
                Muted("Limit: ${p.limit}")
                Muted("When it is full: ${p.whenFull}")
                limitPages[p.id]?.let { page -> TextButton("Change the limit") { shell.go(page) } }
            }
        }
    }
}

private class Kept(val key: String, val label: String, val hint: String, val least: Long, val most: Long)
private val kept = listOf(
    Kept("request_log_days", "Log of requests to indexers", "At most 100,000 requests, whatever their age.", 1, 365), Kept("arr_request_days", "Releases of each request", "At most 3,000 requests, whatever their age.", 1, 90),
    Kept("indexer_stats_days", "Indexer statistics", "Searches, calls and downloads of each day.", 30, 3650), Kept("filter_stats_days", "Release filter statistics", "Numbers of each day.", 30, 3650),
    Kept("history_days", "History of findings", "Numbers of each day.", 30, 3650), Kept("outcome_days", "Outcomes and grabs", "Fixed findings and finished grabs. Open ones stay.", 30, 3650),
    Kept("hunt_days", "Hunts", "Finished ones. Those that run stay.", 30, 3650), Kept("queue_action_days", "Actions on downloads", "Finished imports and removals. Open ones stay.", 7, 3650),
    Kept("audit_days", "Audit log", "What was changed, and by whom.", 30, 3650), Kept("log_days", "Stored warnings and errors", "Survive a restart. At most 20,000 of them.", 1, 365),
)

@Composable
internal fun ColumnScope.RetentionSettings() {
    val shell = shell
    val loaded = rememberLoaded<JsonObject>("retention", Topic.SETUP) { get("retention") }
    Note("Records older than this are deleted, every few minutes and at once when you save. An empty field keeps that kind for ever.")
    Await(loaded) { was ->
        fun JsonObject.days(key: String) = (this[key] as? JsonPrimitive)?.contentOrNull?.toLongOrNull()
        var set by rememberDraft(was) { kept.associate { it.key to was.days(it.key) } }
        val dirty = kept.any { set[it.key] != was.days(it.key) }
        Guard(dirty)
        Card {
            for (one in kept) NumberField(set[one.key], "${one.label}, in days", hint = one.hint, least = one.least, most = one.most, empty = "For ever") { set = set + (one.key to it) }
            Button("Save", Modifier.fillMaxWidth(), Icons.Check, primary = true, enabled = dirty && !shell.busy && kept.all { k -> set[k.key].let { it == null || it in k.least..k.most } }) {
                shell.run { val r: RetentionOut = shell.api.send("PUT", "retention", body(*set.toList().toTypedArray())); shell.app.live.bump(Topic.SETUP); shell.say(if (r.removed > 0) "Saved, and ${count(r.removed, "old record")} deleted." else "Saved.") }
            }
        }
    }
}

// ---- the server itself ----

private fun Run.said(now: Long) = (endedAt ?: lastSeenAt).let { at ->
    when (ending) {
        "stopped" -> "Stopped by itself ${ago(at, now)}"
        "panic" -> "Crashed ${ago(at, now)}: ${detail ?: "no message"}"
        "failed" -> "Gave up with an error ${ago(at, now)}: ${detail ?: "no message"}"
        else -> "Ended without a clean stop, last seen ${ago(at, now)}. It was killed, ran out of memory or lost its power."
    }
}

@Composable
internal fun ColumnScope.StatusSettings() {
    val shell = shell
    val now = now
    val loaded = rememberLoaded<SystemStatus>("system status") { get("system/status") }
    LaunchedEffect(Unit) { while (true) { delay(30_000); loaded.again() } }
    Await(loaded) { d ->
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            fun start(path: String, said: String) = shell.run { shell.api.order(path); shell.say(said); delay(1500); loaded.again() }
            Card(spacing = 2.dp) {
                Fact("Version", parts(d.version, d.commit))
                Fact("Running for", duration(d.uptimeSeconds))
                Fact("Database", "${size(d.dbSizeBytes)}, schema ${d.schemaVersion}")
                d.disk?.let { Fact("Free space", "${size(it.freeBytes)} of ${size(it.totalBytes)}${if (it.low) ", which is little" else ""}") }
                d.runs.getOrNull(1)?.let { Fact("The run before", it.said(now)) }
                Fact("Snapshots before upgrades", d.migrationSnapshots.joinToString(", ") { "${it.name} (${size(it.bytes)})" }.ifEmpty { "None yet" })
            }
            Card(title = "Check of the database") {
                val i = d.integrity
                Text(if (d.integrityRunning) "Running now" else if (i == null) "Not run yet" else "${if (i.ok) "No damage found" else "Damage found"}, ${ago(i.ranAt, now)}", color = if (i?.ok == false) look.danger else look.text)
                if (i?.ok == false) for (m in i.messages) Muted(m)
                Button("Check it now", Modifier.fillMaxWidth(), Icons.Refresh, enabled = !d.integrityRunning && !shell.busy) { start("system/integrity", "The check runs.") }
            }
            LogLevelCard()
            Card(spacing = 12.dp, title = "Jobs in the background") {
                for (j in d.jobs) Row(verticalAlignment = Alignment.CenterVertically) {
                    Lines(parts(j.title, j.subject), parts(if (j.running) "running now" else if (j.lastOk == null) "has not run yet" else if (j.lastOk) "worked ${ago(j.lastRunAt, now)}" else "failed ${ago(j.lastRunAt, now)}: ${j.lastError ?: "see the log"}", j.nextRunAt?.let { "next ${ago(it, now, true)}" }).upper())
                    if (j.canRun) IconButton(Icons.Play, "Run ${j.title} now", enabled = !j.running && !shell.busy) { start("system/jobs/${j.id}/run", "${j.title} runs.") }
                }
            }
        }
    }
}

private val levels = listOf("error" to "Errors", "warn" to "Warnings", "info" to "Info", "debug" to "Debug", "trace" to "Everything")

@Composable
private fun LogLevelCard() {
    val shell = shell
    val loaded = rememberLoaded<LogLevel>("log level", Topic.SETUP) { get("logs/level") }
    val d = loaded.value ?: return
    fun set(to: String?) = shell.run { loaded.value = shell.api.send("PUT", "logs/level", body("filter" to to)); shell.say("Changed.") }
    Card(title = "What is logged") {
        Pick("Level", levels + if (levels.none { it.first == d.filter }) listOf(d.filter to d.filter) else emptyList(), d.filter, hint = "Counts at once, and goes back to ${levels.toMap()[d.default]?.lowercase() ?: d.default} when Predatarr restarts.") { set(it) }
        if (d.changed) TextButton("Back to the usual") { set(null) }
        TextButton("Read the log") { shell.go(Page.Logs) }
    }
}

@Composable
internal fun ColumnScope.CertificateSettings() {
    val shell = shell
    val save = rememberSaver("application/x-x509-ca-cert")
    Await(rememberLoaded<DeviceCertificate>("certificate") { get("system/certificate") }) { c ->
        val sha = c.sha256
        if (sha == null) Muted("This server does not use a certificate of its own, so other devices need nothing from it.")
        else Card {
            Muted("A browser that does not trust the server's own certificate warns, and does not install Predatarr as an app. This app does not need it. The certificate is good only for the addresses of this server.")
            Button("Save the certificate", Modifier.fillMaxWidth(), Icons.Download) { save("predatarr-ca.crt", shell.api.url("system/certificate/download")) }
            Fact("On Android", "Settings, search for CA certificate, Install anyway, then choose the file.")
            Fact("On an iPhone or iPad", "Settings, General, VPN & Device Management, install the profile. Then General, About, Certificate Trust Settings, and turn it on.")
            Fact("Elsewhere", "Add the file to the certificate authorities of the system or the browser.")
            Secret(sha, "Fingerprint")
        }
    }
}

// ---- who did what ----

private val actions = mapOf(
    "api_key_created" to "API key created", "api_key_revoked" to "API key deleted", "ai_key_created" to "AI key created", "ai_key_revoked" to "AI key deleted", "instance_exhausted_reset" to "Given-up items reset",
    "two_factor_enabled" to "Second step turned on", "two_factor_disabled" to "Second step turned off", "two_factor_reset" to "Second step reset from the command line", "two_factor_failed" to "Wrong code", "two_factor_locked" to "Codes locked",
    "two_factor_change_failed" to "Wrong password for a change of the second step", "recovery_codes_replaced" to "Recovery codes replaced", "recovery_code_used" to "Recovery code used", "sessions_revoked_others" to "Own other sessions signed out",
)
/** "nzb_library.folder_delete" is "NZB library: folder delete", as some name a part first. */
internal fun auditAction(code: String) = actions.of(code).replaceFirst(".", ": ").upper().replace(Regex("^Nzb"), "NZB")
/** "usenet_provider:3" is "Usenet provider 3". */
internal fun auditTarget(target: String): String {
    val at = target.indexOf(':')
    return if (at <= 0) target else "${mapOf("api_key" to "API key", "ai_key" to "AI key").of(target.take(at)).upper()} ${target.drop(at + 1)}"
}

@Composable
internal fun AuditPage() = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val now = now
    var opened by remember { mutableStateOf<AuditEntry?>(null) }
    TopBar("Audit log", { shell.back() })
    val list = rememberPaged<AuditEntry>("audit", Topic.SETUP, id = { it.id }) { after ->
        val page = get<List<AuditEntry>>("audit", "before" to after, "limit" to 50)
        Chunk(page, page.lastOrNull()?.takeIf { page.size == 50 }?.id?.toString())
    }
    LongList(list, { it.id }, { Empty(Icons.List, "Nothing recorded yet", "Sign-ins and changes are listed here.") }, Modifier.weight(1f)) { e, first, last ->
        CardRow(first, last, onClick = { opened = e }) { Lines(auditAction(e.action), parts(e.actor, e.target?.let(::auditTarget), ago(e.at, now))) }
    }
    BottomSheet(opened, { auditAction(it.action) }, { opened = null }) { e ->
        Column(Modifier.padding(horizontal = Sizes.pad)) {
            Fact("When", moment(e.at)); Fact("Who", e.actor); FactIf("What", e.target?.let(::auditTarget))
            for ((key, value) in (e.detail as? JsonObject).orEmpty()) Fact(key.replace('_', ' ').upper(), (value as? JsonPrimitive)?.contentOrNull ?: value.toString())
        }
    }
}
