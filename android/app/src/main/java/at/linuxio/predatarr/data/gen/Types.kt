// Written by android/scripts/wire.py from web/src/api/openapi.json. Do not edit.

package at.linuxio.predatarr.data.gen

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull

@Serializable
data class AliasIn(
    val title: String = "",
)

@Serializable
data class AliasOut(
    val blocked: Boolean = false, val id: Long = 0, val region: String? = null, val role: String = "", val source: String = "", val title: String = "",
)

@Serializable
data class Alternative(
    val audio: AudioRule? = null, val subtitles: SubtitleRule? = null,
)

@Serializable
data class AlternativeTrace(
    val clauses: List<ClauseTrace> = emptyList(), val result: String = "",
)

@Serializable
data class AnotherIn(
    val row: Long = 0, val search: String = "", val tried: List<Long> = emptyList(),
)

@Serializable
data class AnotherOut(
    val row: Long = 0, val stream: StreamInfo = StreamInfo(),
)

@Serializable
data class Answer(
    val season: Long? = null, val tvdbId: Long = 0,
)

@Serializable
data class AnswerCountsOut(
    val answers: Long = 0, val cachedLatency: LatencyOut = LatencyOut(), val coalesced: Long = 0, val errors: Long = 0, val extras: Long = 0,
    val filtered: Long = 0, val hits: Long = 0, val latency: LatencyOut = LatencyOut(), val misses: Long = 0, val releases: Long = 0,
    val stale: Long = 0, val upstreamLatency: LatencyOut = LatencyOut(),
)

@Serializable
data class AnswerGroupOut(
    val answers: Long = 0, val cachedLatency: LatencyOut = LatencyOut(), val coalesced: Long = 0, val errors: Long = 0, val extras: Long = 0,
    val filtered: Long = 0, val hits: Long = 0, val id: Long = 0, val latency: LatencyOut = LatencyOut(), val misses: Long = 0, val name: String = "",
    val releases: Long = 0, val stale: Long = 0, val upstreamLatency: LatencyOut = LatencyOut(),
)

@Serializable
data class AnswerHourOut(
    val avgMs: Long? = null, val cachedAvgMs: Long? = null, val coalesced: Long = 0, val date: String = "", val errors: Long = 0, val hits: Long = 0,
    val misses: Long = 0, val p95Ms: Long? = null, val stale: Long = 0, val upstreamAvgMs: Long? = null,
)

@Serializable
data class AnswerKindOut(
    val answers: Long = 0, val cachedLatency: LatencyOut = LatencyOut(), val coalesced: Long = 0, val errors: Long = 0, val extras: Long = 0,
    val filtered: Long = 0, val hits: Long = 0, val kind: String = "", val latency: LatencyOut = LatencyOut(), val misses: Long = 0,
    val releases: Long = 0, val stale: Long = 0, val upstreamLatency: LatencyOut = LatencyOut(),
)

@Serializable
data class AnswerOriginOut(
    val answers: Long = 0, val latency: LatencyOut = LatencyOut(), val origin: String = "",
)

@Serializable
data class AnswersOut(
    val byIndexer: List<AnswerGroupOut> = emptyList(), val byInstance: List<AnswerGroupOut> = emptyList(),
    val byKind: List<AnswerKindOut> = emptyList(), val byOrigin: List<AnswerOriginOut> = emptyList(), val hours: Long = 0,
    val series: List<AnswerHourOut> = emptyList(), val totals: AnswerCountsOut = AnswerCountsOut(),
)

@Serializable
data class ApiKeyInfo(
    val createdAt: Long = 0, val expired: Boolean = false, val expiresAt: Long? = null, val id: Long = 0, val lastUsedAt: Long? = null,
    val name: String = "", val scope: String = "",
)

@Serializable
data class ArrRequestOut(
    val answers: List<RequestOut> = emptyList(), val at: Long = 0, val dropped: Long = 0, val entry: String = "", val entryName: String = "",
    val filtered: Long = 0, val id: Long = 0, val instanceId: Long = 0, val instanceName: String = "", val kind: String = "", val ms: Long = 0,
    val note: String? = null, val query: String = "", val received: Long = 0, val releases: List<ReleaseOut> = emptyList(), val renamed: Long = 0,
    val sent: Long = 0, val skipped: List<SkippedOut> = emptyList(), val truncated: Boolean = false,
)

@Serializable
data class Assignments(
    val defaultTargetId: Long? = null, val overrides: List<TagRule> = emptyList(), val typeDefaults: List<TypeDefault> = emptyList(),
)

@Serializable
data class AudioLanguageIn(
    val language: String? = null, val scope: String = "",
)

@Serializable
data class AudioLanguageOut(
    val files: Long = 0,
)

@Serializable
data class AudioLanguageState(
    val season: String? = null, val title: String? = null, val untagged: Boolean = false,
)

@Serializable
data class AudioRule(
    val allOf: List<String>? = null, val anyOf: List<String>? = null,
)

@Serializable
data class AuditEntry(
    val action: String = "", val actor: String = "", val at: Long = 0, val detail: JsonElement = JsonNull, val id: Long = 0,
    val target: String? = null,
)

@Serializable
data class BazarrOut(
    val allowHttp: Boolean = false, val apiKeySet: Boolean = false, val baseUrl: String? = null, val configured: Boolean = false,
    val lastError: String? = null, val lastOkAt: Long? = null, val version: String? = null,
)

@Serializable
data class BazarrPut(
    val allowHttp: Boolean? = null, val apiKey: String? = null, val baseUrl: String = "",
)

@Serializable
data class BazarrTest(
    val allowHttp: Boolean? = null, val apiKey: String? = null, val baseUrl: String = "",
)

@Serializable
data class BazarrTestResult(
    val code: String? = null, val message: String? = null, val ok: Boolean = false, val version: String? = null,
)

@Serializable
data class BlockedGroup(
    val expiresAt: Long = 0, val id: Long = 0, val releaseGroup: String = "",
)

@Serializable
data class BulkChecks(
    val itemIds: List<Long> = emptyList(),
)

@Serializable
data class BulkChecksResult(
    val fresh: Long = 0, val ineligible: Long = 0, val refused: Long = 0, val started: Long = 0,
)

@Serializable
data class BulkEdit(
    val grabsPerDay: Long? = null, val maxConcurrent: Long? = null, val minIntervalMs: Long? = null, val priority: Long? = null,
    val queriesPerDay: Long? = null, val timeoutS: Long? = null,
)

@Serializable
data class CacheOut(
    val bytes: Long = 0, val entries: Long = 0, val hits: Long = 0, val maxAgeMinutes: Long? = null, val maxBytes: Long = 0,
)

@Serializable
data class CacheSettingsOut(
    val maxAgeMinutes: Long? = null, val removed: Long = 0,
)

@Serializable
data class CandidateDetail(
    val anilistId: Long = 0, val catalog: String = "", val country: String? = null, val decision: DecisionOut? = null, val episodes: Long? = null,
    val evidence: Evidence = Evidence(), val format: String = "", val genres: List<String> = emptyList(), val hasCover: Boolean = false,
    val isSequel: Boolean = false, val language: String? = null, val malId: Long? = null, val mapping: MappingOut? = null, val origin: String? = null,
    val popularity: Long = 0, val prequels: List<Long> = emptyList(), val siteUrl: String? = null, val source: String = "",
    val start: PartialDate = PartialDate(), val status: String = "", val studios: List<String> = emptyList(), val synonyms: List<String> = emptyList(),
    val tags: List<TagRank> = emptyList(), val title: String = "", val titles: Titles = Titles(), val trace: List<TraceLine> = emptyList(),
)

@Serializable
data class CapsOut(
    val categories: List<CategoryOut> = emptyList(), val modes: List<String> = emptyList(),
)

@Serializable
data class CastIn(
    val audio: Long? = null,
)

@Serializable
data class CastLink(
    val expiresAt: Long = 0, val httpUrl: String? = null, val url: String = "",
)

@Serializable
data class CategoryOut(
    val id: Long = 0, val name: String = "", val subs: List<SubCategoryOut> = emptyList(),
)

@Serializable
data class ChanceOut(
    val average: Double = 0.0, val longShot: Boolean = false, val perSearch: Double = 0.0,
)

@Serializable
data class ChannelOut(
    val allowHttp: Boolean = false, val createdAt: Long = 0, val enabled: Boolean = false, val events: List<String> = emptyList(), val id: Long = 0,
    val kind: String = "", val lastError: String? = null, val lastErrorAt: Long? = null, val lastSentAt: Long? = null, val name: String = "",
    val proxyId: Long? = null, val summary: String = "", val updatedAt: Long = 0,
)

@Serializable
data class ClaimCount(
    val agrees: Long = 0, val differs: Long = 0, val downloads: Long = 0, val files: Long = 0, val higher: Long = 0, val key: String = "",
    val lower: Long = 0,
)

@Serializable
data class ClaimOut(
    val arrBlock: String? = null, val arrItemId: Long? = null, val claimedQuality: String = "", val claimedResolution: Long = 0,
    val claimedSource: String = "", val downloadId: String = "", val fileName: String = "", val fileQuality: String = "", val fileResolution: Long = 0,
    val fileSource: String = "", val firstSeenAt: Long = 0, val id: Long = 0, val indexer: String? = null, val instanceId: Long = 0,
    val instanceName: String = "", val itemKind: String = "", val lastSeenAt: Long = 0, val markers: List<String> = emptyList(),
    val parsedQuality: String? = null, val protocol: String? = null, val rejections: List<String> = emptyList(), val releaseGroup: String? = null,
    val releaseTitle: String = "", val seenCount: Long = 0, val verdict: String = "",
)

@Serializable
data class ClaimSummaryOut(
    val days: Long = 0, val files: Long = 0, val groups: List<ClaimCount> = emptyList(), val indexers: List<ClaimCount> = emptyList(),
    val markers: List<ClaimCount> = emptyList(), val pairs: List<ClaimCount> = emptyList(), val parserDisagrees: List<ClaimCount> = emptyList(),
    val total: ClaimCount = ClaimCount(),
)

@Serializable
data class ClauseTrace(
    val clause: String = "", val langs: List<LangTrace> = emptyList(), val mode: String = "", val result: String = "",
)

@Serializable
data class ClientCreated(
    val client: ClientOut = ClientOut(), val key: String = "",
)

@Serializable
data class ClientIn(
    val categories: List<Long> = emptyList(), val enabled: Boolean? = null, val grabsPerDay: Long? = null, val indexerIds: List<Long> = emptyList(),
    val minSeeders: Long? = null, val name: String = "", val queriesPerDay: Long? = null, val requestsPerMinute: Long? = null,
)

@Serializable
data class ClientNote(
    val bytesAhead: Long? = null, val position: Long? = null, val state: String = "",
)

@Serializable
data class ClientOut(
    val categories: List<Long> = emptyList(), val createdAt: Long = 0, val enabled: Boolean = false, val grabsPerDay: Long? = null,
    val grabsToday: Long = 0, val id: Long = 0, val indexerIds: List<Long> = emptyList(), val lastUsedAt: Long? = null, val minSeeders: Long = 0,
    val name: String = "", val path: String = "", val queriesPerDay: Long? = null, val queriesToday: Long = 0, val requestsPerMinute: Long = 0,
    val rotatedAt: Long? = null,
)

@Serializable
data class CollectionPart(
    val film: LookupTitle = LookupTitle(), val hasFile: Boolean = false, val out: Boolean = false, val owned: Boolean = false,
)

@Serializable
data class CollectionPreset(
    val instanceId: Long = 0, val minimumAvailability: String? = null, val monitored: Boolean = false, val qualityProfileId: Long? = null,
    val rootFolder: String? = null, val tags: List<String> = emptyList(),
)

@Serializable
data class CollectionsOut(
    val asked: Long = 0, val collections: List<FilmCollection> = emptyList(), val missing: Long = 0, val nextOffset: Long? = null,
    val problems: List<LookupProblem> = emptyList(), val total: Long = 0,
)

@Serializable
data class ComplianceMark(
    val at: Long = 0, val date: String = "", val kind: String = "", val label: String = "",
)

@Serializable
data class ComplianceOut(
    val days: List<String> = emptyList(), val instances: List<ComplianceSeries> = emptyList(), val marks: List<ComplianceMark> = emptyList(),
    val targets: List<ComplianceSeries> = emptyList(), val total: ComplianceSeries = ComplianceSeries(),
)

@Serializable
data class CompliancePoint(
    val missing: Long = 0, val ok: Long = 0, val violation: Long = 0,
)

@Serializable
data class ComplianceSeries(
    val id: Long? = null, val name: String = "", val points: List<CompliancePoint?> = emptyList(),
)

@Serializable
data class ConnectionTest(
    val allowHttp: Boolean? = null, val apiKey: String? = null, val baseUrl: String = "", val instanceId: Long? = null, val kind: String = "",
)

@Serializable
data class ContinueItem(
    val duration: Long = 0, val libraryId: Long = 0, val name: String = "", val posterVersion: String? = null, val seconds: Long = 0,
)

@Serializable
data class Count(
    val count: Long = 0, val key: String = "",
)

@Serializable
data class CreateApiKey(
    val expiresInDays: Long? = null, val name: String = "", val scope: String? = null,
)

@Serializable
data class CreateUser(
    val password: String = "", val role: String? = null, val username: String = "",
)

@Serializable
data class CreatedApiKey(
    val createdAt: Long = 0, val expiresAt: Long? = null, val id: Long = 0, val key: String = "", val name: String = "", val scope: String = "",
)

@Serializable
data class DecisionOut(
    val instanceId: Long? = null, val plan: JsonElement = JsonNull, val radarrMovieId: Long? = null, val reason: String? = null,
    val ruleId: Long? = null, val sonarrSeriesId: Long? = null, val state: String = "", val updatedAt: Long? = null,
    val warnings: List<String> = emptyList(),
)

@Serializable
data class DelayApply(
    val planHash: String = "",
)

@Serializable
data class DelayOut(
    val action: String = "", val blocked: String? = null, val bypassScore: Long? = null, val changes: List<String> = emptyList(),
    val defaultProfile: Boolean = false, val defaultUncovered: Boolean = false, val inSync: Boolean = false, val lastAppliedAt: Long? = null,
    val lastError: String? = null, val left: List<String> = emptyList(), val managed: Boolean = false, val minutes: Long = 0, val mode: String = "",
    val planHash: String = "", val tags: List<DelayTag> = emptyList(),
)

@Serializable
data class DelayTag(
    val covered: Boolean = false, val label: String = "", val target: String = "", val whyNot: String? = null,
)

@Serializable
data class DetachPart(
    val error: String? = null, val items: List<String> = emptyList(), val part: String = "",
)

@Serializable
data class DetachReport(
    val applied: Boolean = false, val instanceId: Long = 0, val nothing: Boolean = false, val parts: List<DetachPart> = emptyList(),
)

@Serializable
data class DeviceCertificate(
    val sha256: String? = null,
)

@Serializable
data class DiscoveryActionResult(
    val affected: List<Long> = emptyList(), val skipped: List<Long> = emptyList(),
)

@Serializable
data class DiscoveryActions(
    val action: String = "", val ids: List<Long> = emptyList(), val tmdbId: Long? = null, val tvdbId: Long? = null, val tvdbSeason: Long? = null,
)

@Serializable
data class DiscoveryCount(
    val count: Long = 0, val key: String = "",
)

@Serializable
data class DiscoveryPreviewSample(
    val anilistId: Long = 0, val result: String = "", val title: String = "",
)

@Serializable
data class DiscoverySettings(
    val anilistRpm: Long? = null, val discoveryEnabled: Boolean? = null, val fetchInterval: Long? = null, val lookbackDays: Long? = null,
    val mappingListRefresh: Long? = null, val maxAddsPerDay: Long? = null, val maxAddsPerRun: Long? = null, val maxPages: Long? = null,
    val seasonsAhead: Long? = null, val unmappedGiveUpDays: Long? = null,
)

@Serializable
data class DiscoveryStatus(
    val counts: Map<String, Long> = emptyMap(), val enabled: Boolean = false, val lastRun: LastRun? = null, val lists: List<ListStatus> = emptyList(),
    val maxAddsPerDay: Long = 0, val nextRunAt: Long? = null, val running: Boolean = false, val sources: SourcesHealth = SourcesHealth(),
    @SerialName("writes_last_24h") val writesLast24h: Long = 0,
)

@Serializable
data class Disk(
    val freeBytes: Long = 0, val low: Boolean = false, val totalBytes: Long = 0,
)

@Serializable
data class DownloadClientOut(
    val allowHttp: Boolean = false, val baseUrl: String = "", val category: String? = null, val createdAt: Long = 0, val enabled: Boolean = false,
    val id: Long = 0, val kind: String = "", val lastError: String? = null, val lastErrorAt: Long? = null, val lastSentAt: Long? = null,
    val name: String = "", val proxyId: Long? = null, val updatedAt: Long = 0, val username: String? = null,
)

@Serializable
data class DubLanguage(
    val lang: String = "", val name: String = "", val release: String? = null, val seenAt: Long? = null, val state: String = "",
)

@Serializable
data class DubMark(
    val available: Boolean? = null, val lang: String = "", val season: Long? = null,
)

@Serializable
data class DubReport(
    val mode: String = "", val retryAfter: Long = 0, val scopes: List<DubScope> = emptyList(), val searchDays: Long = 0,
)

@Serializable
data class DubScope(
    val languages: List<DubLanguage> = emptyList(), val lastSearchAt: Long? = null, val searchDays: Long = 0, val season: Long = 0,
)

@Serializable
data class EntryProgress(
    val duration: Long = 0, val libraryId: Long = 0, val seconds: Long = 0, val updatedAt: Long = 0, val watched: Boolean = false,
)

@Serializable
data class EpisodeOffsetOut(
    val createdAt: Long = 0, val id: Long = 0, val instanceId: Long = 0, val instanceName: String = "", val nameSeason: Long? = null,
    val season: Long = 0, val seriesArrId: Long = 0, val shift: Long = 0, val title: String? = null,
)

@Serializable
data class EpubBlock(
    val alt: String = "", val depth: Long = 0, val kind: String = "", val marker: String = "", val resource: Long? = null,
    val runs: List<EpubRun> = emptyList(),
)

@Serializable
data class EpubChapter(
    val blocks: List<EpubBlock> = emptyList(), val cut: Boolean = false, val title: String = "",
)

@Serializable
data class EpubChapterRef(
    val index: Long = 0, val title: String = "",
)

@Serializable
data class EpubInfo(
    val authors: List<String> = emptyList(), val chapters: List<EpubChapterRef> = emptyList(), val language: String = "", val title: String = "",
)

@Serializable
data class EpubRun(
    val bold: Boolean = false, val code: Boolean = false, val italic: Boolean = false, val sub: Boolean = false, val sup: Boolean = false,
    val text: String = "",
)

@Serializable
data class ErrorCountOut(
    val code: String = "", val count: Long = 0,
)

@Serializable
data class Evidence(
    val arm: Answer? = null, val fribb: Answer? = null, val kometa: Answer? = null, val manual: Answer? = null, val movie: MovieEvidence? = null,
    val prequel: PrequelAnswer? = null,
)

@Serializable
data class Explanation(
    val edition: String? = null, val file: FileFacts? = null, val group: String? = null, val instanceId: Long = 0, val item: String? = null,
    val languages: List<String>? = null, val languagesUnknown: String? = null, val originalLanguage: String? = null, val profileId: Long? = null,
    val profiles: List<ProfileAnswer> = emptyList(), val quality: String? = null, val qualityUnparsed: String? = null, val recorded: Boolean = false,
    val releaseProfiles: List<ReleaseProfileAnswer> = emptyList(), val releaseType: Long? = null, val revised: Boolean = false,
    val rule: String? = null, val sizeLimit: SizeAnswer? = null, val sizeMaximum: Long? = null, val verdict: String = "", val year: Long? = null,
)

@Serializable
data class ExternalSub(
    val forced: Boolean = false, val lang: String? = null, val path: String = "", val sdh: Boolean = false,
)

@Serializable
data class ExtraFilesFix(
    val expected: Fields = Fields(),
)

@Serializable
data class ExtraFilesOut(
    val applies: Boolean = false, val changedAt: Long? = null, val current: Fields = Fields(), val left: List<String> = emptyList(),
    val ok: Boolean = false, val proposed: Fields? = null,
)

@Serializable
data class FacetCount(
    val count: Long = 0, val value: String = "",
)

@Serializable
data class FacetValue(
    val count: Long = 0, val label: String = "", val value: String = "",
)

@Serializable
data class Facets(
    val blocked: Long = 0, val blockedReasons: Map<String, Long> = emptyMap(), val instance: Map<String, Long> = emptyMap(),
    val kind: Map<String, Long> = emptyMap(), val status: Map<String, Long> = emptyMap(), val subsUnclear: Long = 0, val total: Long = 0,
)

@Serializable
data class FetchStatus(
    val cacheBytes: Long = 0, val cacheCapacityBytes: Long = 0, val cacheHits: Long = 0, val fetched: Long = 0, val inFlight: Long = 0,
    val missing: Long = 0, val retries: Long = 0, val unavailable: Long = 0, val waits: Long = 0,
)

@Serializable
data class Fields(
    val extraFileExtensions: String = "", val importExtraFiles: Boolean = false,
)

@Serializable
data class FileEvidence(
    val audio: List<Track>? = null, val cfScore: Long = 0, val cutoffNotMet: Boolean = false, val embeddedSubs: List<Track>? = null,
    val externalFetchedAt: Long? = null, val externalSubs: List<ExternalSub>? = null, val fileId: Long = 0, val quality: QualityInfo = QualityInfo(),
    val relativePath: String = "", val releaseLangs: List<Track> = emptyList(), val releaseName: String? = null, val revised: Boolean? = null,
    val scored: Boolean? = null, val size: Long = 0,
)

@Serializable
data class FileFacts(
    val cfScore: Long = 0, val cutoffNotMet: Boolean = false, val quality: String = "", val revision: String = "",
)

@Serializable
data class FilmCollection(
    val missing: Long = 0, val owned: Long = 0, val parts: List<CollectionPart> = emptyList(), val presets: List<CollectionPreset> = emptyList(),
    val title: String = "", val tmdbId: Long = 0,
)

@Serializable
data class FilterDay(
    val belowMinFormatScore: Long = 0, val day: Long = 0, val judged: Long = 0, val keptGuard: Long = 0, val keptUnknown: Long = 0,
    val notAnUpgrade: Long = 0, val qualityNotAllowed: Long = 0, val releaseProfile: Long = 0, val removed: Long = 0, val sizeLimit: Long = 0,
)

@Serializable
data class FilterDiagCount(
    val count: Long = 0, val key: String = "",
)

@Serializable
data class FilterDiagFormatReport(
    val conditions: List<FilterDiagCount> = emptyList(), val id: Long = 0, val name: String = "", val only: Long = 0, val unknown: Long = 0,
)

@Serializable
data class FilterDiagProfileReport(
    val id: Long = 0, val name: String? = null, val unsure: Long = 0,
)

@Serializable
data class FilterDiagReport(
    val formats: List<FilterDiagFormatReport> = emptyList(), val languagesUnknown: List<FilterDiagCount> = emptyList(),
    val only: List<FilterDiagCount> = emptyList(), val profiles: List<FilterDiagProfileReport> = emptyList(),
    val qualityNotListed: List<FilterDiagCount> = emptyList(), val qualityUnparsed: List<FilterDiagCount> = emptyList(),
    val recent: List<FilterDiagSample> = emptyList(), val routes: List<FilterDiagCount> = emptyList(),
    val sampleKeys: List<FilterDiagCount> = emptyList(), val samples: Map<String, List<FilterDiagSample>> = emptyMap(),
    val scopes: Map<String, FilterDiagTally> = emptyMap(), val since: Long = 0, val unsure: Long = 0, val upgrade: List<FilterDiagCount> = emptyList(),
)

@Serializable
data class FilterDiagSample(
    val at: Long = 0, val file: FileFacts? = null, val group: String? = null, val indexerId: Long = 0, val item: String? = null,
    val languages: List<String>? = null, val languagesUnknown: String? = null, val profiles: List<FilterDiagSampleProfile> = emptyList(),
    val quality: String? = null, val qualityUnparsed: String? = null, val routes: List<String> = emptyList(), val scope: String = "",
    val size: Long = 0, val title: String = "",
)

@Serializable
data class FilterDiagSampleFormat(
    val id: Long = 0, val name: String = "", val score: Long = 0, val unknown: List<String> = emptyList(),
)

@Serializable
data class FilterDiagSampleProfile(
    val doubts: List<String> = emptyList(), val formats: List<FilterDiagSampleFormat> = emptyList(), val id: Long = 0, val minFormatScore: Long = 0,
    val name: String = "", val rule: String? = null, val scoreHigh: Long = 0, val scoreLow: Long = 0,
)

@Serializable
data class FilterDiagTally(
    val belowMinFormatScore: Long = 0, val judged: Long = 0, val keptGuard: Long = 0, val keptSure: Long = 0, val keptUnsure: Long = 0,
    val notAnUpgrade: Long = 0, val qualityNotAllowed: Long = 0, val releaseProfile: Long = 0, val removed: Long = 0, val sizeLimit: Long = 0,
)

@Serializable
data class FilterEngine(
    val broken: List<String> = emptyList(), val formats: Long = 0, val profiles: Long = 0, val profilesInUse: Long = 0, val runawayPatterns: Long = 0,
    val unsupported: List<Unsupported> = emptyList(),
)

@Serializable
data class FilterReport(
    val days: List<FilterDay> = emptyList(), val engine: FilterEngine? = null, val instanceId: Long = 0, val mode: String = "",
    val recent: List<Removal> = emptyList(), val today: Long = 0, val upgrades: Boolean = false,
)

@Serializable
data class FilterRules(
    val formats: List<JsonElement> = emptyList(), val inUse: List<Long> = emptyList(), val instanceId: Long = 0, val limits: JsonElement = JsonNull,
    val profiles: List<JsonElement> = emptyList(),
)

@Serializable
data class FindingCounts(
    val audio: Long = 0, val blocked: Long = 0, val excluded: Long = 0, val ignored: Long = 0, val missing: Long = 0, val ok: Long = 0,
    val quality: Long = 0, val subtitle: Long = 0, val total: Long = 0, val unknown: Long = 0, val violation: Long = 0,
)

@Serializable
data class ForecastCheck(
    val days: Long = 0, val fromOpen: Long = 0, val jumps: Long = 0, val measuredPerDay: Double = 0.0, val predictedPerDay: Double? = null,
    val toOpen: Long = 0, val verdict: String = "",
)

@Serializable
data class ForecastEstimate(
    val clearDays: Double? = null, val fixesPerDay: Double? = null, val itemsPerDay: Double = 0.0, val limitedBy: String = "",
    val roundDays: Double? = null, val searchesPerDay: Double = 0.0, val trend: String = "",
)

@Serializable
data class ForecastHeld(
    val batchOff: Long = 0, val blocked: Long = 0, val givenUp: Long = 0, val ignored: Long = 0, val inProgress: Long = 0, val looping: Long = 0,
    val noRelease: Long = 0, val notHunted: Long = 0,
)

@Serializable
data class ForecastOut(
    val instances: List<InstanceForecast> = emptyList(), val targets: List<TargetBudget> = emptyList(), val windowDays: Long = 0,
)

@Serializable
data class ForecastScenario(
    val estimate: ForecastEstimate = ForecastEstimate(), val from: Long = 0, val setting: String = "", val to: Long = 0,
)

@Serializable
data class FormatAnswer(
    val id: Long = 0, val matched: String = "", val name: String = "", val score: Long = 0, val unknown: List<String> = emptyList(),
)

@Serializable
data class FormatChange(
    val action: String = "", val name: String = "",
)

@Serializable
data class FormatCounts(
    val audioCodec: List<FacetCount> = emptyList(), val container: List<FacetCount> = emptyList(), val files: Long = 0,
    val hdr: List<FacetCount> = emptyList(), val instanceId: Long? = null, val instanceName: String? = null,
    val resolution: List<FacetCount> = emptyList(), val videoCodec: List<FacetCount> = emptyList(),
)

@Serializable
data class FormatRow(
    val cutoffAfter: Long = 0, val cutoffBefore: Long = 0, val fixableAfter: Boolean = false, val items: Long = 0, val language: String = "",
    val languageAfter: String? = null, val languageBefore: String? = null, val languageName: String = "", val profileId: Long = 0,
    val profileName: String = "", val scoreAfter: Long = 0, val scoreBefore: Long = 0, val scoredBy: String? = null,
    val upgradeAllowedAfter: Boolean = false, val upgradeAllowedBefore: Boolean = false,
)

@Serializable
data class FormatsApply(
    val planHash: String = "",
)

@Serializable
data class FormatsOut(
    val formats: List<FormatChange> = emptyList(), val inSync: Boolean = false, val lastAppliedAt: Long? = null, val lastError: String? = null,
    val left: List<String> = emptyList(), val managed: Boolean = false, val mode: String = "", val planHash: String = "",
    val profiles: List<ProfileChange> = emptyList(), val rows: List<FormatRow> = emptyList(), val score: Long = 0,
    val skipped: List<String> = emptyList(), val unmanaged: List<String> = emptyList(),
)

@Serializable
data class GrabCheckOut(
    val checked: Long = 0, val incomplete: Long = 0, val unchecked: Long = 0,
)

@Serializable
data class GroupBlockList(
    val items: List<GroupBlockOut> = emptyList(), val total: Long = 0,
)

@Serializable
data class GroupBlockOut(
    val arrId: Long = 0, val createdAt: Long = 0, val expiresAt: Long = 0, val id: Long = 0, val imports: Long = 0, val kind: String = "",
    val releaseGroup: String = "", val title: String? = null,
)

@Serializable
data class GroupHunt(
    val dryRun: Boolean? = null, val instanceId: Long = 0, val season: Long? = null, val seriesArrId: Long = 0,
)

@Serializable
data class Guide(
    val backupConnections: Long = 0, val mbpsPerConnection: Double = 0.0, val providers: List<GuideProvider> = emptyList(),
    val tiers: List<GuideTier> = emptyList(), val totalConnections: Long = 0, val warning: String = "",
)

@Serializable
data class GuideProvider(
    val id: Long = 0, val maxConnections: Long = 0, val name: String = "", val priority: Long = 0,
)

@Serializable
data class GuideTier(
    val connectionsMax: Long = 0, val connectionsMin: Long = 0, val mbitMax: Long = 0, val mbitMin: Long = 0, val name: String = "",
    val streams: Long = 0,
)

@Serializable
data class Health(
    val status: String = "",
)

@Serializable
data class HealthCheck(
    val affects: String = "", val message: String = "", val source: String = "", val type: String = "", val wikiUrl: String? = null,
)

@Serializable
data class HealthOut(
    val fetchedAt: Long? = null, val gate: Boolean = false, val gateReason: String? = null, val items: List<HealthCheck> = emptyList(),
    val lastError: String? = null,
)

@Serializable
data class HealthSummary(
    val errors: Long = 0, val first: String? = null, val gate: Boolean = false, val gateReason: String? = null, val warnings: Long = 0,
)

@Serializable
data class HeldLibrary(
    val lostFiles: Long? = null, val returned: Long = 0, val stored: Long = 0,
)

@Serializable
data class HistoryDay(
    val checked: Long = 0, val date: String = "", val failedHunts: Long = 0, val findings: FindingCounts? = null, val fixed: Long = 0,
    val hunts: Long = 0, val imports: Long = 0, val removals: Long = 0, val searches: Long = 0, val upgrades: Long = 0,
)

@Serializable
data class HistoryOut(
    val days: List<HistoryDay> = emptyList(), val granularity: String = "",
)

@Serializable
data class HuntInfo(
    val attempts: Long = 0, val chance: ChanceOut? = null, val cooldownUntil: Long? = null, val emptySearches: Long = 0,
    val ignoreReason: String? = null, val ignoredUntil: Long? = null, val lastSearchedAt: Long? = null, val nextWaitSecs: Long = 0,
    val note: String? = null, val state: String = "",
)

@Serializable
data class HuntItem(
    val episode: Long? = null, val id: Long = 0, val season: Long? = null, val title: String = "",
)

@Serializable
data class HuntOut(
    val command: String = "", val createdAt: Long = 0, val dispatchedAt: Long? = null, val finishedAt: Long? = null, val id: Long = 0,
    val instanceId: Long = 0, val instanceName: String = "", val itemCount: Long = 0, val items: List<HuntItem> = emptyList(),
    val outcome: HuntOutcome = HuntOutcome(), val removed: Long = 0, val searchUnits: Long = 0, val season: Long? = null, val state: String = "",
    val trigger: String = "",
)

@Serializable
data class HuntOutcome(
    val error: String? = null, val grabbed: Long? = null, val imported: Long? = null, val items: Long? = null, val stillViolating: Long? = null,
)

@Serializable
data class HuntOverrides(
    val huntAudio: Boolean? = null, val huntMissing: Boolean? = null, val huntQuality: Boolean? = null, val subtitleFix: String? = null,
)

@Serializable
data class HuntStatus(
    val consecutiveFailures: Long = 0, val dailyCap: Long = 0, val dailyUpgradeCap: Long = 0, val hourlyCap: Long = 0, val lastCycleAt: Long? = null,
    val lastCycleError: String? = null, val outstanding: HuntOut? = null, val queueBytes: Long? = null, val queueCheckedAt: Long? = null,
    val queueTotal: Long? = null, val scheduleChangesAt: Long? = null, val scheduleOpen: Boolean = false, val unitsLastDay: Long = 0,
    val unitsLastHour: Long = 0, val upgradesDownloading: Long = 0, val upgradesLastDay: Long = 0,
)

@Serializable
data class IdName(
    val id: Long = 0, val name: String = "",
)

@Serializable
data class ImageRelease(
    val indexer: Long = 0, val token: String = "",
)

@Serializable
data class ImageStateIn(
    val keys: List<String> = emptyList(),
)

@Serializable
data class ImagesOut(
    val releases: List<ReleaseImages> = emptyList(),
)

@Serializable
data class ImportOut(
    val imported: Boolean = false, val targets: List<ImportedTarget> = emptyList(),
)

@Serializable
data class ImportedTarget(
    val error: String? = null, val id: Long? = null, val name: String = "", val savedAs: String? = null,
)

@Serializable
data class IncExc(
    val excludeAny: List<String> = emptyList(), val includeAny: List<String> = emptyList(),
)

@Serializable
data class IndexerBulk(
    val action: String = "", val edit: BulkEdit? = null, val ids: List<Long> = emptyList(),
)

@Serializable
data class IndexerBulkResult(
    val changed: List<Long> = emptyList(), val linksAdded: Long = 0,
)

@Serializable
data class IndexerIn(
    val accountEndsOn: String? = null, val allowHttp: Boolean? = null, val apiKey: String? = null, val apiPath: String? = null,
    val baseUrl: String = "", val cacheMaxAgeMinutes: Long? = null, val enabled: Boolean? = null, val grabsPerDay: Long? = null,
    val grabsUnit: String? = null, val identifyAsSonarr: Boolean? = null, val ignoresIds: Boolean? = null, val linkAll: Boolean? = null,
    val maxConcurrent: Long? = null, val minIntervalMs: Long? = null, val multiLanguages: List<String>? = null, val name: String = "",
    val priority: Long? = null, val protocol: String = "", val proxyId: Long? = null, val queriesPerDay: Long? = null, val queriesUnit: String? = null,
    val rssPrefetchMinutes: Long? = null, val timeoutS: Long? = null, val useReportedLimits: Boolean? = null,
)

@Serializable
data class IndexerLimitOut(
    val configured: Long? = null, val estimate: Long? = null, val high: Long? = null, val hits: Long = 0, val lastHitAt: Long? = null,
    val low: Long? = null, @SerialName("peak_24h") val peak24h: Long = 0,
)

@Serializable
data class IndexerLimitsOut(
    val downloads: IndexerLimitOut = IndexerLimitOut(), val searches: IndexerLimitOut = IndexerLimitOut(),
)

@Serializable
data class IndexerOut(
    val accountEndsOn: String? = null, val allowHttp: Boolean = false, val apiKeySet: Boolean = false, val apiPath: String = "",
    val backoffUntil: Long? = null, val baseUrl: String = "", val cacheMaxAgeMinutes: Long? = null, val caps: CapsOut? = null,
    val capsFetchedAt: Long? = null, val createdAt: Long = 0, val enabled: Boolean = false, val failures: Long = 0, val grabsPerDay: Long? = null,
    val grabsToday: Long = 0, val grabsUnit: String = "", val grabsUsed: Long = 0, val id: Long = 0, val identifyAsSonarr: Boolean = false,
    val ignoresIds: Boolean = false, val lastError: String? = null, val lastOkAt: Long? = null, val learnedAt: Long? = null,
    val learnedQueriesPerDay: Long? = null, val limited: String? = null, val links: List<LinkOut> = emptyList(), val maxConcurrent: Long = 0,
    val minIntervalMs: Long = 0, val multiLanguages: List<String> = emptyList(), val name: String = "", val priority: Long = 0,
    val protocol: String = "", val proxyId: Long? = null, val queriesPerDay: Long? = null, val queriesToday: Long = 0, val queriesUnit: String = "",
    val queriesUsed: Long = 0, val reported: ReportedOut = ReportedOut(), val rssFeeds: Long = 0, val rssPrefetchMinutes: Long? = null,
    val state: String = "", val timeoutS: Long = 0, val updatedAt: Long = 0, val useReportedLimits: Boolean = false,
)

@Serializable
data class IndexerOutcome(
    val failed: Long = 0, val fixRate: Double? = null, val fixed: Long = 0, val grabs: Long = 0, val indexer: String = "", val noFix: Long = 0,
    val pending: Long = 0, val stalled: Long = 0, val unverified: Long = 0,
)

@Serializable
data class IndexerOverlapOut(
    val elsewhere: Long = 0, val enabled: Boolean = false, val fixed: Long = 0, val fixedOnlyHere: Long = 0, val grabs: Long = 0, val id: Long = 0,
    val name: String = "", val onlyHere: Long = 0, val unknown: Long = 0, val with: List<OverlapWithOut> = emptyList(),
)

@Serializable
data class IndexerProgress(
    val error: String? = null, val id: Long = 0, val more: Boolean = false, val ms: Long = 0, val name: String = "", val origin: String? = null,
    val pages: Long = 0, val protocol: String = "", val releases: Long = 0, val reportedTotal: Long? = null, val state: String = "",
)

@Serializable
data class IndexerStatsOut(
    val answers: Long = 0, val byKind: List<KindStatsOut> = emptyList(), val cacheHits: Long = 0, val days: List<StatsDayOut> = emptyList(),
    val emptyAnswers: Long = 0, val enabled: Boolean = false, val errors: List<ErrorCountOut> = emptyList(),
    val grabCheck: GrabCheckOut = GrabCheckOut(), val grabs: Long = 0, val grabsElsewhere: Long = 0, val id: Long = 0, val lastError: String? = null,
    val lastOkAt: Long? = null, val latency: LatencyOut = LatencyOut(), val limits: IndexerLimitsOut = IndexerLimitsOut(), val name: String = "",
    val protocol: String = "", val queries: Long = 0, val results: Long = 0, val searchesFailed: Long = 0, val searchesOk: Long = 0,
    val staleServed: Long = 0, val state: String = "",
)

@Serializable
data class IndexerTest(
    val allowHttp: Boolean? = null, val apiKey: String? = null, val apiPath: String? = null, val baseUrl: String = "",
    val identifyAsSonarr: Boolean? = null, val indexerId: Long? = null, val proxyId: Long? = null, val timeoutS: Long? = null,
)

@Serializable
data class IndexerTestResult(
    val caps: CapsOut? = null, val code: String? = null, val message: String? = null, val ok: Boolean = false,
)

@Serializable
data class InstanceCreate(
    val allowHttp: Boolean? = null, val apiKey: String = "", val baseUrl: String = "", val enabled: Boolean? = null, val kind: String = "",
    val name: String = "", val settings: JsonElement = JsonNull,
)

@Serializable
data class InstanceFacet(
    val count: Long = 0, val id: Long = 0, val kind: String = "", val name: String = "",
)

@Serializable
data class InstanceForecast(
    val check: ForecastCheck? = null, val cooldownMaxSecs: Long? = null, val cooldownSecs: Long = 0, val cooling: Long = 0,
    val estimate: ForecastEstimate = ForecastEstimate(), val held: ForecastHeld = ForecastHeld(), val instanceId: Long = 0,
    val itemsPerSearch: Double = 0.0, val missing: Long = 0, val name: String = "", val neverSearched: Long = 0, val newPerDay: Double = 0.0,
    val open: Long = 0, val otherFixesPerDay: Double = 0.0, val peakPerDay: Long = 0, val recentPerDay: Double = 0.0,
    val scenarios: List<ForecastScenario> = emptyList(), val searchesPerFix: Double? = null, val waiting: Long = 0,
)

@Serializable
data class InstancePatch(
    val allowHttp: Boolean? = null, val apiKey: String? = null, val baseUrl: String? = null, val enabled: Boolean? = null, val name: String? = null,
    val settings: JsonElement = JsonNull,
)

@Serializable
data class InstanceSettings(
    val allowReleasePush: Boolean? = null, val batchMissing: Long? = null, val batchUpgrade: Long? = null, val bazarrBatch: Long? = null,
    val bazarrDailyCap: Long? = null, val bazarrWait: Long? = null, val checkGrabAudio: Boolean? = null, val clientGate: Boolean? = null,
    val cooldownGrowth: Boolean? = null, val cooldownMax: Long? = null, val cycleInterval: Long? = null, val dailySearchCap: Long? = null,
    val dailyUpgradeCap: Long? = null, val delayDefaultProfile: Boolean? = null, val delayMinutes: Long? = null, val delayMode: String? = null,
    val downloadClientGate: Boolean? = null, val dubChecksPerDay: Long? = null, val dubMode: String? = null, val dubRetryAfter: Long? = null,
    val dubSearchDays: Long? = null, val exhaustedRetryAfter: Long? = null, val filterMode: String? = null, val filterRssItems: String? = null,
    val filterUpgrades: Boolean? = null, val formatsAllowUpgrades: Boolean? = null, val formatsMode: String? = null,
    val formatsProfileLanguageAny: Boolean? = null, val formatsRaiseCutoff: Boolean? = null, val formatsScore: Long? = null,
    val fullSyncInterval: Long? = null, val healthGate: Boolean? = null, val hourlySearchCap: Long? = null, val httpConcurrency: Long? = null,
    val huntAudio: Boolean? = null, val huntByChance: Boolean? = null, val huntMissing: Boolean? = null, val huntQuality: Boolean? = null,
    val huntingEnabled: Boolean? = null, val importGate: Boolean? = null, val importTimeout: Long? = null, val itemCooldown: Long? = null,
    val longShotShare: Long? = null, val loopBlockDays: Long? = null, val loopBlockGroup: Boolean? = null, val loopImports: Long? = null,
    val loopRetryAfter: Long? = null, val maxAttempts: Long? = null, val maxQueue: Long? = null, val maxQueueGb: Long? = null,
    val monitoredOnly: Boolean? = null, val order: String? = null, val queueActionsPerScan: Long? = null, val queueBlockedAfter: Long? = null,
    val queueBlocklist: Boolean? = null, val queueDailyActions: Long? = null, val queueImport: Boolean? = null, val queueMode: String? = null,
    val queueModeFailed: String? = null, val queueModeImport: String? = null, val queueModeNoProgress: String? = null,
    val queueModeNotUpgrade: String? = null, val queueModePendingNotUpgrade: String? = null, val queueModeStalled: String? = null,
    val queueModeUnimportable: String? = null, val queueNoProgressAfter: Long? = null, val queueNoProgressRemoveAfter: Long? = null,
    val queueNotUpgradeTrustArr: Boolean? = null, val queuePrecheckDownloads: Boolean? = null, val queueRemoveFailed: Boolean? = null,
    val queueRemoveFromClient: Boolean? = null, val queueRemoveNoProgress: Boolean? = null, val queueRemoveNotUpgrade: Boolean? = null,
    val queueRemoveStalled: Boolean? = null, val queueRemoveUnimportable: Boolean? = null, val queueStalledAfter: Long? = null,
    val rearmOnConfigChange: Boolean? = null, val refuseNoUpgradeGrabs: Boolean? = null, val releaseCheckValidFor: Long? = null,
    val seasonPackThreshold: Double? = null, val seriesStragglersFirst: Boolean? = null, val skipUnreleased: Boolean? = null,
    val subtitleFix: String? = null, val titlesEnabled: Boolean? = null, val titlesExpand: Boolean? = null, val titlesImdb: Boolean? = null,
    val titlesLanguages: List<String> = emptyList(), val titlesMaxExtraQueries: Long? = null, val titlesRewrite: String? = null,
    val titlesWikidata: Boolean? = null, val useReleaseChecks: Boolean? = null, val windowDays: Long? = null, val windowEnd: Long? = null,
    val windowMode: String? = null, val windowStart: Long? = null, val windowTimeZone: String? = null, val windowUtcOffset: Long? = null,
)

@Serializable
data class Integrity(
    val messages: List<String> = emptyList(), val ok: Boolean = false, val ranAt: Long = 0, val tookMs: Long = 0,
)

@Serializable
data class Inventory(
    val blocked: Long = 0, val items: List<InventoryItem> = emptyList(), val portable: Long = 0,
)

@Serializable
data class InventoryIn(
    val allowHttp: Boolean? = null, val apiKey: String = "", val url: String = "",
)

@Serializable
data class InventoryItem(
    val alreadyAdded: Boolean = false, val apiPath: String? = null, val baseUrl: String? = null, val enabled: Boolean = false,
    val implementation: String = "", val name: String = "", val portable: Boolean = false, val protocol: String = "", val reason: String? = null,
)

@Serializable
data class ItemActions(
    val action: String = "", val itemIds: List<Long> = emptyList(), val reason: String? = null, val until: Long? = null,
)

@Serializable
data class ItemDetail(
    val addedAt: Long? = null, val airDate: Long? = null, val audioLanguage: AudioLanguageState = AudioLanguageState(), val file: FileEvidence? = null,
    val fix: String? = null, val hunt: HuntInfo = HuntInfo(), val item: ItemSummary = ItemSummary(),
    val originalLanguage: LanguageInfo = LanguageInfo(), val originalOverride: String? = null,
    val releaseCheck: ReleaseCheckState = ReleaseCheckState(), val seriesIgnore: SeriesIgnoreOut? = null, val tags: List<String> = emptyList(),
    val target: TargetRef? = null, val trace: Trace = Trace(), val upgradeLoop: UpgradeLoop? = null, val waiver: WaiverOut? = null,
    val warnings: List<String> = emptyList(),
)

@Serializable
data class ItemPage(
    val items: List<ItemSummary> = emptyList(), val nextCursor: String? = null,
)

@Serializable
data class ItemSummary(
    val attempts: Long = 0, val audio: List<String> = emptyList(), val blockedReason: String? = null, val cfScore: Long? = null,
    val episode: Long? = null, val episodeTitle: String? = null, val hasPoster: Boolean = false, val huntState: String = "", val id: Long = 0,
    val ignoredUntil: Long? = null, val inferred: Boolean = false, val instanceId: Long = 0, val instanceName: String = "",
    val kinds: List<String> = emptyList(), val lastSearchedAt: Long? = null, val media: String = "", val monitored: Boolean = false,
    val quality: String? = null, val releaseCheck: RowCheck? = null, val season: Long? = null, val seriesArrId: Long? = null, val status: String = "",
    val subsEmbedded: List<String> = emptyList(), val subsExternal: List<String> = emptyList(), val title: String = "",
    val waived: List<String> = emptyList(), val year: Long? = null,
)

@Serializable
data class JobOut(
    val canRun: Boolean = false, val id: String = "", val lastError: String? = null, val lastOk: Boolean? = null, val lastRunAt: Long? = null,
    val nextRunAt: Long? = null, val running: Boolean = false, val subject: String? = null, val title: String = "",
)

@Serializable
data class KeptNzb(
    val files: Long = 0, val images: List<ReleaseImage> = emptyList(), val indexer: String = "", val indexerId: Long = 0, val keptAt: Long = 0,
    val key: String = "", val libraryId: Long? = null, val name: String = "", val nzbBytes: Long = 0, val postedBytes: Long = 0,
)

@Serializable
data class KindStatsOut(
    val failed: Long = 0, val kind: String = "", val latency: LatencyOut = LatencyOut(), val ok: Long = 0,
)

@Serializable
data class KindTime(
    val count: Long = 0, val kind: String = "", val medianSecs: Long = 0,
)

@Serializable
data class LangTrace(
    val result: String = "", val via: String? = null, val want: String = "",
)

@Serializable
data class LanguageInfo(
    val code: String? = null, val name: String? = null, val raw: String? = null,
)

@Serializable
data class LastRun(
    val finishedAt: Long? = null, val outcome: String? = null, val report: RunReport? = null, val startedAt: Long = 0,
)

@Serializable
data class LastSync(
    val at: Long? = null, val error: String? = null, val ok: Boolean? = null, val report: SyncReport? = null,
)

@Serializable
data class LatencyOut(
    val avgMs: Long? = null, val maxMs: Long? = null, val p50Ms: Long? = null, val p95Ms: Long? = null,
)

@Serializable
data class LibraryEntry(
    val addedAt: Long? = null, val arrId: Long = 0, val fileCount: Long = 0, val genres: List<String> = emptyList(), val id: Long = 0,
    val images: Map<String, String> = emptyMap(), val instanceId: Long = 0, val instanceName: String = "", val media: String = "",
    val monitored: Boolean = false, val qualityProfileId: Long? = null, val rating: Double? = null, val releasedAt: Long? = null,
    val sizeOnDisk: Long = 0, val status: String? = null, val title: String = "", val wantedCount: Long = 0, val year: Long? = null,
)

@Serializable
data class LibraryFacets(
    val genres: List<FacetCount> = emptyList(), val instances: List<InstanceFacet> = emptyList(), val missing: Long = 0, val monitored: Long = 0,
    val movies: Long = 0, val profiles: List<ProfileFacet> = emptyList(), val series: Long = 0, val statuses: List<FacetCount> = emptyList(),
    val total: Long = 0,
)

@Serializable
data class LibraryFormats(
    val instances: List<FormatCounts> = emptyList(), val total: FormatCounts = FormatCounts(),
)

@Serializable
data class LibraryPage(
    val items: List<LibraryEntry> = emptyList(), val offset: Long = 0, val total: Long = 0,
)

@Serializable
data class LinkIn(
    val categories: List<Long> = emptyList(), val enableAuto: Boolean? = null, val enableInteractive: Boolean? = null, val enableRss: Boolean? = null,
    val enabled: Boolean? = null, val minSeeders: Long? = null, val priority: Long? = null, val tags: List<String> = emptyList(),
    val titlesExpand: Boolean? = null,
)

@Serializable
data class LinkOut(
    val arrIndexerId: Long? = null, val categories: List<Long> = emptyList(), val enableAuto: Boolean = false, val enableInteractive: Boolean = false,
    val enableRss: Boolean = false, val enabled: Boolean = false, val indexerId: Long = 0, val instanceId: Long = 0, val lastSyncError: String? = null,
    val lastSyncedAt: Long? = null, val minSeeders: Long = 0, val priority: Long? = null, val proxyPath: String = "",
    val tags: List<String> = emptyList(), val titlesExpand: Boolean = false,
)

@Serializable
data class ListStatus(
    val changedAt: Long = 0, val entries: Long = 0, val fetchedAt: Long = 0, val loaded: Boolean = false, val name: String = "",
    val stale: Boolean = false,
)

@Serializable
data class ListedMoment(
    val atMs: Long = 0, val createdAt: Long = 0, val id: Long = 0, val libraryId: Long = 0, val name: String = "", val note: String = "",
    val posterVersion: String? = null, val video: String? = null,
)

@Serializable
data class LoadImagesIn(
    val releases: List<ImageRelease> = emptyList(),
)

@Serializable
data class LogEntry(
    val fields: JsonElement = JsonNull, val level: String = "", val message: String = "", val seq: Long = 0, val target: String = "", val ts: Long = 0,
)

@Serializable
data class LogLevel(
    val changed: Boolean = false, val default: String = "", val filter: String = "",
)

@Serializable
data class LookupInstance(
    val arrId: Long? = null, val instanceId: Long = 0, val libraryId: Long? = null, val name: String = "",
)

@Serializable
data class LookupProblem(
    val code: String = "", val instanceId: Long = 0, val name: String = "",
)

@Serializable
data class LookupSearchIn(
    val arrId: Long = 0, val instanceId: Long = 0,
)

@Serializable
data class LookupTitle(
    val genres: List<String> = emptyList(), val imdbId: String? = null, val instances: List<LookupInstance> = emptyList(), val kind: String = "",
    val overview: String? = null, val poster: String? = null, val rating: Double? = null, val runtime: Long? = null, val seasons: Long? = null,
    val status: String? = null, val studio: String? = null, val title: String = "", val tmdbId: Long? = null, val tvdbId: Long? = null,
    val year: Long? = null,
)

@Serializable
data class LoopImport(
    val audio: List<String>? = null, val grabbedAt: Long = 0, val importedAt: Long = 0, val indexer: String = "",
    val kinds: List<String> = emptyList(), val release: String? = null, val releaseGroup: String? = null,
)

@Serializable
data class MappingOut(
    val confidence: String = "", val season: Long? = null, val tmdbId: Long? = null, val tvdbId: Long? = null, val via: String = "",
)

@Serializable
data class Match(
    val countries: List<String> = emptyList(), val formats: List<String> = emptyList(), val genres: IncExc? = null,
    val languages: List<String> = emptyList(), val minEpisodes: Long? = null, val minPopularity: Long? = null, val sequels: String? = null,
    val sources: IncExc? = null, val tags: TagFilter? = null, val titleExclude: List<String> = emptyList(),
)

@Serializable
data class MatchIn(
    val instanceId: Long = 0, val mediaId: Long? = null, val releaseTitle: String = "",
)

@Serializable
data class MatchOut(
    val itemTitle: String? = null, val key: String? = null, val mediaId: Long? = null, val reason: String? = null, val renamed: String? = null,
    val result: String = "", val rewrite: String = "",
)

@Serializable
data class Me(
    val kind: String = "", val name: String = "", val role: String = "",
)

@Serializable
data class MediaServerOut(
    val allowHttp: Boolean = false, val createdAt: Long = 0, val enabled: Boolean = false, val id: Long = 0, val kind: String = "",
    val lastError: String? = null, val lastErrorAt: Long? = null, val lastOkAt: Long? = null, val name: String = "", val notFound: Long = 0,
    val refreshed: Long = 0, val summary: String = "", val updatedAt: Long = 0,
)

@Serializable
data class MediaServerTest(
    val code: String? = null, val message: String = "", val ok: Boolean = false,
)

@Serializable
data class Moment(
    val atMs: Long = 0, val id: Long = 0, val note: String = "",
)

@Serializable
data class MomentIn(
    val atMs: Long = 0, val note: String? = null,
)

@Serializable
data class MomentNote(
    val note: String = "",
)

@Serializable
data class MomentPlace(
    val atMs: Long = 0, val libraryId: Long = 0, val onlyVideo: Boolean = false, val resumeKey: String = "",
)

@Serializable
data class MovieEvidence(
    val arm: Long? = null, val fribb: Long? = null, val manual: Long? = null,
)

@Serializable
data class MovieSuggestion(
    val inLibrary: Boolean = false, val title: String = "", val tmdbId: Long = 0, val year: Long? = null,
)

@Serializable
data class NeededSecret(
    val kind: String = "", val name: String = "",
)

@Serializable
data class NotifyTestResult(
    val code: String? = null, val message: String = "", val ok: Boolean = false,
)

@Serializable
data class NzbDeleteMany(
    val entries: List<Long> = emptyList(), val folders: List<Long> = emptyList(),
)

@Serializable
data class NzbEntry(
    val ageDays: Long? = null, val availability: String? = null, val beyondRetention: Boolean = false, val checkedArticles: Long = 0,
    val checkedAt: Long? = null, val files: Long = 0, val folderId: Long = 0, val id: Long = 0, val indexer: String? = null,
    val lastPlayedAt: Long? = null, val missingArticles: Long = 0, val name: String = "", val nzbBytes: Long = 0, val offline: OfflineCopy? = null,
    val postedAt: Long? = null, val postedBytes: Long = 0, val posterVersion: String? = null, val savedAt: Long = 0,
)

@Serializable
data class NzbFolder(
    val icon: String? = null, val id: Long = 0, val imageVersion: String? = null, val isDefault: Boolean = false, val name: String = "",
    val parentId: Long? = null,
)

@Serializable
data class NzbFolderCreate(
    val name: String = "", val parentId: Long? = null,
)

@Serializable
data class NzbFolderIcon(
    val icon: String = "",
)

@Serializable
data class NzbImageUpload(
    val data: String = "",
)

@Serializable
data class NzbRename(
    val name: String = "",
)

@Serializable
data class NzbSuggestApply(
    val folders: Boolean = false, val ids: List<Long> = emptyList(), val movieFolders: String? = null, val posters: Boolean = false,
    val rename: Boolean = false,
)

@Serializable
data class NzbSuggestPreview(
    val items: List<NzbSuggestion> = emptyList(), val newFolders: Long = 0, val recognised: Long = 0,
)

@Serializable
data class NzbSuggestRequest(
    val ids: List<Long>? = null, val movieFolders: String? = null,
)

@Serializable
data class NzbSuggestResult(
    val foldersCreated: Long = 0, val moved: Long = 0, val posters: Long = 0, val renamed: Long = 0, val skipped: Long = 0,
)

@Serializable
data class NzbSuggestion(
    val folderId: Long? = null, val folderName: String? = null, val id: Long = 0, val kind: String = "", val name: String = "",
    val posterTitleId: Long? = null, val suggestedName: String? = null,
)

@Serializable
data class OfflineCopy(
    val bytes: Long = 0, val done: Long = 0, val error: String? = null, val missing: Long = 0, val state: String = "", val total: Long = 0,
)

@Serializable
data class OriginalLanguageIn(
    val language: String? = null,
)

@Serializable
data class OutcomeSummary(
    val fixed: Long = 0, val fixedByHunt: Long = 0, val fixedByQueue: Long = 0, val fixedBySubtitle: Long = 0, val fixedElsewhere: Long = 0,
    val openNow: Long = 0, val opened: Long = 0, val reassessed: Long = 0, val searches: Long = 0, val searchesPerHuntFix: Double? = null,
)

@Serializable
data class OutcomesOut(
    val days: Long = 0, val indexers: List<IndexerOutcome> = emptyList(), val recordedSince: Long? = null,
    val summary: OutcomeSummary = OutcomeSummary(), val targets: List<TargetOutcome> = emptyList(), val timeToFix: TimeToFix = TimeToFix(),
)

@Serializable
data class OverlapOut(
    val days: Long = 0, val indexers: List<IndexerOverlapOut> = emptyList(), val since: Long? = null,
)

@Serializable
data class OverlapWithOut(
    val grabs: Long = 0, val indexerId: Long = 0, val name: String? = null,
)

@Serializable
data class ParsedRelease(
    val audio: String? = null, val codec: String? = null, val episode: Long? = null, val flags: List<String> = emptyList(), val group: String? = null,
    val hdr: String? = null, val languages: List<String> = emptyList(), val resolution: Long? = null, val season: Long? = null,
    val seasonPack: Boolean = false, val source: String? = null, val year: Long? = null,
)

@Serializable
data class Part(
    val bytes: Long = 0, val countedBytes: Long? = null, val id: String = "", val label: String = "", val limit: String = "",
    val limitBytes: Long? = null, val limitRows: Long? = null, val place: String = "", val rows: Long? = null, val what: String = "",
    val whenFull: String = "",
)

@Serializable
data class PartialDate(
    val day: Long? = null, val month: Long? = null, val year: Long? = null,
)

@Serializable
data class PasskeyOut(
    val algorithm: String = "", val backedUp: Boolean = false, val createdAt: Long = 0, val id: Long = 0, val lastUsedAt: Long? = null,
    val name: String = "", val rpId: String = "",
)

@Serializable
data class PasskeyRename(
    val name: String = "",
)

@Serializable
data class PasswordChange(
    val currentPassword: String = "", val newPassword: String = "",
)

@Serializable
data class PictureCue(
    val endMs: Long? = null, val frameHeight: Long = 0, val frameWidth: Long = 0, val pictures: List<PicturePlace> = emptyList(),
    val startMs: Long = 0,
)

@Serializable
data class PicturePlace(
    val height: Long = 0, val src: String = "", val width: Long = 0, val x: Long = 0, val y: Long = 0,
)

@Serializable
data class PictureSegmentOut(
    val complete: Boolean = false, val cues: List<PictureCue> = emptyList(), val fromMs: Long = 0, val toMs: Long = 0,
)

@Serializable
data class PlannedAction(
    val action: String = "", val arrId: Long? = null, val entry: String = "", val indexerIds: List<Long> = emptyList(), val name: String = "",
)

@Serializable
data class Position(
    val duration: Long = 0, val seconds: Long = 0, val updatedAt: Long = 0, val watched: Boolean = false,
)

@Serializable
data class PositionIn(
    val duration: Long? = null, val library: Long? = null, val seconds: Long? = null, val watched: Boolean? = null,
)

@Serializable
data class PreflightReport(
    val heldByRevision: Long = 0, val loaded: Boolean = false, val rows: List<PreflightRow> = emptyList(), val warnings: List<String> = emptyList(),
)

@Serializable
data class PreflightRow(
    val cutoffFormatScore: Long = 0, val fix: String? = null, val items: Long = 0, val language: String = "",
    val languageFormats: List<String> = emptyList(), val languageName: String = "", val ok: Boolean = false, val profileId: Long = 0,
    val profileName: String = "", val reason: String? = null, val upgradeAllowed: Boolean = false,
)

@Serializable
data class PrequelAnswer(
    val anilistId: Long = 0, val season: Long? = null, val tvdbId: Long = 0,
)

@Serializable
data class PresetFile(
    val format: String = "", val targets: List<TargetDef> = emptyList(), val version: Long = 0,
)

@Serializable
data class PreviewChange(
    val changed: Long = 0, val cleared: Long = 0, val items: Long = 0, val newFindings: Long = 0, val samples: List<PreviewFlip> = emptyList(),
    val searchesAdded: Long = 0, val searchesSaved: Long = 0,
)

@Serializable
data class PreviewFlip(
    val after: String = "", val audio: List<String> = emptyList(), val before: String = "", val episode: Long? = null, val itemId: Long = 0,
    val kinds: List<String> = emptyList(), val season: Long? = null, val title: String = "",
)

@Serializable
data class PreviewOut(
    val change: PreviewChange? = null, val kinds: List<Count> = emptyList(), val samples: List<PreviewSample> = emptyList(),
    val statuses: List<Count> = emptyList(), val subsUnclear: Long = 0, val total: Long = 0,
)

@Serializable
data class PreviewRequest(
    val definition: TargetDef = TargetDef(), val instanceId: Long? = null, val targetId: Long? = null,
)

@Serializable
data class PreviewSample(
    val audio: List<String> = emptyList(), val episode: Long? = null, val instanceId: Long = 0, val itemId: Long = 0,
    val kinds: List<String> = emptyList(), val season: Long? = null, val status: String = "", val subtitles: List<String> = emptyList(),
    val title: String = "",
)

@Serializable
data class Problem(
    val detail: String? = null, val kind: String = "", val page: String = "", val severity: String = "", val subject: String? = null,
)

@Serializable
data class ProfileAnswer(
    val cutoffFormatScore: Long = 0, val doubts: List<String> = emptyList(), val formats: List<FormatAnswer> = emptyList(), val id: Long = 0,
    val minFormatScore: Long = 0, val minUpgradeFormatScore: Long = 0, val name: String = "", val quality: String = "", val rule: String? = null,
    val scoreHigh: Long = 0, val scoreLow: Long = 0, val unsure: Boolean = false, val upgradeAllowed: Boolean = false,
)

@Serializable
data class ProfileChange(
    val changes: List<String> = emptyList(), val name: String = "", val profileId: Long = 0,
)

@Serializable
data class ProfileFacet(
    val count: Long = 0, val id: Long = 0, val instanceId: Long = 0, val name: String = "",
)

@Serializable
data class PropersFix(
    val expected: String = "",
)

@Serializable
data class PropersOut(
    val changedAt: Long? = null, val current: String? = null, val left: Boolean = false, val proposed: String? = null,
)

@Serializable
data class ProviderOut(
    val accountEndsOn: String? = null, val createdAt: Long = 0, val enabled: Boolean = false, val hasCa: Boolean = false,
    val hasPassword: Boolean = false, val host: String = "", val id: Long = 0, val maxConnections: Long = 0, val name: String = "",
    val pipelineDepth: Long = 0, val port: Long = 0, val priority: Long = 0, val quotaDays: Long = 0, val quotaGb: Long = 0,
    val quotaUsedBytes: Long = 0, val retentionDays: Long = 0, val updatedAt: Long = 0, val username: String = "",
)

@Serializable
data class ProviderStatus(
    val backup: Boolean = false, val breaker: String = "", val brokenReturns: Long = 0, val dialsFailed: Long = 0, val dialsOk: Long = 0,
    val holdMs: Long? = null, val idle: Long = 0, val inUse: Long = 0, val lastErrorAt: Long? = null, val maxConnections: Long = 0,
    val name: String = "", val quota: QuotaStatus? = null, val retryInMs: Long? = null, val throttled: Long = 0,
)

@Serializable
data class ProxyKeyOut(
    val proxyKey: String = "", val rotatedAt: Long = 0,
)

@Serializable
data class ProxyKeyRotate(
    val createOnly: Boolean? = null,
)

@Serializable
data class ProxyKeyStatus(
    val configured: Boolean = false, val lastUsedAt: Long? = null, val rotatedAt: Long? = null,
)

@Serializable
data class ProxyOut(
    val backupFor: Long = 0, val backupId: Long? = null, val createdAt: Long = 0, val downloadClients: Long = 0, val hasPassword: Boolean = false,
    val host: String = "", val id: Long = 0, val indexers: Long = 0, val lastExitIp: String? = null, val lastTestAt: Long? = null,
    val lastTestOk: Boolean? = null, val name: String = "", val notifyChannels: Long = 0, val onBackup: Boolean = false, val port: Long = 0,
    val scheme: String = "", val updatedAt: Long = 0, val usenet: Boolean = false, val username: String? = null,
)

@Serializable
data class ProxyTestResult(
    val code: String? = null, val exitIp: String? = null, val latencyMs: Long? = null, val message: String = "", val ok: Boolean = false,
)

@Serializable
data class PurgeIn(
    val indexerId: Long? = null, val kind: String? = null,
)

@Serializable
data class PurgeOut(
    val removed: Long = 0,
)

@Serializable
data class QualityCount(
    val items: Long = 0, val name: String = "",
)

@Serializable
data class QualityInfo(
    val name: String = "", val resolution: Long = 0, val source: String = "",
)

@Serializable
data class QualityRule(
    val meetsCutoffScore: Boolean? = null, val minCfScore: Long? = null, val minResolution: Long? = null, val rejectLowSources: Boolean? = null,
    val useArrCutoff: Boolean? = null,
)

@Serializable
data class QualityTrace(
    val cfScore: Long? = null, val cutoffNotMet: Boolean = false, val cutoffScore: Long? = null, val lowSource: Boolean? = null,
    val minCfScore: Long? = null, val minResolution: Long? = null, val resolution: Long = 0, val result: String = "",
    val useArrCutoff: Boolean = false,
)

@Serializable
data class QueueClientIn(
    val clientId: Long? = null,
)

@Serializable
data class QueueClientOut(
    val clientId: Long? = null, val clientName: String? = null, val error: String? = null, val freeBytes: Long? = null, val held: String? = null,
    val items: Long? = null, val leftBytes: Long? = null, val paused: Boolean? = null, val readAt: Long? = null, val speedBps: Long? = null,
    val suggestedClientId: Long? = null,
)

@Serializable
data class QuotaIn(
    val days: Long = 0, val gb: Long = 0, val retentionDays: Long? = null,
)

@Serializable
data class QuotaStatus(
    val limitBytes: Long = 0, val periodS: Long = 0, val standing: String = "", val started: Long = 0, val usedBytes: Long = 0,
)

@Serializable
data class RadarrDest(
    val instanceId: Long = 0, val minimumAvailability: String? = null, val qualityProfileId: Long = 0, val rootFolder: String = "",
    val searchOnAdd: Boolean? = null, val tags: List<String> = emptyList(),
)

@Serializable
data class RecoveryCodes(
    val recoveryCodes: List<String> = emptyList(),
)

@Serializable
data class RefreshIn(
    val source: String = "",
)

@Serializable
data class RejectionCount(
    val count: Long = 0, val reason: String = "",
)

@Serializable
data class ReleaseBrief(
    val customFormatScore: Long = 0, val improves: List<String> = emptyList(), val indexer: String? = null, val languages: List<String> = emptyList(),
    val quality: String = "", val rejected: Boolean = false, val rejections: List<String> = emptyList(), val size: Long = 0, val title: String = "",
)

@Serializable
data class ReleaseCheckOut(
    val best: ReleaseBrief? = null, val better: Long = 0, val checkedAt: Long = 0, val current: Boolean = false, val grabbable: Long = 0,
    val rejections: List<RejectionCount> = emptyList(), val total: Long = 0, val unverifiable: Long = 0, val verdict: String = "",
)

@Serializable
data class ReleaseCheckState(
    val error: String? = null, val last: ReleaseCheckOut? = null, val queued: Boolean = false, val running: Boolean = false,
    val takeableUntil: Long? = null,
)

@Serializable
data class ReleaseImage(
    val bytes: Long = 0, val id: Long = 0, val url: String = "",
)

@Serializable
data class ReleaseImages(
    val done: Long? = null, val error: String? = null, val images: List<ReleaseImage> = emptyList(), val key: String = "", val state: String = "",
    val total: Long? = null,
)

@Serializable
data class ReleaseOut(
    val decision: String = "", val indexerId: Long = 0, val indexerName: String? = null, val note: String? = null, val profileId: Long? = null,
    val profileName: String? = null, val rule: String? = null, val seeders: Long? = null, val sentTitle: String? = null, val size: Long = 0,
    val title: String = "", val titleAmbiguous: Boolean = false, val wouldTitle: String? = null,
)

@Serializable
data class ReleaseProfileAnswer(
    val hasRequired: String? = null, val id: Long = 0, val ignored: List<String> = emptyList(), val name: String = "", val refuses: String = "",
    val required: List<String> = emptyList(),
)

@Serializable
data class ReleasesQuery(
    val audio: String? = null, val category: String? = null, val codec: String? = null, val dir: String? = null, val freeleech: Boolean? = null,
    val group: String? = null, val hdr: String? = null, val indexer: String? = null, val language: String? = null, val limit: Long? = null,
    val maxAge: Long? = null, val maxDownloadFactor: Double? = null, val maxSize: Long? = null, val merge: Boolean? = null, val minGrabs: Long? = null,
    val minSeeders: Long? = null, val minSize: Long? = null, val offset: Long? = null, val password: String? = null, val playable: Boolean? = null,
    val protocol: String? = null, val q: String? = null, val resolution: String? = null, val sort: String? = null, val source: String? = null,
    val tag: String? = null,
)

@Serializable
data class Removal(
    val at: Long = 0, val indexerId: Long = 0, val profileId: Long = 0, val rule: String = "", val title: String = "", val would: Boolean = false,
)

@Serializable
data class RenameOut(
    val applied: Boolean = false, val at: Long = 0, val id: Long = 0, val instanceId: Long = 0, val mediaId: Long? = null, val original: String = "",
    val renamed: String = "",
)

@Serializable
data class ReplaceIn(
    val row: Long = 0, val search: String = "",
)

@Serializable
data class ReplacementCandidate(
    val indexer: String = "", val published: Long? = null, val row: Long = 0, val size: Long = 0, val title: String = "",
)

@Serializable
data class ReplacementsIn(
    val search: String = "",
)

@Serializable
data class ReportedOut(
    val apiMax: Long? = null, val grabMax: Long? = null, val rateAt: Long? = null, val rateLimit: Long? = null, val rateRemaining: Long? = null,
    val rateResetAt: Long? = null,
)

@Serializable
data class RequestOut(
    val arrRequestId: Long? = null, val at: Long = 0, val client: String? = null, val error: String? = null, val extras: Long = 0,
    val filtered: Long = 0, val id: Long = 0, val indexerId: Long = 0, val indexerName: String = "", val instanceId: Long? = null,
    val instanceName: String? = null, val kind: String = "", val ms: Long = 0, val origin: String = "", val query: String? = null,
    val releases: Long = 0, val source: String = "", val title: String? = null,
)

@Serializable
data class RequestsOut(
    val nextBefore: Long? = null, val requests: List<RequestOut> = emptyList(),
)

@Serializable
data class ResetExhaustedResult(
    val affected: Long = 0,
)

@Serializable
data class RestoreReport(
    val audioLanguagesRestored: Long = 0, val audioLanguagesSkipped: Long = 0, val bazarrNotConnected: List<String> = emptyList(),
    val clientsRestored: List<String> = emptyList(), val clientsSkipped: List<String> = emptyList(), val discoveryRulesIgnored: Long = 0,
    val discoverySettingsRestored: Boolean = false, val downloadClientsRestored: List<String> = emptyList(),
    val downloadClientsSkipped: List<String> = emptyList(), val dryRun: Boolean = false, val indexerSyncLeftOff: List<String> = emptyList(),
    val indexersCreated: List<String> = emptyList(), val indexersRestored: List<String> = emptyList(), val indexersSkipped: List<String> = emptyList(),
    val instancesCreated: List<String> = emptyList(), val instancesRestored: List<String> = emptyList(),
    val instancesSkipped: List<String> = emptyList(), val linksSkipped: Long = 0, val notifyChannelsRestored: List<String> = emptyList(),
    val notifyChannelsSkipped: List<String> = emptyList(), val originalLanguagesRestored: Long = 0, val originalLanguagesSkipped: Long = 0,
    val secretsNeeded: List<NeededSecret> = emptyList(), val seriesIgnoresRestored: Long = 0, val seriesIgnoresSkipped: Long = 0,
    val settingsRestored: List<String> = emptyList(), val targetsCreated: List<String> = emptyList(), val targetsUpdated: List<String> = emptyList(),
    val titleAliasesRestored: Long = 0, val titleAliasesSkipped: Long = 0, val usenetProvidersCreated: List<String> = emptyList(),
    val usenetProvidersRestored: List<String> = emptyList(),
)

@Serializable
data class Retention(
    val arrRequestDays: Long? = null, val auditDays: Long? = null, val filterStatsDays: Long? = null, val historyDays: Long? = null,
    val huntDays: Long? = null, val indexerStatsDays: Long? = null, val logDays: Long? = null, val outcomeDays: Long? = null,
    val queueActionDays: Long? = null, val requestLogDays: Long? = null,
)

@Serializable
data class RetentionOut(
    val removed: Long = 0, val settings: Retention = Retention(),
)

@Serializable
data class RowCheck(
    val checkedAt: Long = 0, val current: Boolean = false, val verdict: String = "",
)

@Serializable
data class RuleDef(
    val action: String? = null, val catalog: String? = null, val enabled: Boolean? = null, val match: Match? = null, val name: String = "",
    val radarr: RadarrDest? = null, val sonarr: SonarrDest? = null,
)

@Serializable
data class RuleIn(
    val definition: RuleDef = RuleDef(), val position: Long? = null,
)

@Serializable
data class RuleOut(
    val definition: RuleDef = RuleDef(), val id: Long = 0, val position: Long = 0, val updatedAt: Long = 0,
)

@Serializable
data class RulePreview(
    val candidates: Long = 0, val counts: List<DiscoveryCount> = emptyList(), val libraryKnown: Boolean = false,
    val samples: List<DiscoveryPreviewSample> = emptyList(),
)

@Serializable
data class RulePreviewIn(
    val definition: RuleDef = RuleDef(),
)

@Serializable
data class Run(
    val commit: String? = null, val detail: String? = null, val endedAt: Long? = null, val ending: String? = null, val lastSeenAt: Long = 0,
    val startedAt: Long = 0, val version: String = "",
)

@Serializable
data class RunReport(
    val added: Long = 0, val autoApproved: Long = 0, val durationMs: Long = 0, val errors: List<String> = emptyList(), val failed: Long = 0,
    val fetched: Long = 0, val mapped: Long = 0, val matched: Long = 0, val outcome: String = "", val pages: Long = 0, val proposed: Long = 0,
    val seasonMonitored: Long = 0, val skipped: Long = 0, val source: String? = null, val unmapped: Long = 0, val waitingForCap: Long = 0,
)

@Serializable
data class SaveView(
    val dashboard: Boolean? = null, val name: String = "", val query: String = "", val sidebar: Boolean? = null,
)

@Serializable
data class SavedSubtitles(
    val subtitles: List<SubtitleFile> = emptyList(),
)

@Serializable
data class SavedView(
    val dashboard: Boolean = false, val id: Long = 0, val name: String = "", val query: String = "", val sidebar: Boolean = false,
)

@Serializable
data class Schedule(
    val cron: String? = null, val enabled: Boolean? = null, val keepCount: Long? = null, val keepDays: Long? = null, val timeZone: String? = null,
    val utcOffset: Long? = null,
)

@Serializable
data class SearchCopy(
    val download: String? = null, val id: Long = 0, val indexer: String = "", val indexerId: Long = 0,
)

@Serializable
data class SearchFacets(
    val audios: List<FacetValue> = emptyList(), val categories: List<FacetValue> = emptyList(), val codecs: List<FacetValue> = emptyList(),
    val groups: List<FacetValue> = emptyList(), val hdrs: List<FacetValue> = emptyList(), val indexers: List<FacetValue> = emptyList(),
    val languages: List<FacetValue> = emptyList(), val protocols: List<FacetValue> = emptyList(), val resolutions: List<FacetValue> = emptyList(),
    val sources: List<FacetValue> = emptyList(), val tags: List<FacetValue> = emptyList(),
)

@Serializable
data class SearchIn(
    val cacheOnly: Boolean? = null, val categories: List<Long> = emptyList(), val ep: Long? = null, val imdbId: String? = null,
    val indexers: List<Long> = emptyList(), val kind: String? = null, val q: String? = null, val season: Long? = null, val tmdbId: Long? = null,
    val tvdbId: Long? = null,
)

@Serializable
data class SearchPage(
    val facets: SearchFacets = SearchFacets(), val limit: Long = 0, val matched: Long = 0, val offset: Long = 0,
    val releases: List<SearchRelease> = emptyList(), val total: Long = 0,
)

@Serializable
data class SearchRelease(
    val categories: List<Long> = emptyList(), val category: String? = null, val copies: List<SearchCopy> = emptyList(), val download: String? = null,
    val downloadFactor: Double? = null, val files: Long? = null, val freeleech: Boolean = false, val grabs: Long? = null, val id: Long = 0,
    val images: ReleaseImages? = null, val indexer: String = "", val indexerId: Long = 0, val infoUrl: String? = null, val magnetUrl: String? = null,
    val minRatio: Double? = null, val minSeedTime: Long? = null, val parsed: ParsedRelease = ParsedRelease(), val passworded: Boolean? = null,
    val peers: Long? = null, val protocol: String = "", val published: Long? = null, val seeders: Long? = null, val size: Long = 0,
    val tags: List<String> = emptyList(), val title: String = "", val uploadFactor: Double? = null, val watched: Boolean = false,
)

@Serializable
data class SearchStarted(
    val id: String = "",
)

@Serializable
data class SearchStatus(
    val cacheOnly: Boolean = false, val finished: Long? = null, val id: String = "", val indexers: List<IndexerProgress> = emptyList(),
    val started: Long = 0, val state: String = "", val total: Long = 0,
)

@Serializable
data class SendArr(
    val id: Long = 0, val kind: String = "", val name: String = "",
)

@Serializable
data class SendClient(
    val id: Long = 0, val kind: String = "", val name: String = "",
)

@Serializable
data class SendResult(
    val approved: Boolean? = null, val code: String? = null, val entryId: Long? = null, val message: String = "", val ok: Boolean = false,
    val rejections: List<String> = emptyList(),
)

@Serializable
data class SendTargets(
    val arrs: List<SendArr> = emptyList(), val clients: List<SendClient> = emptyList(), val origin: String? = null,
)

@Serializable
data class SendTestResult(
    val code: String? = null, val message: String = "", val ok: Boolean = false,
)

@Serializable
data class SeriesIgnoreIn(
    val reason: String? = null, val until: Long? = null,
)

@Serializable
data class SeriesIgnoreOut(
    val createdAt: Long = 0, val episodes: Long = 0, val instanceId: Long = 0, val instanceName: String? = null, val reason: String? = null,
    val seriesArrId: Long = 0, val title: String? = null, val until: Long? = null,
)

@Serializable
data class SessionInfo(
    val createdAt: Long = 0, val current: Boolean = false, val device: String? = null, val expiresAt: Long = 0, val id: Long = 0,
    val ip: String? = null, val lastSeenAt: Long = 0, val username: String = "",
)

@Serializable
data class SetupChange(
    val at: Long = 0, val givenUp: Long = 0, val pending: Boolean = false,
)

@Serializable
data class SizeAnswer(
    val max: Long? = null, val min: Long? = null, val minutesHigh: Long = 0, val minutesLow: Long = 0,
)

@Serializable
data class SkippedOut(
    val indexerId: Long = 0, val indexerName: String? = null, val reason: String = "",
)

@Serializable
data class SnapshotOut(
    val bytes: Long = 0, val name: String = "",
)

@Serializable
data class SnapshotSchedule(
    val dir: String = "", val lastBytes: Long? = null, val lastError: String? = null, val lastOkAt: Long? = null, val lastRunAt: Long? = null,
    val nextRunAt: Long? = null, val running: Boolean = false, val settings: Schedule = Schedule(), val snapshots: List<Stored> = emptyList(),
)

@Serializable
data class SonarrDest(
    val instanceId: Long = 0, val monitor: String? = null, val qualityProfileId: Long = 0, val rootFolder: String = "",
    val searchOnAdd: Boolean? = null, val seasonFolder: Boolean? = null, val tags: List<String> = emptyList(),
)

@Serializable
data class SonarrOptions(
    val qualityProfiles: List<IdName> = emptyList(), val rootFolders: List<String> = emptyList(), val tags: List<IdName> = emptyList(),
)

@Serializable
data class SourceHealth(
    val lastError: String? = null, val lastErrorAt: Long? = null, val lastOkAt: Long? = null,
)

@Serializable
data class SourceOut(
    val lastError: String? = null, val lastOkAt: Long? = null, val lastPassAt: Long? = null, val rowsKept: Long = 0, val running: Boolean = false,
    val source: String = "", val status: String = "",
)

@Serializable
data class SourcesHealth(
    val anilist: SourceHealth = SourceHealth(), val anilistFailingSince: Long? = null, val arm: SourceHealth = SourceHealth(),
    val fribb: SourceHealth = SourceHealth(), val kometa: SourceHealth = SourceHealth(), val tvmaze: SourceHealth = SourceHealth(),
    val wikidata: SourceHealth = SourceHealth(),
)

@Serializable
data class SourcesOut(
    val indexed: Long = 0, val items: Long = 0, val resolved: Long = 0, val sources: List<SourceOut> = emptyList(),
)

@Serializable
data class StartCopy(
    val indexer: Long = 0, val token: String = "",
)

@Serializable
data class StartIn(
    val alternates: List<StartCopy> = emptyList(), val indexer: Long = 0, val token: String = "",
)

@Serializable
data class StartNzbIn(
    val name: String? = null, val proxy: Long? = null, val text: String? = null, val url: String? = null,
)

@Serializable
data class StatDay(
    val ambiguous: Long = 0, val day: Long = 0, val expanded: Long = 0, val extraQueries: Long = 0, val instanceId: Long = 0, val renamed: Long = 0,
    val wouldRename: Long = 0,
)

@Serializable
data class StatsDayOut(
    val avgMs: Long? = null, val cacheHits: Long = 0, val date: String = "", val failed: Long = 0, val grabs: Long = 0, val p95Ms: Long? = null,
    val queries: Long = 0, val staleServed: Long = 0,
)

@Serializable
data class StatsOut(
    val days: Long = 0, val granularity: String = "", val hours: Long? = null, val indexers: List<IndexerStatsOut> = emptyList(),
    val limitDays: Long = 0,
)

@Serializable
data class Storage(
    val databaseBytes: Long = 0, val disk: Disk? = null, val parts: List<Part> = emptyList(), val reusableBytes: Long = 0, val totalBytes: Long = 0,
    val whenDiskFull: String = "",
)

@Serializable
data class StorageGroup(
    val bytes: Long = 0, val bytesPerHour: Long? = null, val files: Long = 0, val id: Long? = null, val name: String = "",
)

@Serializable
data class StorageOut(
    val bytes: Long = 0, val bytesPerHour: Long? = null, val files: Long = 0, val instances: List<StorageGroup> = emptyList(),
    val nextOffset: Long? = null, val qualities: List<StorageGroup> = emptyList(), val targets: List<StorageGroup> = emptyList(),
    val titles: List<StorageTitle> = emptyList(), val total: Long = 0,
)

@Serializable
data class StorageTitle(
    val bytes: Long = 0, val bytesPerHour: Long? = null, val extraBytes: Long = 0, val files: Long = 0, val id: Long = 0, val instanceId: Long = 0,
    val instanceName: String = "", val media: String = "", val qualities: List<String> = emptyList(), val timesUsual: Double? = null,
    val title: String = "", val year: Long? = null,
)

@Serializable
data class Stored(
    val bytes: Long = 0, val createdAt: Long = 0, val name: String = "",
)

@Serializable
data class StreamAudio(
    val channels: Long = 0, val codec: String = "", val convertedFrom: Long? = null, val default: Boolean = false, val index: Long = 0,
    val language: String = "", val name: String = "", val sampleRate: Long = 0,
)

@Serializable
data class StreamChapter(
    val endMs: Long = 0, val skip: String? = null, val startMs: Long = 0, val title: String = "",
)

@Serializable
data class StreamChecked(
    val mbps: Double = 0.0, val missing: Long = 0, val sampled: Long = 0, val verdict: String = "",
)

@Serializable
data class StreamEntry(
    val encrypted: Boolean = false, val id: Long = 0, val kind: String = "", val name: String = "", val packing: String = "", val parts: Long = 0,
    val resumeKey: String = "", val resumeSeconds: Long = 0, val size: Long = 0, val sizeExact: Boolean = false, val watched: Boolean = false,
)

@Serializable
data class StreamFailure(
    val code: String = "", val message: String = "",
)

@Serializable
data class StreamFile(
    val compressed: Boolean = false, val container: String = "", val encrypted: Boolean = false, val packing: String = "", val postedFiles: Long = 0,
    val size: Long = 0,
)

@Serializable
data class StreamFiles(
    val entries: List<StreamEntry> = emptyList(), val truncated: Boolean = false,
)

@Serializable
data class StreamHealth(
    val bitrateMbps: Double = 0.0, val mbps: Double = 0.0, val missing: Long = 0, val sampled: Long = 0, val slow: Boolean = false,
    val verdict: String = "",
)

@Serializable
data class StreamInfo(
    val browsable: Boolean = false, val downloadStopped: Boolean = false, val failure: StreamFailure? = null, val fileName: String? = null,
    val id: String = "", val libraryId: Long? = null, val libraryPoster: Boolean = false, val notice: StreamFailure? = null, val phase: String = "",
    val progress: StreamProgress = StreamProgress(), val ready: StreamReady? = null, val saveable: Boolean = false, val unlockable: Boolean = false,
)

@Serializable
data class StreamNzb(
    val articles: Long = 0, val encodedBytes: Long = 0, val files: Long = 0,
)

@Serializable
data class StreamPassword(
    val password: String = "",
)

@Serializable
data class StreamProgress(
    val articlesInFlight: Long = 0, val bytesRead: Long = 0, val checked: StreamChecked? = null, val elapsedMs: Long = 0, val file: StreamFile? = null,
    val lastBuildMs: Long = 0, val nzb: StreamNzb? = null, val onDisk: String? = null, val providers: List<StreamProvider> = emptyList(),
    val quietMs: Long = 0, val remembered: Boolean = false, val segmentsBuilding: Long = 0, val segmentsBuilt: Long = 0, val segmentsFailed: Long = 0,
    val timeline: List<StreamStep> = emptyList(), val work: StreamWork? = null,
)

@Serializable
data class StreamProvider(
    val breaker: String = "", val dialsFailed: Long = 0, val holdMs: Long? = null, val inUse: Long = 0, val maxConnections: Long = 0,
    val name: String = "", val retryInMs: Long? = null,
)

@Serializable
data class StreamReady(
    val audio: List<StreamAudio> = emptyList(), val chapters: List<StreamChapter> = emptyList(), val copyKey: String = "", val durationMs: Long = 0,
    val frameRate: Double? = null, val gapBytes: Long = 0, val health: StreamHealth = StreamHealth(), val height: Long = 0,
    val imageSubtitles: List<StreamSubtitle> = emptyList(), val missingArticles: Long = 0, val previews: Boolean = false, val releaseName: String = "",
    val resumeKey: String = "", val segments: Long = 0, val silentAudioFrames: Long = 0, val subtitles: List<StreamSubtitle> = emptyList(),
    val unavailableArticles: Long = 0, val videoCodec: String = "", val videoConverted: Boolean = false, val videoRange: String = "",
    val width: Long = 0,
)

@Serializable
data class StreamRow(
    val bytesRead: Long = 0, val createdAt: Long = 0, val endedAt: Long? = null, val endedBy: String? = null, val failureCode: String? = null,
    val failureMessage: String? = null, val health: String? = null, val id: String = "", val mine: Boolean = false, val onDisk: String? = null,
    val packing: String? = null, val phase: String = "",
)

@Serializable
data class StreamSettings(
    val castHttp: Boolean = false, val convertVideo: Boolean = false, val downloadLimitMbps: Long = 0, val grabCheck: Boolean = false,
    val libraryCheckDays: Long = 0, val proxyId: Long? = null, val serveLimitMbps: Long = 0, val streamDetachS: Long = 0, val streamIdleS: Long = 0,
    val streamPerUser: Long = 0, val streamTotal: Long = 0,
)

@Serializable
data class StreamStep(
    val atMs: Long = 0, val phase: String = "",
)

@Serializable
data class StreamSubtitle(
    val default: Boolean = false, val external: Boolean = false, val forced: Boolean = false, val index: Long = 0, val language: String = "",
    val name: String = "",
)

@Serializable
data class StreamWork(
    val done: Long = 0, val total: Long = 0, val what: String = "",
)

@Serializable
data class StuckCause(
    val blocked: Boolean = false, val cause: String = "", val items: Long = 0, val searches: Long = 0, val titles: Long = 0,
)

@Serializable
data class StuckOut(
    val causes: List<StuckCause> = emptyList(), val nextOffset: Long? = null, val titles: List<StuckTitle> = emptyList(), val total: Long = 0,
)

@Serializable
data class StuckTitle(
    val instanceId: Long = 0, val instanceName: String = "", val itemIds: List<Long> = emptyList(), val items: Long = 0,
    val lastSearchedAt: Long? = null, val media: String = "", val searches: Long = 0, val seasons: List<Long> = emptyList(),
    val seriesArrId: Long? = null, val title: String = "", val untagged: Long = 0, val year: Long? = null,
)

@Serializable
data class SubCategoryOut(
    val id: Long = 0, val name: String = "",
)

@Serializable
data class SubCue(
    val endMs: Long = 0, val startMs: Long = 0, val text: String = "",
)

@Serializable
data class SubtitleFile(
    val cues: List<SubCue> = emptyList(), val forced: Boolean = false, val id: Long? = null, val language: String = "", val name: String = "",
)

@Serializable
data class SubtitleRule(
    val allOf: List<String>? = null, val anyOf: List<String>? = null, val forced: String? = null, val sdh: String? = null, val source: String? = null,
)

@Serializable
data class Suggestion(
    val inLibrary: Boolean = false, val seasons: Long = 0, val title: String = "", val tvdbId: Long = 0, val year: Long? = null,
)

@Serializable
data class SyncEntryOut(
    val action: String = "", val error: String? = null, val name: String = "", val ok: Boolean = false,
)

@Serializable
data class SyncPreview(
    val actions: List<PlannedAction> = emptyList(), val inSync: Long = 0, val level: String = "", val unmanaged: List<String> = emptyList(),
)

@Serializable
data class SyncReport(
    val durationMs: Long = 0, val extrasFailed: Long = 0, val extrasFetched: Long = 0, val failedSeries: Long = 0, val held: HeldLibrary? = null,
    val items: Long = 0, val skipped: Long = 0, val version: String = "",
)

@Serializable
data class SyncResultOut(
    val created: Long = 0, val deleted: Long = 0, val entries: List<SyncEntryOut> = emptyList(), val failed: Long = 0, val updated: Long = 0,
)

@Serializable
data class SyncRun(
    val confirmDeletes: Boolean? = null,
)

@Serializable
data class SyncSettingsIn(
    val driftCheckHours: Long? = null, val level: String = "", val proxyUrl: String? = null, val purgeBeforeHunt: Boolean? = null,
)

@Serializable
data class SyncSettingsOut(
    val driftCheckHours: Long = 0, val lastResult: JsonElement = JsonNull, val lastRunAt: Long? = null, val level: String = "",
    val proxyUrl: String? = null, val purgeBeforeHunt: Boolean = false,
)

@Serializable
data class SystemStatus(
    val commit: String? = null, val dbSizeBytes: Long = 0, val disk: Disk? = null, val integrity: Integrity? = null,
    val integrityRunning: Boolean = false, val jobs: List<JobOut> = emptyList(), val migrationSnapshots: List<SnapshotOut> = emptyList(),
    val problems: Long = 0, val runs: List<Run> = emptyList(), val schemaVersion: Long = 0, val uptimeSeconds: Long = 0, val version: String = "",
)

@Serializable
data class TagFilter(
    val excludeAny: List<String> = emptyList(), val includeAny: List<String> = emptyList(), val minRank: Long? = null,
)

@Serializable
data class TagOut(
    val id: Long = 0, val label: String = "",
)

@Serializable
data class TagRank(
    val adult: Boolean? = null, val name: String = "", val rank: Long = 0,
)

@Serializable
data class TagRule(
    val seriesType: String? = null, val tagId: Long = 0, val targetId: Long? = null,
)

@Serializable
data class TargetBudget(
    val fixed: Long = 0, val name: String? = null, val open: Long = 0, val searches: Double = 0.0, val share: Double = 0.0, val targetId: Long? = null,
)

@Serializable
data class TargetDef(
    val accept: List<Alternative> = emptyList(), val hunt: HuntOverrides? = null, val name: String = "", val quality: QualityRule? = null,
    val undeterminedAudio: String? = null, val undeterminedSubtitles: String? = null, val upgradeUntil: Long? = null,
)

@Serializable
data class TargetOut(
    val definition: TargetDef = TargetDef(), val id: Long = 0, val name: String = "", val updatedAt: Long = 0, val usedBy: List<Long> = emptyList(),
)

@Serializable
data class TargetOutcome(
    val exhausted: Long = 0, val fixed: Long = 0, val looping: Long = 0, val name: String? = null, val open: Long = 0, val searches: Long = 0,
    val targetId: Long? = null, val unresolvedSearches: Long = 0,
)

@Serializable
data class TargetRef(
    val id: Long = 0, val name: String = "",
)

@Serializable
data class TestOut(
    val loginMs: Long? = null, val message: String = "", val ok: Boolean = false, val roundTripMs: Long? = null,
)

@Serializable
data class TestResult(
    val code: String? = null, val message: String? = null, val ok: Boolean = false, val version: String? = null,
)

@Serializable
data class TimeToFix(
    val byKind: List<KindTime> = emptyList(), val count: Long = 0, val medianSecs: Long? = null, val p90Secs: Long? = null,
)

@Serializable
data class TitleDetail(
    val aliasCount: Long = 0, val aliases: List<AliasOut> = emptyList(), val bestTitle: String? = null, val id: Long = 0, val imdbId: Long? = null,
    val instanceId: Long = 0, val kind: String = "", val status: String = "", val title: String = "", val tmdbId: Long? = null,
    val tvdbId: Long? = null, val year: Long? = null,
)

@Serializable
data class TitleItem(
    val aliasCount: Long = 0, val bestTitle: String? = null, val id: Long = 0, val imdbId: Long? = null, val instanceId: Long = 0,
    val kind: String = "", val status: String = "", val title: String = "", val tmdbId: Long? = null, val tvdbId: Long? = null, val year: Long? = null,
)

@Serializable
data class TitleList(
    val items: List<TitleItem> = emptyList(), val total: Long = 0,
)

@Serializable
data class TitleYield(
    val days: Long = 0, val rows: List<TitleYieldRow> = emptyList(), val settings: TitleYieldSettings = TitleYieldSettings(),
)

@Serializable
data class TitleYieldRow(
    val fresh: Long = 0, val grabs: Long = 0, val indexer: String = "", val indexerId: Long = 0, val instance: String = "", val instanceId: Long = 0,
    val queries: Long = 0, val sent: Long = 0, val source: String = "", val stopped: Boolean = false,
)

@Serializable
data class TitleYieldSettings(
    val minGrabs: Long = 0, val minQueries: Long = 0, val offSources: List<String> = emptyList(), val trim: Boolean = false, val windowDays: Long = 0,
)

@Serializable
data class Titles(
    val english: String? = null, val native: String? = null, val romaji: String? = null,
)

@Serializable
data class Trace(
    val accept: String? = null, val alternatives: List<AlternativeTrace> = emptyList(), val excluded: String? = null,
    val mediaInfoMissing: Boolean? = null, val preferred: String? = null, val quality: QualityTrace? = null, val subtitlesUnclear: Boolean? = null,
    val upgradeUntil: Long? = null,
)

@Serializable
data class TraceLine(
    val result: String = "", val rule: String = "", val ruleId: Long = 0,
)

@Serializable
data class Track(
    val declared: Boolean? = null, val lang: String? = null, val raw: String = "",
)

@Serializable
data class TwoFactorConfirm(
    val code: String = "", val password: String = "",
)

@Serializable
data class TwoFactorEnableRequest(
    val code: String = "",
)

@Serializable
data class TwoFactorSetup(
    val qr: List<String> = emptyList(), val secret: String = "", val uri: String = "",
)

@Serializable
data class TwoFactorSetupRequest(
    val password: String = "",
)

@Serializable
data class TwoFactorStatus(
    val enabled: Boolean = false, val enabledAt: Long? = null, val recoveryCodesLeft: Long = 0,
)

@Serializable
data class TypeDefault(
    val seriesType: String = "", val targetId: Long? = null,
)

@Serializable
data class Unsupported(
    val count: Long = 0, val implementation: String = "",
)

@Serializable
data class UpdateUser(
    val password: String? = null, val role: String? = null, val username: String? = null,
)

@Serializable
data class UpgradeLoop(
    val advice: String? = null, val blocked: List<BlockedGroup> = emptyList(), val grabs: List<LoopImport> = emptyList(), val imports: Long = 0,
    val loopedAt: Long? = null, val retryAt: Long? = null, val summary: String = "", val threshold: Long = 0,
)

@Serializable
data class UploadIn(
    val data: String = "", val name: String = "", val save: Boolean? = null,
)

@Serializable
data class UsageDay(
    val cacheHits: Long = 0, val dayStart: Long = 0, val errors: Long = 0, val grabChecks: Long = 0, val grabElsewhere: Long = 0,
    val grabIncomplete: Long = 0, val grabUnchecked: Long = 0, val grabs: Long = 0, val queries: Long = 0, val staleServed: Long = 0,
)

@Serializable
data class UsageOut(
    val days: List<UsageDay> = emptyList(), val grabsPerDay: Long? = null, val queriesPerDay: Long? = null,
)

@Serializable
data class UsenetStatus(
    val built: Boolean = false, val builtAt: Long? = null, val ended: List<StreamRow> = emptyList(), val fetch: FetchStatus? = null,
    val matchesSettings: Boolean = false, val providers: List<ProviderStatus> = emptyList(), val running: List<StreamRow> = emptyList(),
    val streamsPerUser: Long = 0, val streamsTotal: Long = 0,
)

@Serializable
data class UserInfo(
    val createdAt: Long = 0, val current: Boolean = false, val id: Long = 0, val lastLoginAt: Long? = null, val passkeys: Long = 0,
    val role: String = "", val sessions: Long = 0, val twoFactor: Boolean = false, val username: String = "",
)

@Serializable
data class WaiverIn(
    val acceptFile: Boolean? = null, val kinds: List<String> = emptyList(), val note: String? = null,
)

@Serializable
data class WaiverOut(
    val acceptedFile: Boolean = false, val fileKinds: List<String> = emptyList(), val fileSource: String? = null,
    val kinds: List<String> = emptyList(), val note: String? = null, val updatedAt: Long = 0,
)

@Serializable
data class WatchedIn(
    val watched: Boolean = false,
)

@Serializable
data class WebhookEntry(
    val arrId: Long? = null, val lastError: String? = null, val lastSyncedAt: Long? = null, val state: String = "",
)

@Serializable
data class WebhookIn(
    val address: String? = null, val level: String = "",
)

@Serializable
data class WebhookOut(
    val address: String? = null, val entry: WebhookEntry = WebhookEntry(), val eventsIgnored: Long = 0, val eventsReceived: Long = 0,
    val hookUrl: String? = null, val lastEventAt: Long? = null, val lastEventType: String? = null, val lastTestAt: Long? = null,
    val level: String = "", val rotatedAt: Long? = null, val secretSet: Boolean = false,
)

@Serializable
data class WebhookPreview(
    val action: String = "", val blocked: String? = null, val changes: List<String> = emptyList(), val unmanaged: List<String> = emptyList(),
)

@Serializable
data class WebhookSyncOut(
    val action: String = "", val arrId: Long? = null, val error: String? = null, val ok: Boolean = false,
)
