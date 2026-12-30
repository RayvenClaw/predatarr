package at.linuxio.predatarr.ui

import at.linuxio.predatarr.data.Action
import at.linuxio.predatarr.data.Hunt
import at.linuxio.predatarr.data.Instance
import at.linuxio.predatarr.data.Item
import at.linuxio.predatarr.data.PartialDate
import at.linuxio.predatarr.data.Plan
import at.linuxio.predatarr.data.Problem
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import java.text.NumberFormat
import java.util.Locale
import kotlin.math.abs
import kotlin.math.roundToLong

// Sizes, days and codes in words.

/** The word for a code; one that a newer server has made up is at least readable. */
fun Map<String, String>.of(code: String?): String = if (code.isNullOrEmpty()) "" else this[code] ?: code.replace('_', ' ')

fun parts(vararg parts: String?) = parts.filterNot { it.isNullOrBlank() }.joinToString(" · ")

fun number(n: Int): String = NumberFormat.getIntegerInstance().format(n)

fun count(n: Int, one: String, many: String = "${one}s") = "${number(n)} ${if (n == 1) one else many}"

fun size(bytes: Long): String {
    var left = bytes.toDouble()
    var unit = 0
    val units = listOf("B", "KB", "MB", "GB", "TB")
    while (left >= 1023.95 && unit < units.lastIndex) { left /= 1024; unit++ }
    return if (unit == 0) "$bytes B" else "%.1f %s".format(left, units[unit])
}

private val steps = listOf("year" to 365 * 86400L, "month" to 30 * 86400L, "week" to 7 * 86400L, "day" to 86400L, "hour" to 3600L, "minute" to 60L)

/** "3 hours ago", "in 5 minutes". The clocks of phone and server may differ a little, so close to [now] it says no number. */
fun ago(seconds: Long?, now: Long, coming: Boolean = false): String {
    if (seconds == null || seconds == 0L) return "never"
    val away = seconds - now
    if (abs(away) < 45) return if (coming) "in a moment" else "just now"
    val (unit, long) = steps.firstOrNull { abs(away) >= it.second } ?: steps.last()
    val n = (abs(away).toDouble() / long).roundToLong().coerceAtLeast(1)
    val some = "$n $unit${if (n == 1L) "" else "s"}"
    return if (away < 0) "$some ago" else "in $some"
}

/** What the server means by for ever: a day after the year 9999. */
fun forEver(seconds: Long) = seconds >= 253_402_300_800L

private val dayForm get() = DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM).withLocale(Locale.getDefault(Locale.Category.FORMAT))

fun day(seconds: Long): String = dayForm.format(Instant.ofEpochSecond(seconds).atZone(ZoneId.systemDefault()))

fun PartialDate.text(): String = when {
    year == null -> "No date yet"
    month == null -> "$year"
    day == null -> DateTimeFormatter.ofPattern("MMMM yyyy", Locale.ENGLISH).format(LocalDate.of(year, month, 1))
    else -> dayForm.format(LocalDate.of(year, month, 1).run { withDayOfMonth(this@text.day.coerceIn(1, lengthOfMonth())) })
}

/** A scene of Whisparr has only the year, an album or a book neither. */
fun episode(season: Int?, episode: Int?) = if (episode == null && season != null && season > 1900) "$season" else "S%s%s".format(season?.let { "%02d".format(it) } ?: "??", episode?.let { "E%02d".format(it) }.orEmpty())

/** Without the name of the episode, which stands below. */
fun Item.name() = if (media == "episode") (if (season == null && episode == null) title else "$title ${episode(season, episode)}") else if (year != null) "$title ($year)" else title

/** The names of languages are looked up by their two letters; the server and mediainfo write three, some in the older form. */
private val TWO = Locale.getISOLanguages().associateBy { Locale.forLanguageTag(it).isO3Language } +
    mapOf("alb" to "sq", "arm" to "hy", "baq" to "eu", "bur" to "my", "chi" to "zh", "cze" to "cs", "dut" to "nl", "fre" to "fr", "geo" to "ka", "ger" to "de", "gre" to "el", "ice" to "is", "mac" to "mk", "mao" to "mi", "may" to "ms", "per" to "fa", "rum" to "ro", "slo" to "sk", "tib" to "bo", "wel" to "cy")

fun language(code: String): String = if (code == "und") "unknown" else Locale.forLanguageTag(TWO[code] ?: code).getDisplayLanguage(Locale.ENGLISH).ifEmpty { code }

/** What Sonarr and Radarr write about the tracks of a file: `eng/ger`. */
fun languages(tracks: String?): String? = tracks?.split('/')?.map(String::trim)?.filter(String::isNotEmpty)?.distinct()?.joinToString(", ") { language(it) }

/** What a rule asks for: `deu`, `\$original` or `\$original=eng`. */
fun wanted(want: String): String {
    val code = want.substringBefore('=')
    if (code != "\$original") return language(code)
    return if ('=' in want) "original (${language(want.substringAfter('='))})" else "original language"
}

fun Problem.titled(): String = parts(subject).let { if (it.isEmpty()) PROBLEM.of(kind).replaceFirstChar(Char::uppercase) else "$it ${PROBLEM.of(kind)}" }

fun Problem.why(): String? = detail?.let { PROBLEM_WHY[kind]?.get(it) ?: it }

/** One word about how an instance is, and whether that is good. */
enum class Mood { GOOD, BUSY, QUIET, WARN, BAD }

fun Instance.state(): Pair<String, Mood> = when {
    pausedReason == "auth_failed" -> "API key rejected" to Mood.BAD
    pausedReason != null -> "Paused" to Mood.WARN
    !enabled -> "Disabled" to Mood.QUIET
    run.syncing -> "Syncing" to Mood.BUSY
    lastSync.ok == false -> "Sync failed" to Mood.BAD
    else -> "Active" to Mood.GOOD
}

/** What happens if it is approved; the web interface says the same. */
fun Action.consequence(instance: Instance?): String {
    if (action == "import") return "$instanceName imports the selected files. As with any upgrade it replaces the file the item has now, following its own recycle bin setting. Predatarr checks once more right before it asks."
    val set = instance?.settings
    val pending = reason == "pending_not_upgrade"
    val block = pending || reason == "not_upgrade" && set?.queueNotUpgradeTrustArr == true || set?.queueBlocklist != false
    return listOfNotNull(
        if (pending) "The download is stopped and removed from the queue." else "The download is removed from the queue.",
        "It is also removed from the download client, with its data.".takeIf { set?.queueRemoveFromClient != false },
        "The release is blocklisted so it is not downloaded again.".takeIf { block },
        "Library files are not touched.",
        "Predatarr checks once more right before it asks.".takeIf { pending },
    ).joinToString(" ")
}

fun Hunt.result(): String {
    val rescan = command.startsWith("Rescan")
    return parts(
        outcome.items?.let { "${count(it, "item")} checked" },
        outcome.stillViolating?.takeIf { !rescan || it > 0 }?.let { if (it == 0) "all fixed" else "${number(it)} still ${if (it == 1) "needs" else "need"} fixing" },
        outcome.grabbed?.takeIf { !rescan }?.let { if (it == 0) "nothing grabbed" else "${count(it, "release")} grabbed" },
        outcome.imported?.takeIf { !rescan && (outcome.grabbed ?: 0) > 0 }?.let { if (it == 0) "none imported" else "${number(it)} imported" },
        outcome.error?.let { (SYNC_ERROR[it] ?: HUNT_NOTE[it] ?: "error: $it").removeSuffix(".") },
    )
}

fun Plan.text() = when (kind) {
    "add_series" -> "Adds the series"
    "monitor_season" -> "Monitors season $season"
    "ensure_new_items" -> "Monitors new seasons"
    "add_movie" -> "Adds the movie"
    else -> kind.replace('_', ' ')
}
