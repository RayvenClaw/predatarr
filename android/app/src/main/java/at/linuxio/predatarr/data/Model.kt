@file:OptIn(ExperimentalSerializationApi::class)

package at.linuxio.predatarr.data

import at.linuxio.predatarr.data.gen.AudioLanguageState
import at.linuxio.predatarr.data.gen.ChanceOut
import at.linuxio.predatarr.data.gen.ReleaseTimingOut
import at.linuxio.predatarr.data.gen.ClientNote
import at.linuxio.predatarr.data.gen.SeriesIgnoreOut
import at.linuxio.predatarr.data.gen.UpgradeLoop
import at.linuxio.predatarr.data.gen.WaiverOut
import at.linuxio.predatarr.data.gen.BazarrOut
import at.linuxio.predatarr.data.gen.SetupChange
import at.linuxio.predatarr.data.gen.SyncReport
import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNamingStrategy
import kotlinx.serialization.json.JsonObject

// What the server sends and takes, as far as the app needs it. The whole of it is in web/src/api/openapi.json.

/** Reads the server's answers. What a newer server adds is passed over. */
val wire = Json {
    ignoreUnknownKeys = true
    coerceInputValues = true
    explicitNulls = false
    namingStrategy = JsonNamingStrategy.SnakeCase
}

/** Writes every field, for what takes the place of all that was there. */
val whole = Json(wire) { encodeDefaults = true }

@Serializable data class Trouble(val error: Fault)
@Serializable data class Fault(val code: String = "", val message: String = "")
@Serializable data class Affected(val affected: Int = 0)

// ---- signing in ----

@Serializable data class Health(val status: String)
@Serializable data class Login(val username: String, val password: String)
@Serializable data class Me(val kind: String = "", val name: String = "", val role: String = "")
@Serializable data class Challenge(val challenge: String)
@Serializable data class SecondStep(val challenge: String, val code: String)
@Serializable data class NewKey(val name: String)
@Serializable data class MadeKey(val id: Long, val key: String)

// ---- findings ----

@Serializable data class Page<T>(val items: List<T> = emptyList(), val nextCursor: String? = null)

@Serializable
data class Item(
    val id: Long, val instanceId: Long = 0, val instanceName: String = "", val media: String = "", val title: String = "", val year: Int? = null,
    val season: Int? = null, val episode: Int? = null, val episodeTitle: String? = null, val seriesArrId: Long? = null, val hasPoster: Boolean = false,
    val status: String = "", val kinds: List<String> = emptyList(), val huntState: String = "", val attempts: Int = 0, val lastSearchedAt: Long? = null,
    val ignoredUntil: Long? = null, val blockedReason: String? = null, val quality: String? = null, val audio: List<String> = emptyList(),
    val subsEmbedded: List<String> = emptyList(), val subsExternal: List<String> = emptyList(), val inferred: Boolean = false, val monitored: Boolean = true, val waived: List<String> = emptyList(),
)

@Serializable
data class ItemDetail(
    val item: Item, val file: FileFacts? = null, val hunt: HuntFacts = HuntFacts(), val target: Named? = null, val trace: Trace = Trace(),
    val warnings: List<String> = emptyList(), val releaseCheck: CheckState = CheckState(), val originalLanguage: Language = Language(),
    val originalOverride: String? = null, val audioLanguage: AudioLanguageState = AudioLanguageState(), val fix: String? = null, val tags: List<String> = emptyList(),
    val seriesIgnore: SeriesIgnoreOut? = null, val upgradeLoop: UpgradeLoop? = null, val waiver: WaiverOut? = null,
)

@Serializable data class Named(val id: Long = 0, val name: String = "")
@Serializable data class Language(val code: String? = null, val name: String? = null, val raw: String? = null)
@Serializable data class Track(val lang: String? = null, val raw: String = "")
@Serializable data class SubFile(val lang: String? = null, val path: String = "", val forced: Boolean = false, val sdh: Boolean = false)
@Serializable data class QualityFacts(val name: String = "", val resolution: Int = 0, val source: String = "")

@Serializable
data class FileFacts(
    val relativePath: String = "", val size: Long = 0, val quality: QualityFacts = QualityFacts(), val cfScore: Int = 0, val releaseName: String? = null,
    val audio: List<Track>? = null, val embeddedSubs: List<Track>? = null, val externalSubs: List<SubFile>? = null,
    val cutoffNotMet: Boolean = false, val releaseLangs: List<Track> = emptyList(),
)

@Serializable
data class HuntFacts(
    val state: String = "", val attempts: Int = 0, val lastSearchedAt: Long? = null, val cooldownUntil: Long? = null, val note: String? = null,
    val ignoreReason: String? = null, val ignoredUntil: Long? = null, val chance: ChanceOut? = null, val emptySearches: Int = 0, val nextWaitSecs: Long = 0,
    val release: ReleaseTimingOut? = null,
)

@Serializable
data class Trace(
    val accept: String? = null, val preferred: String? = null, val alternatives: List<Alternative> = emptyList(), val quality: QualityTrace? = null,
    val excluded: String? = null, val mediaInfoMissing: Boolean = false, val subtitlesUnclear: Boolean = false, val upgradeUntil: Int? = null,
)

@Serializable data class Alternative(val result: String = "", val clauses: List<Clause> = emptyList())
@Serializable data class Clause(val clause: String = "", val mode: String = "", val result: String = "", val langs: List<Wanted> = emptyList())
@Serializable data class Wanted(val want: String = "", val result: String = "", val via: String? = null)
@Serializable data class QualityTrace(val result: String = "", val resolution: Int = 0, val minResolution: Int? = null, val cfScore: Int? = null, val minCfScore: Int? = null, val cutoffNotMet: Boolean = false)

@Serializable data class CheckState(val running: Boolean = false, val queued: Boolean = false, val error: String? = null, val takeableUntil: Long? = null, val last: Check? = null)
@Serializable
data class Check(
    val verdict: String = "", val total: Int = 0, val better: Int = 0, val grabbable: Int = 0, val checkedAt: Long = 0, val current: Boolean = false,
    val best: Release? = null, val rejections: List<Rejection> = emptyList(),
)
@Serializable data class Rejection(val reason: String = "", val count: Int = 0)
@Serializable
data class Release(val title: String = "", val quality: String = "", val size: Long = 0, val indexer: String? = null, val languages: List<String> = emptyList(), val rejected: Boolean = false)

@Serializable data class ItemActions(val action: String, val itemIds: List<Long>, val until: Long? = null, val reason: String? = null)
@Serializable data class GroupHunt(val instanceId: Long, val seriesArrId: Long, val season: Int? = null, val dryRun: Boolean = false)
@Serializable data class GroupHunted(val items: Int = 0, val queued: Int = 0, val searches: Int = 0)

// ---- downloads ----

@Serializable
data class Action(
    val id: Long, val action: String = "", val reason: String = "", val state: String = "", val title: String = "", val instanceId: Long = 0,
    val instanceName: String = "", val error: String? = null, val retryAt: Long? = null, val createdAt: Long = 0, val updatedAt: Long = 0, val detail: JsonObject = JsonObject(emptyMap()),
    val itemIds: List<Long> = emptyList(), val trigger: String = "",
)

/** What an [Action] was decided on. The server keeps it as it was, so any part may be missing. */
@Serializable data class Evidence(val messages: List<String> = emptyList(), val waitedSecs: Long? = null, val files: List<EvidenceFile> = emptyList())
@Serializable
data class EvidenceFile(
    val name: String = "", val quality: String = "", val languages: List<String> = emptyList(), val size: Long = 0, val items: List<String> = emptyList(),
    val verdict: Verdict? = null, val skip: String? = null, val selected: Boolean = false, val numbering: Numbering? = null,
)
@Serializable data class Verdict(val decision: String = "", val improves: List<String> = emptyList(), val blocks: List<String> = emptyList(), val arrUpgrade: Boolean = false)
@Serializable data class Numbering(val name: String = "", val item: String = "", val known: Boolean = false)

fun Action.evidence(): Evidence = runCatching { wire.decodeFromJsonElement(Evidence.serializer(), detail) }.getOrDefault(Evidence())

@Serializable
data class Entry(
    val instanceId: Long, val queueId: Long, val instanceName: String = "", val title: String = "", @kotlinx.serialization.SerialName("class") val kind: String = "",
    val status: String = "", val note: String? = null, val arrBlock: String? = null, val arrMessage: String? = null, val bytesLeft: Long? = null,
    val firstSeenAt: Long = 0, val lastProgressAt: Long = 0, val noProgress: Boolean = false, val left: Boolean = false, val openAction: String? = null,
    val client: ClientNote? = null, val blockedSince: Long? = null,
)
@Serializable data class Decide(val decision: String)
@Serializable data class Pending(val proposed: Int = 0, val noProgress: Int = 0)

// ---- the server and its instances ----

@Serializable data class Stats(val instanceId: Long, val total: Int = 0, val blocked: Int = 0, val statuses: Map<String, Int> = emptyMap(), val kinds: Map<String, Int> = emptyMap())
@Serializable data class Problem(val kind: String, val severity: String = "", val subject: String? = null, val detail: String? = null, val page: String = "/")
@Serializable data class Status(val version: String = "", val uptimeSeconds: Long = 0)

@Serializable
data class Instance(
    val id: Long, val name: String = "", val kind: String = "", val enabled: Boolean = true, val pausedReason: String? = null, val version: String? = null,
    val items: Int = 0, val run: Run = Run(), val lastSync: LastSync = LastSync(), val hunt: HuntStatus = HuntStatus(), val health: HealthSummary = HealthSummary(),
    val settings: InstanceSettings = InstanceSettings(), val baseUrl: String = "", val allowHttp: Boolean = false, val apiKeySet: Boolean = false, val authRetryAt: Long? = null,
    val bazarr: BazarrOut = BazarrOut(), val setupChange: SetupChange? = null,
)
@Serializable
data class Run(val running: Boolean = false, val syncing: Boolean = false, val phase: String? = null, val done: Int = 0, val total: Int = 0, val nextCycleAt: Long? = null, val nextSyncAt: Long? = null, val planned: Int = 0)
@Serializable data class LastSync(val at: Long? = null, val ok: Boolean? = null, val error: String? = null, val report: SyncReport? = null)
@Serializable
data class HuntStatus(
    val lastCycleAt: Long? = null, val lastCycleError: String? = null, val scheduleOpen: Boolean = true, val unitsLastHour: Int = 0, val hourlyCap: Int = 0,
    val unitsLastDay: Int = 0, val dailyCap: Int = 0, val upgradesLastDay: Int = 0, val dailyUpgradeCap: Int = 0, val upgradesDownloading: Int = 0,
    val queueTotal: Long? = null, val queueBytes: Long? = null, val queueCheckedAt: Long? = null, val scheduleChangesAt: Long? = null, val consecutiveFailures: Int = 0, val outstanding: Hunt? = null,
)
@Serializable data class HealthSummary(val errors: Int = 0, val warnings: Int = 0, val first: String? = null, val gate: Boolean = false, val gateReason: String? = null)
@Serializable
data class InstanceSettings(
    val queueMode: String = "", val queueBlocklist: Boolean = true, val queueRemoveFromClient: Boolean = true, val queueNotUpgradeTrustArr: Boolean = false,
    val huntingEnabled: Boolean = true, val windowMode: String = "always", val maxQueue: Long = 0, val maxQueueGb: Long = 0, val subtitleFix: String = "",
)

@Serializable
data class Hunt(
    val id: Long, val command: String = "", val state: String = "", val instanceName: String = "", val trigger: String = "", val createdAt: Long = 0,
    val finishedAt: Long? = null, val itemCount: Int = 0, val items: List<HuntItem> = emptyList(), val outcome: Outcome = Outcome(), val season: Int? = null, val searchUnits: Int = 0,
    val dispatchedAt: Long? = null, val removed: Int = 0,
)
@Serializable data class HuntItem(val id: Long = 0, val title: String = "", val season: Int? = null, val episode: Int? = null)
@Serializable data class Outcome(val items: Int? = null, val grabbed: Int? = null, val imported: Int? = null, val stillViolating: Int? = null, val error: String? = null)

@Serializable data class History(val days: List<Day> = emptyList())
@Serializable data class Day(val date: String, val searches: Int = 0, val fixed: Int = 0, val imports: Int = 0)

// ---- library ----

@Serializable data class Shelf(val items: List<Title> = emptyList(), val total: Int = 0, val offset: Int = 0)
@Serializable
data class Title(
    val id: Long, val media: String = "", val title: String = "", val year: Int? = null, val instanceId: Long = 0, val instanceName: String = "",
    val images: Map<String, String> = emptyMap(), val fileCount: Int = 0, val wantedCount: Int = 0, val sizeOnDisk: Long = 0, val monitored: Boolean = true,
)

@Serializable
data class TitleDetail(
    val id: Long, val media: String = "", val title: String = "", val year: Int? = null, val instanceId: Long = 0, val instanceName: String = "", val arrId: Long = 0,
    val images: Map<String, String> = emptyMap(), val fileCount: Int = 0, val wantedCount: Int = 0, val sizeOnDisk: Long = 0, val monitored: Boolean = true,
    val overview: String? = null, val genres: List<String> = emptyList(), val runtime: Int? = null, val studio: String? = null, val status: String? = null,
    val originalLanguage: String? = null, val qualityProfile: Named? = null, val targets: List<Named> = emptyList(), val nextAiring: Long? = null, val ratings: List<Rating> = emptyList(),
    val itemId: Long? = null, val itemStatus: String? = null, val seasons: List<Season> = emptyList(), val episodes: List<Episode> = emptyList(), val files: List<LibraryFile> = emptyList(),
    val instanceKind: String = "", val arrUrl: String? = null, val certification: String? = null, val collection: String? = null, val originalTitle: String? = null, val originalOverride: String? = null, val seriesType: String? = null,
    val path: String? = null, val tags: List<Named> = emptyList(), val alternateTitles: List<String> = emptyList(), val freshAt: Long? = null, val addedAt: Long? = null, val inCinemas: Long? = null, val digitalRelease: Long? = null,
    val physicalRelease: Long? = null, val firstAired: Long? = null, val lastAired: Long? = null, val imdbId: String? = null, val tmdbId: Long? = null, val tvdbId: Long? = null, val youtubeTrailerId: String? = null, val website: String? = null,
)
@Serializable data class Rating(val source: String = "", val value: Double = 0.0)
@Serializable data class Season(val number: Int, val episodeCount: Int = 0, val fileCount: Int = 0, val monitored: Boolean = true, val totalEpisodeCount: Int = 0, val sizeOnDisk: Long = 0)
@Serializable data class Episode(val itemId: Long, val fileId: Long? = null, val season: Int = 0, val episode: Int = 0, val title: String? = null, val airDate: Long? = null, val status: String? = null, val quality: String? = null, val monitored: Boolean = true)
@Serializable
data class LibraryFile(
    val id: Long, val quality: String = "", val relativePath: String = "", val size: Long = 0, val videoCodec: String? = null, val audioCodec: String? = null,
    val audioLanguages: String? = null, val subtitles: String? = null, val audioChannels: Double? = null, val mediaResolution: String? = null, val videoDynamicRange: String? = null, val videoBitDepth: Int? = null,
    val languages: List<String> = emptyList(), val runTime: String? = null, val releaseGroup: String? = null, val sceneName: String? = null, val edition: String? = null, val customFormatScore: Long? = null,
    val cutoffNotMet: Boolean? = null, val dateAdded: Long? = null,
)

// ---- adding a title ----

@Serializable data class Lookup(val results: List<Found> = emptyList(), val problems: List<LookupProblem> = emptyList(), val asked: Int = 0)
@Serializable data class LookupProblem(val name: String = "", val code: String = "")
@Serializable
data class Found(
    val kind: String = "", val title: String = "", val year: Int? = null, val overview: String? = null, val poster: String? = null, val tmdbId: Long? = null, val tvdbId: Long? = null,
    val seasons: Int? = null, val runtime: Int? = null, val instances: List<FoundIn> = emptyList(), val status: String? = null, val studio: String? = null,
    val genres: List<String> = emptyList(), val rating: Double? = null,
)
/** An instance that knows the title; [arrId] is set if it has it already. */
@Serializable data class FoundIn(val instanceId: Long, val name: String = "", val arrId: Long? = null, val libraryId: Long? = null)
@Serializable data class Options(val qualityProfiles: List<Named> = emptyList(), val rootFolders: List<String> = emptyList())
@Serializable
data class NewTitle(
    val instanceId: Long, val qualityProfileId: Long, val rootFolder: String, val monitor: String?, val minimumAvailability: String?, val seriesType: String?, val searchOnAdd: Boolean,
    val tmdbId: Long?, val tvdbId: Long?, val seasonFolder: Boolean? = null, val tags: List<String>? = null,
)
@Serializable data class Added(val added: Boolean = false, val libraryId: Long? = null)

// ---- upcoming ----

@Serializable
data class Candidate(
    val anilistId: Long, val catalog: String = "", val title: String = "", val format: String = "", val hasCover: Boolean = false, val start: PartialDate = PartialDate(),
    val genres: List<String> = emptyList(), val decision: Decision? = null, val siteUrl: String? = null, val episodes: Int? = null, val studios: List<String> = emptyList(),
    val isSequel: Boolean = false,
)
@Serializable data class PartialDate(val year: Int? = null, val month: Int? = null, val day: Int? = null)
@Serializable data class Decision(val state: String = "", val reason: String? = null, val plan: Plan? = null, val instanceId: Long? = null)
@Serializable data class Plan(val kind: String = "", val season: Int? = null, val tvdbId: Long? = null, val tmdbId: Long? = null)
