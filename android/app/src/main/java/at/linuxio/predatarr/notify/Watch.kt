package at.linuxio.predatarr.notify

import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context
import at.linuxio.predatarr.App
import at.linuxio.predatarr.data.Action
import at.linuxio.predatarr.data.Api
import at.linuxio.predatarr.data.gen.DiscoveryStatus
import at.linuxio.predatarr.data.Problem
import at.linuxio.predatarr.data.Settings
import at.linuxio.predatarr.data.Told
import at.linuxio.predatarr.ui.titled
import at.linuxio.predatarr.ui.why
import java.io.IOException
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/** One notification. */
data class Notice(val tag: String, val title: String, val text: String)

/** What the server has now, as far as somebody wants to be told. */
data class Now(val downloads: List<Action>?, val problems: List<Problem>?, val upcoming: Int?)

suspend fun look(api: Api, settings: Settings) = Now(
    if (settings.watchDownloads) api.get<List<Action>>("queue/actions", "state" to "proposed", "limit" to 100) else null,
    if (settings.watchProblems) api.get<List<Problem>>("system/problems") else null,
    if (settings.watchUpcoming) api.get<DiscoveryStatus>("discovery/status").counts["proposed"]?.toInt() ?: 0 else null,
)

private val Problem.id get() = "$kind ${subject.orEmpty()} ${detail.orEmpty()}"

/** What has not been told yet, and what is told once that is. */
fun Now.news(told: Told): Pair<List<Notice>, Told> {
    val notices = mutableListOf<Notice>()
    val fresh = downloads.orEmpty().filter { it.id > told.download }
    if (fresh.isNotEmpty()) notices += Notice(DOWNLOADS, if (fresh.size == 1) "A download to review" else "${fresh.size} downloads to review", fresh.first().title + if (fresh.size > 1) " and more" else "")
    val wrong = problems.orEmpty().filter { it.id !in told.problems }
    for (problem in wrong.take(3)) notices += Notice("$PROBLEMS-${problem.id}", problem.titled(), problem.why() ?: "Predatarr needs attention.")
    val more = (upcoming ?: 0) - told.upcoming
    if (more > 0) notices += Notice(UPCOMING, if (more == 1) "An upcoming title to review" else "$more upcoming titles to review", "Approve or reject what predatarr has found.")
    return notices to Told(
        maxOf(told.download, downloads.orEmpty().maxOfOrNull { it.id } ?: 0),
        problems?.map { it.id }?.toSet() ?: told.problems,
        upcoming ?: told.upcoming,
    )
}

const val DOWNLOADS = "downloads"
const val PROBLEMS = "problems"
const val UPCOMING = "upcoming"

/** Asks the server now and then. There is no service in between that could wake the phone, so it is not at once. */
class WatchJob : JobService() {
    private var work: Job? = null

    override fun onStartJob(params: JobParameters): Boolean {
        val app = application as App
        work = app.scope.launch {
            try {
                app.watch()
            } catch (_: IOException) {
                // not at home, or the server is off: the next time will do
            }
            jobFinished(params, false)
        }
        return true
    }

    override fun onStopJob(params: JobParameters): Boolean {
        work?.cancel()
        return false
    }

    companion object {
        private const val ID = 1

        /** Begins or ends it, after a choice in the settings and whenever the app starts. */
        fun arrange(context: Context, on: Boolean) {
            val jobs = context.getSystemService(JobScheduler::class.java)
            if (!on) return jobs.cancel(ID)
            if (jobs.getPendingJob(ID) != null) return
            jobs.schedule(
                JobInfo.Builder(ID, ComponentName(context, WatchJob::class.java)).setPeriodic(30 * 60_000L)
                    .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY).setPersisted(true).build(),
            )
        }
    }
}

/** Tells what is new. With [quietly] it only remembers it, because somebody is looking at it just now: at what [settings] still ask for. */
suspend fun App.watch(quietly: Boolean = false, settings: Settings = store.settings.value) {
    val api = home.value?.api ?: return
    if (!settings.watch) return
    val now = look(api, settings)
    val (notices, told) = now.news(store.told)
    store.told { told }
    if (!quietly) notices.forEach(this.notices::show)
}
