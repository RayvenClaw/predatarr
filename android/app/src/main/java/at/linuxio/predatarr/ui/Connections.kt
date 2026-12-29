package at.linuxio.predatarr.ui

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.gen.*
import java.time.LocalDate
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

// What Predatarr itself reaches: Usenet providers, proxies, download clients, channels for messages, and media servers.
// None of their passwords and keys is ever shown again, so a form with an empty one keeps what is stored.

/** One of them in a list. */
private class Served(val id: Long, val name: String, val hint: String, val on: Boolean, val said: String, val mood: Mood)

@Composable
private fun ServiceList(kind: String, loaded: Loaded<out List<Any>>, all: List<Served>, none: String, add: String) {
    val shell = shell
    Await(loaded) {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            if (all.isEmpty()) Muted(none)
            else Card(spacing = 4.dp) {
                for (one in all) NavRow(one.name, one.hint, trailing = { MoodTag(if (one.on) one.said else "Off", if (one.on) one.mood else Mood.QUIET) }) { shell.go(Page.Service(kind, one.id)) }
            }
            Button(add, Modifier.fillMaxWidth(), Icons.Plus) { shell.go(Page.Service(kind)) }
        }
    }
}

/** What the last use came to: an error counts until something worked after it. */
private fun last(error: String?, errorAt: Long?, okAt: Long?, now: Long, done: String): Pair<String, Mood> =
    if (error != null && (errorAt ?: 0) >= (okAt ?: 0)) "Failed" to Mood.BAD else if (okAt != null) "$done ${ago(okAt, now)}" to Mood.GOOD else "New" to Mood.QUIET

/** The proxy something goes through. */
@Composable
fun ProxyField(label: String, value: Long?, hint: String = "If the proxy is down, nothing is sent: it never goes direct.", onChange: (Long?) -> Unit) {
    val all = rememberLoaded<List<ProxyOut>>("proxies", Topic.SETUP) { get("proxies") }.value.orEmpty()
    if (all.isEmpty() && value == null) return
    Pick(label, listOf<Pair<Long?, String>>(null to "Directly") + all.map { it.id to it.name }, value, hint = hint, onPick = onChange)
}

@Composable
fun ServicePage(kind: String, id: Long?) {
    // the lists are short, and hold all there is to know of each
    @Composable fun <T : Any> One(path: String, name: String, all: Loaded<List<T>>, of: (T) -> Long, form: @Composable (T?) -> Unit) {
        val shell = shell
        val one = all.value?.firstOrNull { of(it) == id }
        if (id == null || one != null) form(one) else Column { TopBar(name, { shell.back() }); Await(all) { Muted("This one is gone.", Modifier.padding(Sizes.edge)) } }
    }
    when (kind) {
        "usenet" -> One("usenet/providers", "Usenet provider", rememberProviders(), { it.id }) { ProviderForm(it) }
        "proxies" -> One("proxies", "Proxy", rememberLoaded<List<ProxyOut>>("proxies", Topic.SETUP) { get("proxies") }, { it.id }) { ProxyForm(it) }
        "download-clients" -> One("download-clients", "Download client", rememberLoaded<List<DownloadClientOut>>("download clients", Topic.SETUP) { get("download-clients") }, { it.id }) { ClientForm(it) }
        "notifications" -> One("notifications", "Channel", rememberLoaded<List<ChannelOut>>("channels", Topic.SETUP) { get("notifications") }, { it.id }) { ChannelForm(it) }
        "media-servers" -> One("media-servers", "Media server", rememberLoaded<List<MediaServerOut>>("media servers", Topic.SETUP) { get("media-servers") }, { it.id }) { MediaServerForm(it) }
    }
}

/** What the forms have in common: the bar with the bin, the test of what is stored, and saving. */
@Composable
private fun ServiceForm(
    title: String, path: String, id: Long?, name: String, gone: String, dirty: Boolean, wrong: Boolean, what: () -> JsonObject, tried: () -> Unit, test: (suspend () -> String)?, fields: @Composable ColumnScope.() -> Unit,
) = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val spot = spot
    TopBar(title, { shell.back() }) {
        if (id != null) IconButton(Icons.Trash, "Delete") { shell.question = Question("Delete $name?", gone, "Delete", danger = true) { shell.run { shell.api.delete("$path/$id"); shell.app.live.bump(Topic.SETUP); shell.leave(spot) } } }
    }
    Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(Sizes.edge), Arrangement.spacedBy(12.dp)) {
        fields()
        if (test != null) Button("Test it", Modifier.fillMaxWidth(), Icons.Refresh, enabled = !shell.busy) { shell.run { shell.say(test()); shell.app.live.bump(Topic.SETUP) } }
    }
    SaveBar(dirty, if (id == null) "Add it" else "Save") {
        tried()
        if (!wrong) shell.run {
            shell.api.change(if (id == null) "POST" else if (path == "usenet/providers") "PATCH" else "PUT", if (id == null) path else "$path/$id", what())
            shell.app.live.bump(Topic.SETUP)
            shell.leave(spot)
        }
    }
}

private fun nameFault(name: String) = "1 to 64 characters.".takeIf { name.trim().length !in 1..64 }

// ---- Usenet ----

@Composable
private fun rememberProviders() = rememberLoaded<List<ProviderOut>>("providers", Topic.SETUP) { get("usenet/providers") }

@Composable
internal fun ColumnScope.UsenetSettings() {
    val loaded = rememberProviders()
    val now = now
    Muted("The servers a release is streamed from. Their passwords are stored encrypted.")
    ServiceList("usenet", loaded, loaded.value.orEmpty().map { p ->
        val quota = if (p.quotaGb > 0) "${size(p.quotaUsedBytes)} of ${number(p.quotaGb)} GB used" else null
        Served(p.id, p.name, parts("${p.host}:${p.port}", count(p.maxConnections, "connection"), quota, p.accountEndsOn?.let { "account ends on $it" }), p.enabled, if (p.priority == 0L) "Primary" else "Backup", if (p.priority == 0L) Mood.GOOD else Mood.BUSY)
    }, "Add the server of your Usenet account to stream releases.", "Add a provider")
    StreamSettings()
    StreamGuide()
}

private class Limit(val key: String, val label: String, val hint: String, val least: Long, val most: Long, val of: (StreamSettings) -> Long)
private val limits = listOf(
    Limit("stream_per_user", "Streams per user", "How many a person may run at once.", 1, 10) { it.streamPerUser },
    Limit("stream_total", "Streams in all", "All people together. Each one holds connections to your providers.", 1, 32) { it.streamTotal },
    Limit("stream_idle_s", "Seconds idle before a stream ends", "One nobody asks about is stopped after this long.", 30, 3600) { it.streamIdleS },
    Limit("stream_detach_s", "Seconds a closed page keeps its stream", "Whoever comes back within this time finds the stream still there.", 5, 300) { it.streamDetachS },
    Limit("download_limit_mbps", "Download cap, Mbit/s", "For what is read from your providers for streams and checks. 0 is no cap.", 0, 100_000) { it.downloadLimitMbps },
    Limit("serve_limit_mbps", "Sending cap, Mbit/s", "For what is sent to players and downloads. 0 is no cap.", 0, 100_000) { it.serveLimitMbps },
    Limit("library_check_days", "Check saved NZBs every so many days", "Asks for a few articles of one saved NZB every few minutes, and tells you when one has gone. 0 is only when you ask for it.", 0, 365) { it.libraryCheckDays },
)

@Composable
private fun rememberStreamSettings() = rememberLoaded<StreamSettings>("stream settings", Topic.SETUP) { get("usenet/settings") }

@Composable
private fun StreamSettings() {
    val shell = shell
    val loaded = rememberStreamSettings()
    Await(loaded) { set ->
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            fun send(what: JsonObject) = shell.run { loaded.value = shell.api.send("PATCH", "usenet/settings", what); shell.say("Saved.") }
            Card(title = "Streams") {
                Toggle("Convert XviD and DivX video to H.264", set.convertVideo, hint = "For players that cannot show these old files. Takes about one CPU core of the server for each stream. Off, such releases are refused.") { send(body("convert_video" to it)) }
                Toggle("Check releases before Sonarr and Radarr get them", set.grabCheck, hint = "Asks your providers about a few articles of each file. One that is clearly incomplete counts as gone, so the next one is taken. Adds a few seconds to each grab.") { send(body("grab_check" to it)) }
                Toggle("Allow casting over plain HTTP", set.castHttp, hint = "A Chromecast or Apple TV does not trust Predatarr's own certificate. With this on its link works over http too, and the film crosses your network unencrypted.") { send(body("cast_http" to it)) }
            }
            Card(title = "Limits and caps") {
                var draft by rememberDraft(set.streamTotal, set.streamPerUser) { emptyMap<String, Long?>() }
                fun now(one: Limit) = if (one.key in draft) draft[one.key] else one.of(set)
                for (one in limits) NumberField(now(one), one.label, hint = one.hint, least = one.least, most = one.most) { draft = if (it == one.of(set)) draft - one.key else draft + (one.key to it) }
                val each = now(limits[0]); val all = now(limits[1])
                val wrong = limits.any { l -> now(l).let { it == null || it !in l.least..l.most } }
                val more = each != null && all != null && each > all
                if (more) Text("One person cannot have more streams than there are in all.", color = look.danger, style = Type.small)
                Guard(draft.isNotEmpty())
                if (draft.isNotEmpty()) Button("Save the limits", Modifier.fillMaxWidth(), Icons.Check, primary = true, enabled = !wrong && !more && !shell.busy) { shell.run { loaded.value = shell.api.send("PATCH", "usenet/settings", body(*draft.toList().toTypedArray())); draft = emptyMap(); shell.say("Saved.") } }
            }
        }
    }
}

/** How many connections a number of streams takes. */
@Composable
private fun StreamGuide() = Card(title = "How many connections do you need?") {
    var speed by rememberSaveable { mutableStateOf<Double?>(null) }
    val asked = speed?.takeIf { it in 0.1..50.0 }
    Muted("A stream reads ahead faster than it plays, so each takes several connections at once.")
    NumberField(speed, "Speed of one connection, MB/s", hint = "0.75 unless you know better.", whole = false, least = 0.1, most = 50.0, empty = "0.75") { speed = it }
    Await(rememberLoaded<Guide>("usenet guide $asked", Topic.SETUP) { get("usenet/guide", "mbps" to asked) }) { g ->
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text("Your primary providers give you ${count(g.totalConnections, "connection")}${if (g.backupConnections > 0) ", and ${number(g.backupConnections)} more on backups for articles that are missing" else ""}.")
            for (t in g.tiers) Lines("${t.name}, ${t.mbitMin} to ${t.mbitMax} Mbit/s", "${t.connectionsMin} to ${t.connectionsMax} connections for each stream, so ${count(t.streams, "stream")} at once")
            Muted(g.warning)
        }
    }
}

@Serializable
private data class ProviderDraft(val name: String = "", val host: String = "", val port: Long? = 563, val user: String = "", val password: String = "", val connections: Long? = 8, val depth: Long = 2, val backup: Boolean = false, val on: Boolean = true, val ca: String = "", val noCa: Boolean = false, val end: String = "")

@Composable
private fun ProviderForm(p: ProviderOut?) {
    val shell = shell
    val start = if (p == null) ProviderDraft() else ProviderDraft(p.name, p.host, p.port, p.username, "", p.maxConnections, p.pipelineDepth, p.priority == 1L, p.enabled, "", false, p.accountEndsOn.orEmpty())
    var d by rememberDraft(start) { start }
    var tried by rememberSaveable { mutableStateOf(false) }
    fun shown(text: String?) = text.takeIf { tried }
    val host = d.host.trim()
    val moved = p != null && (host != p.host || d.port != p.port || d.user != p.username || !d.noCa && d.ca.isNotBlank())
    val badHost = "A name or an IP address, without https://, a port or a path.".takeIf { host.isEmpty() || Regex("[\\s/@]|://").containsMatchIn(host) || Regex("^[^:]*:[^:]*$").matches(host) }
    val badUser = "1 to 256 characters.".takeIf { d.user.length !in 1..256 }
    val badPassword = if (d.password.length > 256) "At most 256 characters." else if (d.password.isNotEmpty()) null else if (p == null) "Enter the password of the account." else if (moved) "Enter it again, as the server, the name or the certificate changed." else null
    val badEnd = "Write it like 2027-01-31.".takeIf { d.end.isNotBlank() && runCatching { LocalDate.parse(d.end.trim()) }.isFailure }
    val wrong = nameFault(d.name) != null || badHost != null || badUser != null || badPassword != null || badEnd != null || d.port == null || d.port !in 1L..65535L || d.connections == null || d.connections !in 1L..100L
    ServiceForm(p?.name ?: "New provider", "usenet/providers", p?.id, d.name, "Streams stop using this provider. The account itself is not touched.", d != start, wrong, what = {
        val all = mutableMapOf<String, Any?>("name" to d.name.trim(), "host" to host, "port" to d.port, "username" to d.user, "max_connections" to d.connections, "pipeline_depth" to d.depth, "priority" to if (d.backup) 1 else 0, "enabled" to d.on, "account_ends_on" to d.end.trim().ifEmpty { null })
        if (d.password.isNotEmpty()) all["password"] = d.password
        if (d.noCa) all["ca_pem"] = null else if (d.ca.isNotBlank()) all["ca_pem"] = d.ca.trim()
        body(*all.toList().toTypedArray())
    }, { tried = true }, test = if (p == null) null else ({ val r: TestOut = shell.api.make("POST", "usenet/providers/${p.id}/test"); if (r.ok) "Connected. Login ${r.loginMs} ms, round trip ${r.roundTripMs} ms." else r.message })) {
        Field(d.name, { d = d.copy(name = it) }, "Name", placeholder = "Main", error = shown(nameFault(d.name)))
        Field(d.host, { d = d.copy(host = it) }, "Server", placeholder = "news.example.com", hint = "Read over TLS only, and its certificate is always checked.", error = shown(badHost), typed = Typed.ADDRESS)
        NumberField(d.port, "TLS port", least = 1, most = 65535) { d = d.copy(port = it) }
        Field(d.user, { d = d.copy(user = it) }, "User name", error = shown(badUser), typed = Typed.ADDRESS)
        Field(d.password, { d = d.copy(password = it) }, "Password", hint = if (p?.hasPassword == true) "One is stored. Leave this empty to keep it." else null, error = shown(badPassword), typed = Typed.SECRET)
        NumberField(d.connections, "Connections", hint = "What your provider allows, less what SABnzbd or others use on this account.", least = 1, most = 100) { d = d.copy(connections = it) }
        Pick("Requests per connection", (1L..4L).map { it to "$it" }, d.depth, hint = "Sent at once without waiting. Lower it if the provider drops connections.") { d = d.copy(depth = it) }
        Toggle("Backup provider", d.backup, hint = "Only asked for articles the primary ones lack.") { d = d.copy(backup = it) }
        Toggle("On", d.on) { d = d.copy(on = it) }
        Field(d.end, { d = d.copy(end = it) }, "Account ends on", placeholder = "2027-01-31", hint = "You are told when that day comes near.", error = shown(badEnd))
        Field(d.ca, { d = d.copy(ca = it, noCa = false) }, "Extra CA certificate", hint = if (p?.hasCa == true) "One is stored. Paste another to replace it." else "PEM, only for a server with a private certificate.", lines = 3, last = true)
        if (p?.hasCa == true) Toggle("Remove the stored certificate", d.noCa) { d = d.copy(noCa = it, ca = if (it) "" else d.ca) }
        if (p != null) Quota(p)
    }
}

@Composable
private fun Quota(p: ProviderOut) = Card(title = "Quota and retention") {
    val shell = shell
    var gb by remember(p.quotaGb) { mutableStateOf<Long?>(p.quotaGb) }
    var days by remember(p.quotaDays) { mutableStateOf<Long?>(p.quotaDays) }
    var keep by remember(p.retentionDays) { mutableStateOf<Long?>(p.retentionDays) }
    Muted("For an account that allows so much data in a period. Near the cap the provider is asked last, at the cap not at all until the period ends.")
    if (p.quotaGb > 0) Meter("Used in this period", p.quotaUsedBytes, p.quotaGb * 1_000_000_000, text = "${size(p.quotaUsedBytes)} of ${number(p.quotaGb)} GB")
    NumberField(gb, "Gigabytes in a period", hint = "0 is no quota.", most = 1_000_000) { gb = it }
    NumberField(days, "Days in a period", least = 1, most = 366) { days = it }
    NumberField(keep, "Days of posts it keeps", hint = "0 if you do not know. A saved NZB older than this is marked as probably gone.", most = 20_000) { keep = it }
    if (gb != p.quotaGb || days != p.quotaDays || keep != p.retentionDays) Button("Save the quota", Modifier.fillMaxWidth(), Icons.Check, enabled = !shell.busy && gb != null && days != null && keep != null) {
        shell.run { shell.api.change("PUT", "usenet/providers/${p.id}/quota", QuotaIn(days = days!!, gb = gb!!, retentionDays = keep)); shell.app.live.bump(Topic.SETUP); shell.say("Saved.") }
    }
}

// ---- proxies ----

private val schemes = listOf("socks5h" to "SOCKS5, names resolved at the proxy", "socks5" to "SOCKS5, names resolved here", "https" to "HTTPS", "http" to "HTTP", "wireguard" to "WireGuard VPN", "openvpn" to "OpenVPN")
private val ports = mapOf("socks5h" to 1080L, "socks5" to 1080L, "https" to 443L, "http" to 3128L)

@Composable
internal fun ColumnScope.ProxySettings() {
    val shell = shell
    val loaded = rememberLoaded<List<ProxyOut>>("proxies", Topic.SETUP) { get("proxies") }
    val all = loaded.value.orEmpty()
    Muted("Save a proxy, or a WireGuard or OpenVPN connection, and choose it for an indexer, or for all Usenet traffic below.")
    ServiceList("proxies", loaded, all.map { p ->
        val used = listOfNotNull(if (p.indexers > 0) count(p.indexers, "indexer") else null, if (p.downloadClients > 0) count(p.downloadClients, "download client") else null, if (p.notifyChannels > 0) count(p.notifyChannels, "channel") else null, if (p.usenet) "Usenet" else null, if (p.backupFor > 0) "as a backup" else null)
        val (said, mood) = when { p.onBackup -> "On its backup" to Mood.WARN; p.lastTestOk == true -> "Works" to Mood.GOOD; p.lastTestOk == false -> "Failed" to Mood.BAD; else -> "Not tested" to Mood.QUIET }
        Served(p.id, p.name, parts(schemes.toMap()[p.scheme], p.host.takeIf { it.isNotEmpty() }?.let { "$it:${p.port}" }, if (used.isEmpty()) "not used" else "used by ${used.joinToString(", ")}", p.lastExitIp?.let { "leaves from $it" }), true, said, mood)
    }, "Everything goes out directly until you add one.", "Add a proxy")
    val set = rememberStreamSettings()
    if (all.isNotEmpty()) set.value?.let { s ->
        Card { ProxyField("Usenet traffic goes through", s.proxyId, "Every stream reads from your providers through it. If it is down they fail, and never go direct. Changing it stops running streams.") { to -> shell.run { set.value = shell.api.send("PATCH", "usenet/settings", body("proxy_id" to to)); shell.app.live.bump(Topic.SETUP); shell.say("Saved.") } } }
    }
}

@Serializable
private data class ProxyDraft(val name: String = "", val scheme: String = "socks5h", val host: String = "", val port: Long? = 1080, val user: String = "", val password: String = "", val config: String = "", val backup: Long? = null)
private val ProxyDraft.vpn get() = scheme == "wireguard" || scheme == "openvpn"

@Composable
private fun ProxyForm(p: ProxyOut?) {
    val shell = shell
    val start = if (p == null) ProxyDraft() else ProxyDraft(p.name, p.scheme, p.host, p.port, p.username.orEmpty(), "", "", p.backupId)
    var d by rememberDraft(start) { start }
    var tried by rememberSaveable { mutableStateOf(false) }
    fun shown(text: String?) = text.takeIf { tried }
    val stored = p?.scheme == d.scheme
    val choose = rememberChooser("*/*", most = 64 * 1024) { d = d.copy(config = it.bytes.decodeToString()) }
    val badHost = "Enter the host of the proxy.".takeIf { !d.vpn && d.host.isBlank() }
    val badConfig = if (!d.vpn) null else if (d.config.length > 64 * 1024) "At most 64 KiB." else if (d.config.isBlank() && !stored) "Paste the config, or choose its file." else null
    val badPassword = if (d.password.length > 255) "At most 255 characters." else if (d.password.isNotEmpty() && d.user.isBlank()) "A password needs a user name." else null
    val broken = badHost != null || badConfig != null || badPassword != null || !d.vpn && (d.port == null || d.port !in 1L..65535L)
    fun fields(): Array<Pair<String, Any?>> = buildList {
        add("scheme" to d.scheme)
        if (d.vpn) { if (d.config.isNotBlank()) add("config" to d.config) } else { add("host" to d.host.trim()); add("port" to d.port) }
        if (d.user.isNotBlank()) add("username" to d.user.trim())
        if (d.password.isNotEmpty()) add("password" to d.password)
    }.toTypedArray()
    ServiceForm(p?.name ?: "New proxy", "proxies", p?.id, d.name, "One that something still goes through cannot be deleted, as that traffic would go out directly.", d != start, nameFault(d.name) != null || broken, what = {
        body("name" to d.name.trim(), *fields(), *(if (d.vpn) arrayOf<Pair<String, Any?>>("backup_id" to d.backup) else emptyArray()))
    }, { tried = true }, test = {
        tried = true
        if (broken) "Fill in the fields first." else {
            val r: ProxyTestResult = shell.api.send("POST", "proxies/test", body(*fields(), *(if (p != null) arrayOf<Pair<String, Any?>>("id" to p.id) else emptyArray())))
            if (r.ok) "It works. Requests leave from ${r.exitIp ?: "another address"}${r.latencyMs?.let { " in $it ms" }.orEmpty()}." else r.message
        }
    }) {
        Field(d.name, { d = d.copy(name = it) }, "Name", placeholder = "VPN gateway", error = shown(nameFault(d.name)))
        Pick("Type", schemes, d.scheme, hint = if (d.scheme == "http") "Gets its login, and the requests of an HTTP indexer, in the clear. Only for a network you trust." else if (d.vpn) "Predatarr runs this VPN itself, for what you send through it. The rest of the host stays off it." else null) { to ->
            d = d.copy(scheme = to, port = if (d.port == ports[d.scheme] || d.port == null) ports[to] else d.port, user = if (to == "wireguard") "" else d.user, password = if (to == "wireguard") "" else d.password)
        }
        if (d.vpn) {
            Field(d.config, { d = d.copy(config = it) }, if (d.scheme == "wireguard") "WireGuard config" else "OpenVPN config", lines = 6, error = shown(badConfig), typed = Typed.ADDRESS, hint = if (stored) "One is stored, and never shown again. Paste another to replace it." else if (d.scheme == "wireguard") "The whole .conf of your provider, with its keys. One [Peer]. Scripts in it never run." else "The whole .ovpn, with certificates and keys in it. Scripts never run, and files it names are not opened.")
            Button("Choose its file", Modifier.fillMaxWidth(), Icons.File, onClick = choose)
            val others = rememberLoaded<List<ProxyOut>>("proxies", Topic.SETUP) { get("proxies") }.value.orEmpty().filter { it.id != p?.id && (it.scheme == "wireguard" || it.scheme == "openvpn") }
            if (others.isEmpty()) Muted("To have a second VPN take over when this one stops answering, save that one first.")
            else Pick("Backup VPN", listOf<Pair<Long?, String>>(null to "None") + others.map { it.id to it.name }, d.backup, hint = "Takes over while this one does not answer or has no internet, and hands back once it does. With both down, nothing goes out.") { d = d.copy(backup = it) }
        } else {
            Field(d.host, { d = d.copy(host = it) }, "Host", placeholder = "proxy.example.com", error = shown(badHost), typed = Typed.ADDRESS)
            NumberField(d.port, "Port", least = 1, most = 65535) { d = d.copy(port = it) }
        }
        if (d.scheme != "wireguard") {
            Field(d.user, { d = d.copy(user = it) }, "User name", hint = "If it asks for one.", typed = Typed.ADDRESS)
            Field(d.password, { d = d.copy(password = it) }, "Password", hint = if (p?.hasPassword == true) "One is stored. Leave this empty to keep it." else null, error = shown(badPassword), typed = Typed.SECRET, last = true)
        }
        Muted("The test asks www.cloudflare.com which address the request came from. Nothing else calls that site.")
    }
}

// ---- download clients ----

@Composable
internal fun ColumnScope.ClientSettings() {
    val now = now
    val loaded = rememberLoaded<List<DownloadClientOut>>("download clients", Topic.SETUP) { get("download-clients") }
    Muted("SABnzbd or NZBGet, to send a saved NZB or a search result to. To send to Sonarr or Radarr instead, allow it in the settings of the instance.")
    ServiceList("download-clients", loaded, loaded.value.orEmpty().map { c ->
        val (said, mood) = last(c.lastError, c.lastErrorAt, c.lastSentAt, now, "Sent")
        Served(c.id, c.name, parts(if (c.kind == "sabnzbd") "SABnzbd" else "NZBGet", c.baseUrl, c.category, c.lastError.takeIf { mood == Mood.BAD }), c.enabled, said, mood)
    }, "Until you add one, there is no Send button anywhere.", "Add a download client")
}

@Serializable
private data class ClientDraft(val name: String = "", val kind: String = "sabnzbd", val url: String = "", val http: Boolean = false, val user: String = "", val secret: String = "", val category: String = "", val proxy: Long? = null, val on: Boolean = true)

@Composable
private fun ClientForm(c: DownloadClientOut?) {
    val shell = shell
    val start = if (c == null) ClientDraft() else ClientDraft(c.name, c.kind, c.baseUrl, c.allowHttp, c.username.orEmpty(), "", c.category.orEmpty(), c.proxyId, c.enabled)
    var d by rememberDraft(start) { start }
    var tried by rememberSaveable { mutableStateOf(false) }
    fun shown(text: String?) = text.takeIf { tried }
    val sab = d.kind == "sabnzbd"
    val moved = c != null && (d.url.trim().trimEnd('/') != c.baseUrl.trimEnd('/') || d.user.trim() != c.username.orEmpty() || d.proxy != c.proxyId || d.http && !c.allowHttp)
    val badUrl = addressFault(d.url, d.http)
    val badSecret = if (d.secret.length > 256) "At most 256 characters." else if (sab && d.secret.isEmpty() && (c == null || moved)) "Enter the API key, in SABnzbd under Config, General." else null
    val badCategory = "Letters, digits, spaces and _ - . ( ) only.".takeIf { d.category.isNotBlank() && !Regex("[A-Za-z0-9 _.()-]{1,64}").matches(d.category.trim()) }
    ServiceForm(c?.name ?: "New download client", "download-clients", c?.id, d.name, "Its key is deleted with it.", d != start, nameFault(d.name) != null || badUrl != null || badSecret != null || badCategory != null, what = {
        val all = mutableMapOf<String, Any?>("name" to d.name.trim(), "kind" to d.kind, "base_url" to d.url.trim(), "allow_http" to d.http, "username" to d.user.trim().takeIf { !sab && it.isNotEmpty() }, "category" to d.category.trim().ifEmpty { null }, "enabled" to d.on, "proxy_id" to d.proxy)
        if (d.secret.isNotEmpty() || c == null || moved) all["secret"] = d.secret
        body(*all.toList().toTypedArray())
    }, { tried = true }, test = if (c == null) null else ({ shell.api.make<SendTestResult>("POST", "download-clients/${c.id}/test").message })) {
        if (c == null) Choice("What it is", listOf("sabnzbd" to "SABnzbd", "nzbget" to "NZBGet"), d.kind) { d = d.copy(kind = it) }
        Field(d.name, { d = d.copy(name = it) }, "Name", placeholder = if (sab) "SABnzbd" else "NZBGet", error = shown(nameFault(d.name)))
        Field(d.url, { d = d.copy(url = it) }, "Address", placeholder = if (sab) "https://sab.lan:8090/sabnzbd" else "https://nzbget.lan:6789", hint = if (sab) "As in the browser, without /api." else "As in the browser, without /jsonrpc.", error = shown(badUrl), typed = Typed.ADDRESS)
        Toggle("Allow plain HTTP", d.http, hint = "Only for one on your own network, as the key travels unencrypted.") { d = d.copy(http = it) }
        if (!sab) Field(d.user, { d = d.copy(user = it) }, "User name", placeholder = "nzbget", hint = "The ControlUsername of NZBGet.", typed = Typed.ADDRESS)
        Field(d.secret, { d = d.copy(secret = it) }, if (sab) "API key" else "Password", hint = if (moved) "Enter it again, as the address, the login or the proxy changed." else if (c != null) "One is stored. Leave this empty to keep it." else if (sab) "In SABnzbd under Config, General." else "The ControlPassword of NZBGet. Empty if it has none.", error = shown(badSecret), typed = Typed.SECRET)
        Field(d.category, { d = d.copy(category = it) }, "Category", hint = "The client's own one for what Predatarr sends. It may stay empty.", error = shown(badCategory), last = true)
        ProxyField("Send through", d.proxy) { d = d.copy(proxy = it) }
        Toggle("On", d.on) { d = d.copy(on = it) }
    }
}

// ---- messages ----

private val events = listOf(
    "items_exhausted" to "Items used every search attempt", "items_fixed" to "Items now meet their target after a hunt or a Bazarr search", "queue_action" to "An import or a removal was proposed or done", "usenet_paused" to "A Usenet provider was paused after repeated failures", "usenet_back" to "A paused Usenet provider answers again",
    "backup_failed" to "A scheduled database snapshot failed", "login_locked" to "Sign-in or two-factor codes were locked", "discovery_proposed" to "Discovery found titles to approve", "queue_no_progress" to "A download made no progress for a while",
    "integrity_failed" to "The check of the database found damage", "disk_low" to "Free space on the data volume is low", "library_rotted" to "A saved NZB is partly or wholly gone from Usenet", "instance_paused" to "An instance refused the API key or stopped answering",
    "instance_back" to "An instance answers again", "indexer_disabled" to "An indexer refused the credentials", "arr_health_gate" to "The health of an instance holds automatic searches back", "library_held" to "A sync was not applied, as far fewer items or many files are gone",
    "certificate_expiring" to "The TLS certificate ends within 14 days", "download_client_held" to "A download client is paused or out of space", "account_expiring" to "An account nears the end date you entered",
)
private val channelKinds = listOf("ntfy" to "ntfy", "webhook" to "Webhook", "email" to "Email")

@Composable
internal fun ColumnScope.ChannelSettings() {
    val now = now
    val loaded = rememberLoaded<List<ChannelOut>>("channels", Topic.SETUP) { get("notifications") }
    Muted("Word of what needs a look, by ntfy, a webhook or email. A burst becomes one message, and the same news comes at most every ten minutes.")
    ServiceList("notifications", loaded, loaded.value.orEmpty().map { c ->
        val (said, mood) = last(c.lastError, c.lastErrorAt, c.lastSentAt, now, "Sent")
        Served(c.id, c.name, parts(channelKinds.toMap()[c.kind], c.summary, "${c.events.size} of ${events.size} events", c.lastError.takeIf { mood == Mood.BAD }), c.enabled, said, mood)
    }, "Until you add one, what needs a look shows only here and in the browser.", "Add a channel")
}

@Serializable
private data class ChannelDraft(
    val name: String = "", val kind: String = "ntfy", val events: Set<String> = setOf("usenet_paused", "backup_failed", "login_locked"), val on: Boolean = true, val http: Boolean = false, val proxy: Long? = null, val url: String = "", val secret: String = "",
    val host: String = "", val port: Long? = 465, val security: String = "tls", val user: String = "", val password: String = "", val from: String = "", val to: String = "",
)

/** The addresses in a text, however they are parted. */
internal fun recipients(text: String) = text.split(Regex("[\\s,;]+")).filter { it.isNotEmpty() }
private val mail = Regex("""[^\s@,;"()\[\]\\]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)+""")

@Composable
private fun ChannelForm(c: ChannelOut?) {
    val shell = shell
    val start = if (c == null) ChannelDraft() else ChannelDraft(c.name, c.kind, c.events.toSet(), c.enabled, c.allowHttp, c.proxyId, port = null, security = "")
    var d by rememberDraft(start) { start }
    var tried by rememberSaveable { mutableStateOf(false) }
    fun shown(text: String?) = text.takeIf { tried }
    val email = d.kind == "email"
    val typed = if (email) d.port != start.port || listOf(d.host, d.security, d.user, d.password, d.from, d.to).any { it.isNotBlank() } else d.url.isNotBlank() || d.secret.isNotBlank()
    val keep = c != null && !typed
    val badUrl = if (keep || email) null else addressFault(d.url, d.http) ?: "Add the topic, as in https://ntfy.sh/my-topic.".takeIf { d.kind == "ntfy" && d.url.trim().substringAfter("://").substringAfter('/', "").trim('/').isEmpty() }
    val sent = recipients(d.to)
    fun mailFault(wrong: Boolean, text: String) = text.takeIf { email && !keep && wrong }
    val badHost = mailFault(d.host.isBlank(), "Enter the mail server.")
    val badLogin = mailFault(d.user.isBlank() != d.password.isEmpty(), "Give the login and its password, or neither.")
    val badFrom = mailFault(!mail.matches(d.from.trim()), "Enter the address of the sender.")
    val badTo = mailFault(sent.size !in 1..10 || !sent.all { mail.matches(it) }, "1 to 10 addresses, one on each line.")
    val badMail = email && !keep && (d.port == null || d.port !in 1L..65535L || d.security.isEmpty())
    val wrong = nameFault(d.name) != null || d.events.isEmpty() || d.secret.length > 512 || badMail || listOf(badUrl, badHost, badLogin, badFrom, badTo).any { it != null }
    val hidden = "What is stored is never shown again. Leave these empty to keep it, or fill in all of them to replace it.".takeIf { c != null }
    ServiceForm(c?.name ?: "New channel", "notifications", c?.id, d.name, "Its settings are deleted with it.", d != start, wrong, what = {
        val all = mutableMapOf<String, Any?>("name" to d.name.trim(), "events" to events.map { it.first }.filter { it in d.events }, "enabled" to d.on, "allow_http" to d.http, "proxy_id" to d.proxy)
        if (!keep) all["config"] = JsonObject(buildMap {
            put("kind", JsonPrimitive(d.kind))
            if (email) {
                putAll(body("host" to d.host.trim(), "port" to d.port, "security" to d.security, "from" to d.from.trim(), "to" to sent))
                if (d.user.isNotBlank()) putAll(body("username" to d.user.trim(), "password" to d.password))
            } else {
                put("url", JsonPrimitive(d.url.trim()))
                if (d.secret.isNotEmpty()) put(if (d.kind == "ntfy") "token" else "secret", JsonPrimitive(d.secret))
            }
        })
        body(*all.toList().toTypedArray())
    }, { tried = true }, test = if (c == null) null else ({ val r: NotifyTestResult = shell.api.make("POST", "notifications/${c.id}/test"); if (r.ok) "Sent. ${r.message}" else r.message })) {
        Muted("Messages hold counts and the names of instances only, never a release, title, provider, user or address.")
        if (c == null) Choice("What it is", channelKinds, d.kind) { d = d.copy(kind = it) }
        Field(d.name, { d = d.copy(name = it) }, "Name", placeholder = "My phone", error = shown(nameFault(d.name)))
        if (hidden != null) Muted(hidden)
        if (!email) {
            Field(d.url, { d = d.copy(url = it) }, if (d.kind == "ntfy") "Address of the topic" else "Address", placeholder = if (c != null) "unchanged" else if (d.kind == "ntfy") "https://ntfy.sh/a-long-random-topic" else "https://example.com/hook", hint = if (d.kind == "ntfy") "On ntfy.sh anyone who knows the topic can read it. Use a long random one, or a token." else "Gets each message as JSON.", error = shown(badUrl), typed = Typed.ADDRESS)
            Field(d.secret, { d = d.copy(secret = it) }, if (d.kind == "ntfy") "Access token" else "Signing secret", hint = if (d.kind == "ntfy") "If the topic needs one." else "Signs each message in X-Predatarr-Signature. It may stay empty.", error = shown("At most 512 characters.".takeIf { d.secret.length > 512 }), typed = Typed.SECRET, last = true)
            Toggle("Allow plain HTTP", d.http, hint = "Only for a server on your own network, as the message travels unencrypted.") { d = d.copy(http = it) }
        } else {
            Field(d.host, { d = d.copy(host = it) }, "Mail server", placeholder = if (c != null) "unchanged" else "smtp.example.com", error = shown(badHost), typed = Typed.ADDRESS)
            NumberField(d.port, "Port", least = 1, most = 65535, empty = if (keep) "unchanged" else null) { d = d.copy(port = it) }
            Pick("Encryption", (if (c != null) listOf("" to "Unchanged") else emptyList()) + listOf("tls" to "TLS, usually port 465", "starttls" to "STARTTLS, usually port 587"), d.security, hint = "There is no way without.") { to -> d = d.copy(security = to, port = if (d.port == null || d.port == 465L || d.port == 587L) when (to) { "tls" -> 465L; "starttls" -> 587L; else -> null } else d.port) }
            Field(d.user, { d = d.copy(user = it) }, "Login", hint = "If it asks for one.", error = shown(badLogin), typed = Typed.ADDRESS)
            Field(d.password, { d = d.copy(password = it) }, "Password", typed = Typed.SECRET)
            Field(d.from, { d = d.copy(from = it) }, "From", placeholder = if (c != null) "unchanged" else "predatarr@example.com", error = shown(badFrom), typed = Typed.ADDRESS)
            Field(d.to, { d = d.copy(to = it) }, "To", placeholder = if (c != null) "unchanged" else "me@example.com", hint = "1 to 10 addresses, one on each line.", error = shown(badTo), lines = 3, typed = Typed.ADDRESS, last = true)
        }
        ProxyField("Send through", d.proxy) { d = d.copy(proxy = it) }
        Toggle("On", d.on) { d = d.copy(on = it) }
        Card(spacing = 4.dp, title = "Tell about") {
            if (tried && d.events.isEmpty()) Text("Choose at least one.", color = look.danger, style = Type.small)
            for ((event, text) in events) Toggle(text, event in d.events) { on -> d = d.copy(events = if (on) d.events + event else d.events - event) }
        }
    }
}

// ---- media servers ----

private val serverKinds = listOf("jellyfin" to "Jellyfin", "emby" to "Emby", "plex" to "Plex")
private val serverErrors = mapOf(
    "timeout" to "did not answer in time", "unreachable" to "could not be reached", "auth_failed" to "refused the key", "redirected" to "answered with a redirect", "rejected" to "refused the request", "busy" to "is busy", "server_error" to "failed to answer",
    "protocol" to "gave an answer that makes no sense", "unreadable" to "has settings that cannot be read, so enter them again",
)

@Composable
internal fun ColumnScope.MediaServerSettings() {
    val now = now
    val loaded = rememberLoaded<List<MediaServerOut>>("media servers", Topic.SETUP) { get("media-servers") }
    Muted("After a hunt's import replaces a file, Jellyfin, Emby or Plex is told to look at the title again, so that it shows the audio and subtitles of the new file.")
    ServiceList("media-servers", loaded, loaded.value.orEmpty().map { m ->
        val (said, mood) = last(m.lastError, m.lastErrorAt, m.lastOkAt, now, "Told")
        Served(m.id, m.name, parts(serverKinds.toMap()[m.kind], m.summary, "${number(m.refreshed)} titles told", if (m.notFound > 0) "${number(m.notFound)} not found" else null, if (mood == Mood.BAD) "it ${serverErrors.of(m.lastError)}" else null), m.enabled, said, mood)
    }, "Until you add one, a replaced file shows there after its own next scan.", "Add a media server")
}

@Serializable private data class MediaServerDraft(val name: String = "", val kind: String = "jellyfin", val on: Boolean = true, val http: Boolean = false, val url: String = "", val token: String = "")

@Composable
private fun MediaServerForm(m: MediaServerOut?) {
    val shell = shell
    val start = if (m == null) MediaServerDraft() else MediaServerDraft(m.name, m.kind, m.enabled, m.allowHttp)
    var d by rememberDraft(start) { start }
    var tried by rememberSaveable { mutableStateOf(false) }
    fun shown(text: String?) = text.takeIf { tried }
    val keep = m != null && d.url.isBlank() && d.token.isBlank()
    val badUrl = if (keep) null else addressFault(d.url, d.http) ?: "Without a ? or # in it.".takeIf { d.url.any { it == '?' || it == '#' } }
    val badToken = "Enter the key, up to 512 characters without spaces.".takeIf { !keep && (d.token.trim().length !in 1..512 || d.token.trim().any(Char::isWhitespace)) }
    val plex = d.kind == "plex"
    ServiceForm(m?.name ?: "New media server", "media-servers", m?.id, d.name, "Its address and key are deleted with it.", d != start, nameFault(d.name) != null || badUrl != null || badToken != null, what = {
        body("name" to d.name.trim(), "kind" to d.kind, "enabled" to d.on, "allow_http" to d.http, *(if (keep) emptyArray() else arrayOf<Pair<String, Any?>>("config" to body("url" to d.url.trim(), "token" to d.token.trim()))))
    }, { tried = true }, test = if (m == null) null else ({ val r: MediaServerTest = shell.api.make("POST", "media-servers/${m.id}/test"); if (r.ok) "It works. ${r.message}" else r.message })) {
        if (m == null) Choice("What it is", serverKinds, d.kind) { d = d.copy(kind = it) }
        Field(d.name, { d = d.copy(name = it) }, "Name", placeholder = "Living room", error = shown(nameFault(d.name)))
        if (m != null) Muted("What is stored is never shown again. Leave address and key empty to keep them, or fill in both to replace them.")
        Field(d.url, { d = d.copy(url = it) }, "Address", placeholder = if (m != null) "unchanged" else if (plex) "https://plex.example.com:32400" else "https://jellyfin.example.com", hint = if (plex) "Plex scans its film or series libraries, as it cannot find one title by its id." else null, error = shown(badUrl), typed = Typed.ADDRESS)
        Field(d.token, { d = d.copy(token = it) }, if (plex) "Token" else "API key", hint = if (plex) "A Plex token (X-Plex-Token)." else "Make one in its dashboard under API keys.", error = shown(badToken), typed = Typed.SECRET, last = true)
        Toggle("Allow plain HTTP", d.http, hint = "Only for one on your own network, as the key travels unencrypted.") { d = d.copy(http = it) }
        Toggle("On", d.on) { d = d.copy(on = it) }
    }
}
