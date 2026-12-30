package at.linuxio.predatarr.ui

import androidx.compose.ui.graphics.vector.ImageVector

/** The apps Predatarr works with, and what each calls the things in its library: web/src/lib/apps.ts. */
class App(
    val name: String,
    /** In the list of kinds: two of them are called Whisparr. */
    val choice: String,
    /** One thing it searches for, and several. */
    val item: String, val items: String,
    /** What holds them, and several. A film is held by nothing. */
    val title: String, val titles: String,
    /** Where its indexers file its releases. */
    val categories: String,
    val icon: ImageVector,
)

val APPS = mapOf(
    "radarr" to App("Radarr", "Radarr (films)", "movie", "movies", "movie", "movies", "the 2000s", Icons.Film),
    "sonarr" to App("Sonarr", "Sonarr (series)", "episode", "episodes", "series", "series", "the 5000s", Icons.Tv),
    "lidarr" to App("Lidarr", "Lidarr (music)", "album", "albums", "artist", "artists", "the 3000s", Icons.Music),
    "readarr" to App("Readarr", "Readarr (books)", "book", "books", "author", "authors", "the 7000s, 3030 (audiobooks) and 8010", Icons.Book),
    "chaptarr" to App("Chaptarr", "Chaptarr (books)", "book", "books", "author", "authors", "the 7000s, 3030 (audiobooks) and 8010", Icons.Book),
    "whisparr" to App("Whisparr", "Whisparr 2", "scene", "scenes", "site", "sites", "the 6000s", Icons.Tv),
    "whisparr_v3" to App("Whisparr", "Whisparr 3", "movie", "movies", "movie", "movies", "the 6000s", Icons.Film),
)

/** The app of a kind. One that is not known yet reads as Sonarr's shape. */
fun appOf(kind: String?): App = APPS[kind] ?: APPS.getValue("sonarr")

/** The app of a title or an item, whose instance may not be loaded yet. */
fun appOf(kind: String?, media: String): App = appOf(kind ?: if (media == "movie") "radarr" else "sonarr")

fun app(kind: String) = appOf(kind).name

fun isMovies(kind: String?) = kind == "radarr" || kind == "whisparr_v3"

/** Music or books: no languages, no seasons, no numbers. */
fun isWorks(kind: String?) = kind == "lidarr" || kind == "readarr" || kind == "chaptarr"

/** Radarr or Sonarr: what works by the names of releases or by languages is for these two. */
fun isMain(kind: String?) = kind == "radarr" || kind == "sonarr"

/** Its items come in seasons (Whisparr 2: years) that one search can ask for. */
fun hasSeasons(kind: String?) = kind == "sonarr" || kind == "whisparr"

/** Whether something that is there [only] for some kinds does anything for this one. */
fun fits(only: String?, kind: String?) = when (only) {
    null -> true
    "main" -> isMain(kind)
    "seasons" -> hasSeasons(kind)
    "video" -> !isWorks(kind)
    else -> only == kind
}

/** "movies, series and artists": what the apps of these kinds call their titles or items, each word once. */
fun wordsOf(kinds: Collection<String>, word: (App) -> String): String {
    val words = APPS.filterKeys { it in kinds }.values.map(word).distinct()
    return if (words.size < 2) words.firstOrNull().orEmpty() else "${words.dropLast(1).joinToString(", ")} and ${words.last()}"
}

/** What a season is called. Whisparr numbers the seasons of a site by the year. */
fun season(number: Int?) = if (number == 0) "Specials" else if (number != null && number > 1900) "$number" else "Season ${number ?: "?"}"
