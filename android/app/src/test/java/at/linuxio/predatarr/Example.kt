package at.linuxio.predatarr

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Shader
import at.linuxio.predatarr.data.Link
import at.linuxio.predatarr.data.pin
import java.io.ByteArrayOutputStream
import java.util.Collections
import mockwebserver3.Dispatcher
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import mockwebserver3.RecordedRequest
import okhttp3.tls.HandshakeCertificates
import okhttp3.tls.HeldCertificate
import okio.Buffer

/** A server that answers as predatarr does, with a certificate of its own and titles that do not exist. */
class Example(private val held: HeldCertificate = certificate()) : AutoCloseable {
    val web = MockWebServer()
    /** The questions that were to change something: "POST /queue/actions/7/approve", and what was sent with them. */
    val orders: MutableList<Pair<String, String>> = Collections.synchronizedList(mutableListOf())
    val asked: MutableList<RecordedRequest> = Collections.synchronizedList(mutableListOf())
    /** Answers that a test wants to be other ones, by method and path. */
    val other = Collections.synchronizedMap(mutableMapOf<String, MockResponse>())

    /** Answers from the description of the API alone: full ones, or with nothing in them that may be left out. */
    enum class Made { NOT, FULL, BARE }
    @Volatile var made = Made.NOT
    /** The questions that the real server would have refused. */
    val refused: MutableList<String> = Collections.synchronizedList(mutableListOf())

    val address get() = web.url("/").toString().replace("localhost", "127.0.0.1").trimEnd('/')
    val pin = held.certificate.pin()
    val link get() = Link(address, pin, "anna", 3)

    init {
        web.useHttps(HandshakeCertificates.Builder().heldCertificate(held).build().sslSocketFactory())
        web.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                asked += request
                val path = request.url.encodedPath.removePrefix("/api/v1")
                val sent = request.body?.utf8().orEmpty()
                if (request.method != "GET") orders += "${request.method} $path" to sent
                refused += Sample.wrong(request.method, path, request.url.queryParameterNames, sent)
                val invented = if (made == Made.NOT || path == "/health" || path == "/events" || path.endsWith("/poster") || path.endsWith("/cover") || path.startsWith("/auth/")) answer(request.method, path, request) else null
                return other["${request.method} $path"] ?: invented ?: Sample.answer(request.method, path, made == Made.BARE)?.let { (status, text) -> if (text == null) MockResponse(status) else json(text, status) } ?: fault(404, "not_found", "There is no $path.")
            }
        }
        web.start()
    }

    @Volatile var stats = """[{"instance_id":1,"total":214,"blocked":3,"statuses":{"ok":181,"violation":24,"missing":4,"unknown":3,"ignored":2},"kinds":{"audio":18,"subtitle":9}},{"instance_id":2,"total":1630,"blocked":0,"statuses":{"ok":1502,"violation":97,"missing":31},"kinds":{"audio":80,"quality":21}}]"""

    override fun close() {
        web.close()
        check(refused.isEmpty()) { "The server would refuse this:\n" + refused.distinct().joinToString("\n") }
    }

    private fun answer(method: String, path: String, request: RecordedRequest): MockResponse? {
        fun query(name: String) = request.url.queryParameter(name)
        if (path == "/health") return json("""{"status":"ok"}""")
        if (method == "GET" && (path.endsWith("/poster") || path.endsWith("/cover"))) return picture(path.filter(Char::isDigit).toIntOrNull() ?: query("u")?.length ?: 0)
        return when ("$method $path") {
            "GET /events" -> MockResponse.Builder().addHeader("Content-Type", "text/event-stream").body("event: ping\ndata: {}\n\n").build()
            "GET /auth/me" -> json("""{"kind":"api_key","name":"anna","role":"admin"}""")
            "GET /instances" -> json("[$movies,$series]")
            "GET /instances/1" -> json(movies)
            "GET /instances/2" -> json(series)
            "GET /stats" -> json(stats)
            "GET /system/problems" -> json("""[{"kind":"indexer_failing","severity":"warn","subject":"Example indexer","detail":"indexer_unreachable","page":"/indexers"},{"kind":"disk_low","severity":"error","page":"/settings"},{"kind":"backup_failed","severity":"warn","detail":"disk_full","page":"/settings"}]""")
            "GET /system/status" -> json("""{"version":"6.4.0","uptime_seconds":86400}""")
            "GET /system/updates" -> json(UPDATES.format("null"))
            "GET /queue/pending" -> json("""{"proposed":2,"no_progress":1}""")
            "GET /discovery/status" -> json("""{"enabled":true,"counts":{"proposed":3,"added":12}}""")
            "GET /items" -> json(items(query("status").orEmpty().split(','), query("q").orEmpty()))
            "GET /items/11" -> json(ITEM)
            "GET /queue/actions" -> json(if (query("state") == "proposed") PROPOSED else PAST)
            "GET /queue/entries" -> json(ENTRIES)
            "GET /library" -> json(library(query("media"), query("q").orEmpty()))
            "GET /library/21" -> json(SERIES)
            "GET /library/22" -> json(MOVIE)
            "GET /lookup" -> json(if (query("kind") == "movie") LOOKUP_MOVIE else LOOKUP_SERIES)
            "GET /discovery/radarr/1/options", "GET /discovery/sonarr/2/options" -> json("""{"quality_profiles":[{"id":4,"name":"HD, German"},{"id":6,"name":"Ultra HD"}],"root_folders":["/media/one","/media/two"],"tags":[]}""")
            "GET /discovery/candidates" -> json(CANDIDATES)
            "GET /discovery/candidates/501" -> json(CANDIDATES.substringAfter("[").substringBefore("},{\"anilist_id\"") + ""","evidence":{},"prequels":[],"synonyms":[],"trace":[]}""")
            "GET /stats/history" -> json("""{"granularity":"day","days":[${(1..14).joinToString { """{"date":"2026-12-${it + 13}","searches":${(it * 7) % 23},"fixed":${(it * 5) % 9},"imports":2}""" }}]}""")
            "GET /hunts" -> json(HUNTS)
            "GET /send-targets" -> json("""{"arrs":[{"id":2,"kind":"sonarr","name":"Series"}],"clients":[{"id":1,"kind":"sabnzbd","name":"SABnzbd"}]}""")
            "POST /search" -> json("""{"id":"s1"}""", 202)
            "GET /search/s1" -> json("""{"id":"s1","state":"done","total":2,"indexers":[{"name":"Example indexer","state":"done"},{"name":"Other indexer","state":"failed","error":"indexer_unreachable"}]}""")
            "POST /search/s1/releases" -> json("""{"matched":2,"total":2,"releases":[{"id":1,"title":"The.Glass.Harbour.2024.GERMAN.DL.1080p.BluRay.x264-GROUP","size":9663676416,"indexer":"Example indexer","indexer_id":5,"protocol":"usenet","published":${NOW - 7200},"grabs":12,"download":"/api/v1/indexers/5/download/tok.en-1"},{"id":2,"title":"The.Glass.Harbour.2024.1080p.WEB.H264-OTHER","size":4294967296,"indexer":"Example indexer","indexer_id":5,"protocol":"torrent","published":${NOW - 90000},"seeders":34}]}""")
            "POST /search/send" -> json("""{"ok":true,"message":"Sent.","rejections":[]}""")
            "POST /items/actions" -> json("""{"affected":${Regex("\\d+").findAll(request.body!!.utf8().substringAfter("item_ids").substringBefore(']')).count()}}""")
            "POST /items/group-hunt" -> json("""{"items":3,"searches":1,"queued":${if ("dry_run" in request.body!!.utf8()) 0 else 3}}""")
            "POST /lookup/add" -> json("""{"arr_id":77,"added":true}""")
            "POST /discovery/actions" -> json("""{"affected":[501],"skipped":[]}""")
            "POST /auth/login" -> login(request)
            "POST /auth/login/2fa" -> if ("123456" in request.body!!.utf8()) me() else fault(401, "invalid_code", "Wrong code.")
            "POST /auth/logout" -> MockResponse(204)
            "POST /api-keys" -> if ("predatarr_session=abc" == request.headers["Cookie"] && request.headers["Origin"] == address) json("""{"id":3,"key":"$KEY","name":"x","scope":"admin","created_at":1}""", 201) else fault(403, "origin_rejected", "No.")
            else -> null
        }
    }

    private fun login(request: RecordedRequest): MockResponse {
        val body = request.body!!.utf8()
        return when {
            request.headers["Origin"] != address -> fault(403, "origin_rejected", "No.")
            "right" !in body -> fault(401, "invalid_credentials", "Wrong.")
            "bert" in body -> json("""{"challenge":"c1","expires_in":300}""", 202)
            "vera" in body -> json("""{"kind":"user","name":"vera","role":"viewer"}""").newBuilder().addHeader("Set-Cookie", "predatarr_session=abc; Path=/; HttpOnly").build()
            else -> me()
        }
    }

    private fun me() = json("""{"kind":"user","name":"anna","role":"admin"}""").newBuilder().addHeader("Set-Cookie", "predatarr_session=abc; Path=/; HttpOnly").build()

    private fun library(media: String?, q: String): String {
        val all = NAMES.mapIndexed { i, name ->
            val movie = i % 2 == 1
            """{"id":${21 + i},"media":"${if (movie) "movie" else "series"}","title":"$name","year":${2010 + i},"instance_id":${if (movie) 1 else 2},"instance_name":"${if (movie) "Movies" else "Series"}","images":{"poster":"v1"},"file_count":${if (movie) (if (i == 5) 0 else 1) else 12 + i},"wanted_count":${if (movie) 1 else 16},"size_on_disk":9663676416,"monitored":true,"genres":["Drama"],"arr_id":${i + 1}}""" to name
        }.filter { (row, name) -> (media == null || """"media":"$media"""" in row) && q.lowercase() in name.lowercase() }.map { it.first }
        return """{"items":[${all.joinToString()}],"total":${all.size},"offset":0}"""
    }

    private fun items(status: List<String>, q: String): String {
        val all = listOf(
            """{"id":11,"instance_id":2,"instance_name":"Series","media":"episode","title":"The Lighthouse Keepers","season":2,"episode":4,"episode_title":"A Letter from the North","has_poster":true,"status":"violation","kinds":["audio","subtitle"],"hunt_state":"cooldown","attempts":3,"quality":"WEBDL-1080p"}""",
            """{"id":12,"instance_id":1,"instance_name":"Movies","media":"movie","title":"The Glass Harbour","year":2024,"has_poster":true,"status":"violation","kinds":["quality"],"hunt_state":"idle","attempts":0,"quality":"HDTV-720p"}""",
            """{"id":13,"instance_id":1,"instance_name":"Movies","media":"movie","title":"Paper Moons over Vienna","year":2019,"has_poster":false,"status":"missing","kinds":[],"hunt_state":"searched","attempts":1}""",
            """{"id":14,"instance_id":2,"instance_name":"Series","media":"episode","title":"Night Train to Trieste","season":1,"episode":1,"episode_title":"Platform Nine","has_poster":true,"status":"ok","kinds":[],"hunt_state":"idle","attempts":0,"quality":"Bluray-1080p"}""",
        ).filter { row -> status.any { """"status":"$it"""" in row } && q.lowercase() in row.lowercase() }
        return """{"items":[${all.joinToString()}]}"""
    }

    companion object {
        const val UPDATES = """{"current":"6.4.0","released":true,"enabled":true,"available":%s,"last_ok_at":1798412400,"last_run_at":1798412400,"unseen":false}"""
        const val NOW = 1_798_416_000L // 2026-12-28, 00:00 UTC
        const val KEY = "pdt_3_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        private val NAMES = listOf("The Lighthouse Keepers", "The Glass Harbour", "Night Train to Trieste", "Paper Moons over Vienna", "Salt and Starlight", "A Winter in Reykjavik", "Copper Valley", "The Clockmaker's Daughter", "Seven Bridges", "Under a Tin Sky")

        /** As predatarr makes it: for an address, and signed by nobody that a phone knows. */
        fun certificate(): HeldCertificate = HeldCertificate.Builder().commonName("predatarr").addSubjectAlternativeName("127.0.0.1").build()

        fun json(text: String, status: Int = 200): MockResponse = MockResponse.Builder().code(status).addHeader("Content-Type", "application/json").body(text).build()
        fun fault(status: Int, code: String, message: String) = json("""{"error":{"code":"$code","message":"$message","request_id":"r1"}}""", status)

        /** A made-up poster. */
        private fun picture(n: Int): MockResponse {
            val bitmap = Bitmap.createBitmap(200, 300, Bitmap.Config.ARGB_8888)
            val hue = (n * 47) % 360f
            Canvas(bitmap).drawRect(0f, 0f, 200f, 300f, Paint().apply { shader = LinearGradient(0f, 0f, 200f, 300f, Color.HSVToColor(floatArrayOf(hue, 0.5f, 0.75f)), Color.HSVToColor(floatArrayOf((hue + 50) % 360, 0.6f, 0.35f)), Shader.TileMode.CLAMP) })
            val bytes = ByteArrayOutputStream().also { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()
            return MockResponse.Builder().addHeader("Content-Type", "image/png").body(Buffer().write(bytes)).build()
        }

        private val movies = instance(1, "Movies", "radarr", 214, """"run":{"running":false,"syncing":false,"done":0,"total":0,"planned":0,"next_cycle_at":${NOW + 600},"next_sync_at":${NOW + 1800}},"paused_reason":null""")
        private val series = instance(2, "Series", "sonarr", 1630, """"run":{"running":false,"syncing":true,"phase":"episodes","done":40,"total":120,"planned":0}""")

        private fun instance(id: Int, name: String, kind: String, items: Int, more: String) =
            """{"id":$id,"name":"$name","kind":"$kind","enabled":true,"version":"5.9.1","items":$items,$more,"last_sync":{"at":${NOW - 900},"ok":true},"health":{"errors":0,"warnings":${id - 1},"first":${if (id == 2) "\"Indexers unavailable due to failures: Example indexer\"" else "null"},"gate":false},
            "hunt":{"schedule_open":true,"units_last_hour":4,"hourly_cap":20,"units_last_day":61,"daily_cap":200,"last_cycle_at":${NOW - 300}},"settings":{"queue_mode":"propose","queue_blocklist":true}}"""

        private val ITEM = """{"item":{"id":11,"instance_id":2,"instance_name":"Series","media":"episode","title":"The Lighthouse Keepers","season":2,"episode":4,"episode_title":"A Letter from the North","has_poster":true,"status":"violation","kinds":["audio","subtitle"],"hunt_state":"cooldown","attempts":3,"quality":"WEBDL-1080p"},
            "target":{"id":1,"name":"German or original with subtitles"},"warnings":["extras_not_imported"],"original_language":{"code":"swe"},
            "file":{"relative_path":"Season 02/The Lighthouse Keepers - S02E04 - A Letter from the North WEBDL-1080p.mkv","size":2147483648,"quality":{"name":"WEBDL-1080p","resolution":1080,"source":"webdl"},"cf_score":25,"file_id":9,"audio":[{"lang":"swe","raw":"Swedish"}],"embedded_subs":[{"lang":"eng","raw":"English"}],"external_subs":[]},
            "hunt":{"state":"cooldown","attempts":3,"last_searched_at":${NOW - 86400},"cooldown_until":${NOW + 172800},"empty_searches":1,"next_wait_secs":172800,"release":{"released_at":${NOW - 3600},"search_at":${NOW + 18000},"retry_until":${NOW + 104400},"retry_secs":7200}},
            "trace":{"accept":"fail","alternatives":[{"result":"fail","clauses":[{"clause":"audio","mode":"any_of","result":"fail","langs":[{"want":"deu","result":"fail"}]}]},{"result":"fail","clauses":[{"clause":"audio","mode":"any_of","result":"pass","langs":[{"want":"${'$'}original=swe","result":"pass"}]},{"clause":"subtitles","mode":"all_of","result":"fail","langs":[{"want":"deu","result":"fail"}]}]}],"quality":{"result":"pass","resolution":1080,"min_resolution":1080,"cutoff_not_met":false,"use_arr_cutoff":false}},
            "release_check":{"queued":false,"running":false,"takeable_until":${NOW + 900},"last":{"verdict":"fixable","total":18,"better":3,"grabbable":2,"checked_at":${NOW - 3600},"current":true,"unverifiable":0,"rejections":[],"best":{"title":"The.Lighthouse.Keepers.S02E04.GERMAN.DL.1080p.WEB.h264-GROUP","quality":"WEBDL-1080p","size":2362232012,"indexer":"Example indexer","languages":["German","Swedish"],"improves":["audio"],"rejected":false,"rejections":[],"custom_format_score":40}}}}"""

        private val PROPOSED = """[{"id":7,"action":"import","reason":"better_download","state":"proposed","title":"The.Lighthouse.Keepers.S02E04.GERMAN.DL.1080p.WEB.h264-GROUP","instance_id":2,"instance_name":"Series","created_at":${NOW - 1800},"updated_at":${NOW - 1800},"trigger":"auto","item_ids":[11],"queue_ids":[70],
            "detail":{"status":"completed","messages":["Not a quality revision upgrade for existing episode file(s)"],"waited_secs":1200,"files":[{"name":"lighthouse.s02e04.mkv","quality":"WEBDL-1080p","languages":["German","Swedish"],"size":2362232012,"items":["S02E04"],"selected":true,"verdict":{"decision":"better","improves":["audio_language"],"blocks":[]}}]}},
            {"id":8,"action":"remove","reason":"stalled","state":"proposed","title":"Paper.Moons.over.Vienna.2019.1080p.BluRay.x264-OTHER","instance_id":1,"instance_name":"Movies","created_at":${NOW - 7200},"updated_at":${NOW - 7200},"trigger":"auto","item_ids":[13],"queue_ids":[71],"detail":{"status":"warning","messages":["The download is stalled with no connections"]}}]"""

        private val PAST = """[{"id":5,"action":"import","reason":"better_download","state":"done","title":"Seven.Bridges.S01E03.1080p.WEB.h264-GROUP","instance_id":2,"instance_name":"Series","created_at":${NOW - 90000},"updated_at":${NOW - 90000},"detail":{}},{"id":4,"action":"remove","reason":"failed","state":"dismissed","title":"Copper.Valley.2016.1080p.WEB.H264-OTHER","instance_id":1,"instance_name":"Movies","created_at":${NOW - 190000},"updated_at":${NOW - 190000},"detail":{}},{"id":3,"action":"import","reason":"better_download","state":"failed","error":"instance_unreachable","title":"Under.a.Tin.Sky.2019.1080p.WEB.H264-OTHER","instance_id":1,"instance_name":"Movies","created_at":${NOW - 290000},"updated_at":${NOW - 290000},"detail":{}}]"""

        private val ENTRIES = """[{"instance_id":2,"queue_id":70,"instance_name":"Series","title":"The.Lighthouse.Keepers.S02E04.GERMAN.DL.1080p.WEB.h264-GROUP","class":"import_wait","status":"completed","first_seen_at":${NOW - 5000},"last_progress_at":${NOW - 3000},"no_progress":false,"left":false,"open_action":"proposed"},{"instance_id":1,"queue_id":72,"instance_name":"Movies","title":"A.Winter.in.Reykjavik.2015.1080p.BluRay.x264-GROUP","class":"healthy","status":"downloading","bytes_left":3221225472,"first_seen_at":${NOW - 5000},"last_progress_at":${NOW - 30},"no_progress":false,"left":false},{"instance_id":1,"queue_id":73,"instance_name":"Movies","title":"Salt.and.Starlight.2014.720p.HDTV.x264-OLD","class":"import_wait","status":"completed","note":"no_improvement","arr_block":"not_upgrade","first_seen_at":${NOW - 50000},"last_progress_at":${NOW - 40000},"no_progress":false,"left":false}]"""

        private val SERIES = """{"id":21,"media":"series","title":"The Lighthouse Keepers","year":2010,"instance_id":2,"instance_name":"Series","instance_kind":"sonarr","arr_id":1,"images":{"poster":"v1"},"file_count":4,"wanted_count":5,"size_on_disk":9663676416,"monitored":true,"overview":"Two sisters keep the last manned lighthouse of a northern coast, and write down what the sea brings them. Every winter one of them wants to leave, and every spring neither of them has gone. A quiet story about weather, letters and the people who read them.","genres":["Drama","Mystery"],"runtime":48,"studio":"Northern Pictures","original_language":"swe","quality_profile":{"id":4,"name":"HD, German"},"targets":[{"id":1,"name":"German or original with subtitles"}],"next_airing":${NOW + 260000},"ratings":[{"source":"tvdb","value":8.1}],"alternate_titles":[],"tags":[],"files":[],
            "seasons":[{"number":1,"episode_count":2,"file_count":2,"monitored":true,"size_on_disk":1,"total_episode_count":2},{"number":2,"episode_count":3,"file_count":2,"monitored":true,"size_on_disk":1,"total_episode_count":4}],
            "episodes":[{"item_id":14,"season":1,"episode":1,"title":"The First Lamp","air_date":${NOW - 9000000},"status":"ok","quality":"Bluray-1080p","monitored":true,"arr_id":1},{"item_id":15,"season":1,"episode":2,"title":"Fog","air_date":${NOW - 8000000},"status":"ok","quality":"Bluray-1080p","monitored":true,"arr_id":2},{"item_id":11,"season":2,"episode":4,"title":"A Letter from the North","air_date":${NOW - 700000},"status":"violation","quality":"WEBDL-1080p","monitored":true,"arr_id":3},{"item_id":16,"season":2,"episode":5,"title":"Low Tide","air_date":${NOW - 100000},"status":"missing","monitored":true,"arr_id":4},{"item_id":17,"season":2,"episode":6,"title":"The Ice","air_date":${NOW + 260000},"status":"excluded","monitored":true,"arr_id":5}]}"""

        private val MOVIE = """{"id":22,"media":"movie","title":"The Glass Harbour","year":2024,"instance_id":1,"instance_name":"Movies","instance_kind":"radarr","arr_id":2,"images":{"poster":"v1"},"file_count":1,"wanted_count":1,"size_on_disk":4294967296,"monitored":true,"overview":"A harbour town made of glass has to decide what it wants to see.","genres":["Drama"],"runtime":112,"item_id":12,"item_status":"violation","seasons":[],"episodes":[],"alternate_titles":[],"tags":[],"targets":[],"ratings":[],"files":[{"id":3,"quality":"HDTV-720p","relative_path":"The Glass Harbour (2024) HDTV-720p.mkv","size":4294967296,"video_codec":"x264","audio_codec":"AAC","audio_languages":"eng","languages":["English"],"subtitles":""}]}"""

        private val LOOKUP_MOVIE = """{"asked":1,"problems":[],"results":[{"kind":"movie","title":"The Glass Harbour","year":2024,"overview":"A harbour town made of glass.","poster":"https://example.org/a.jpg","tmdb_id":9001,"genres":[],"instances":[{"instance_id":1,"name":"Movies","arr_id":2,"library_id":22}]},{"kind":"movie","title":"The Glass Harbour Returns","year":2026,"overview":"It is still there.","poster":"https://example.org/bcd.jpg","tmdb_id":9002,"genres":[],"instances":[{"instance_id":1,"name":"Movies"}]}]}"""
        private val LOOKUP_SERIES = LOOKUP_MOVIE.replace("\"movie\"", "\"series\"").replace("tmdb_id", "tvdb_id").replace("\"instance_id\":1", "\"instance_id\":2")

        private val CANDIDATES = """{"items":[{"anilist_id":501,"catalog":"anime","title":"Moonlit Cartographers","format":"TV","has_cover":true,"start":{"year":2027,"month":1,"day":9},"genres":["Adventure","Fantasy"],"episodes":12,"studios":["Studio Paper"],"site_url":"https://example.org/501","decision":{"state":"proposed","plan":{"kind":"add_series","tvdb_id":1},"warnings":[]}},{"anilist_id":502,"catalog":"movies","title":"The Orchard at Night","format":"MOVIE","has_cover":false,"start":{"year":2027,"month":2},"genres":["Drama"],"studios":[],"decision":{"state":"proposed","plan":{"kind":"add_movie","tmdb_id":2},"warnings":[]}}]}"""

        private val HUNTS = """[{"id":31,"command":"EpisodeSearch","state":"completed","instance_name":"Series","instance_id":2,"trigger":"auto","created_at":${NOW - 1200},"item_count":2,"items":[{"id":11,"title":"The Lighthouse Keepers","season":2,"episode":4}],"outcome":{"items":2,"grabbed":1,"imported":1,"still_violating":1}},{"id":30,"command":"MoviesSearch","state":"dispatched","instance_name":"Movies","instance_id":1,"trigger":"manual","created_at":${NOW - 2400},"item_count":1,"items":[{"id":12,"title":"The Glass Harbour"}],"outcome":{}},{"id":29,"command":"SeasonSearch","state":"failed","instance_name":"Series","instance_id":2,"trigger":"manual","created_at":${NOW - 90000},"item_count":8,"season":1,"items":[{"id":14,"title":"Night Train to Trieste","season":1,"episode":1}],"outcome":{"error":"instance_unreachable"}}]"""
    }
}
