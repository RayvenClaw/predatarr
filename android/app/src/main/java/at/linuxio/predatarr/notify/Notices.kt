package at.linuxio.predatarr.notify

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import at.linuxio.predatarr.MainActivity
import at.linuxio.predatarr.R

/** Shows notifications, each kind on a channel of its own that can be silenced in the phone's settings. */
class Notices(private val context: Context) {
    private val manager = NotificationManagerCompat.from(context)

    init {
        for ((id, name) in listOf(DOWNLOADS to "Downloads to review", PROBLEMS to "Problems", UPCOMING to "Upcoming titles to review"))
            manager.createNotificationChannel(NotificationChannel(id, name, NotificationManager.IMPORTANCE_DEFAULT))
    }

    fun allowed() = manager.areNotificationsEnabled() &&
        (Build.VERSION.SDK_INT < 33 || context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED)

    fun show(notice: Notice) {
        val channel = notice.tag.substringBefore('-')
        val open = PendingIntent.getActivity(
            context, 0, Intent(context, MainActivity::class.java).setAction("${MainActivity.OPEN}$channel").setFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val built = NotificationCompat.Builder(context, channel).setSmallIcon(R.drawable.notification).setColor(0xff0b6e6a.toInt())
            .setContentTitle(notice.title).setContentText(notice.text).setStyle(NotificationCompat.BigTextStyle().bigText(notice.text))
            .setContentIntent(open).setAutoCancel(true).setVisibility(NotificationCompat.VISIBILITY_PRIVATE).build()
        // the permission can be taken away at any time
        try {
            manager.notify(notice.tag, 0, built)
        } catch (_: SecurityException) {
        }
    }

    fun clear() = manager.cancelAll()
}
