package nl.leon.food

import android.Manifest
import android.app.AlarmManager
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.media.RingtoneManager
import android.os.Build
import android.widget.RemoteViews
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.io.IOException
import java.time.LocalDate
import java.time.LocalTime
import java.time.ZoneId
import java.util.concurrent.TimeUnit

class SyncWorker(c: Context, p: WorkerParameters) : CoroutineWorker(c, p) {
    override suspend fun doWork(): Result {
        val r = applicationContext.repo
        if (!r.loggedIn()) return Result.success()
        return try {
            r.sync()
            if (inputData.getBoolean("poll", false)) r.poll()
            Result.success()
        } catch (e: ApiError) { if (e.code == 401) Result.failure() else Result.retry() } catch (e: IOException) { Result.retry() }
    }
    companion object {
        private val net = Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build()
        // Vervangen: een nieuwe actie of het openen van de app breekt door een lange wachttijd heen. Dubbel versturen kan geen kwaad.
        fun now(c: Context) = WorkManager.getInstance(c).enqueueUniqueWork("sync", ExistingWorkPolicy.REPLACE,
            OneTimeWorkRequestBuilder<SyncWorker>().setConstraints(net).setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 10, TimeUnit.SECONDS).build())
        fun periodic(c: Context) = WorkManager.getInstance(c).enqueueUniquePeriodicWork("ronde", ExistingPeriodicWorkPolicy.KEEP,
            PeriodicWorkRequestBuilder<SyncWorker>(15, TimeUnit.MINUTES).setConstraints(net).setInputData(androidx.work.workDataOf("poll" to true)).build())
    }
}

object Notify {
    fun channels(c: Context) {
        val m = c.getSystemService(NotificationManager::class.java)
        m.createNotificationChannel(NotificationChannel("plan", "Weekplan en voorbereiding", NotificationManager.IMPORTANCE_DEFAULT))
        m.createNotificationChannel(NotificationChannel("koken", "Beginnen met koken", NotificationManager.IMPORTANCE_HIGH))
        m.createNotificationChannel(NotificationChannel("timer", "Kooktimers", NotificationManager.IMPORTANCE_HIGH).apply {
            enableVibration(true)
            setSound(RingtoneManager.getDefaultUri(RingtoneManager.TYPE_ALARM), AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ALARM).build())
        })
    }
    fun open(c: Context, tab: String): PendingIntent = PendingIntent.getActivity(c, tab.hashCode(), Intent(c, MainActivity::class.java).putExtra("tab", tab).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    fun show(c: Context, id: Int, title: String, body: String, channel: String = "plan", tab: String = "week") {
        if (Build.VERSION.SDK_INT >= 33 && ContextCompat.checkSelfPermission(c, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) return
        NotificationManagerCompat.from(c).notify(id, NotificationCompat.Builder(c, channel).setSmallIcon(R.drawable.ic_melding).setContentTitle(title).setContentText(body)
            .setStyle(NotificationCompat.BigTextStyle().bigText(body)).setAutoCancel(true).setContentIntent(open(c, tab))
            .setCategory(if (channel == "timer") NotificationCompat.CATEGORY_ALARM else NotificationCompat.CATEGORY_REMINDER).build())
    }
}

object Alarms {
    private fun intent(c: Context, key: String, i: Intent) = PendingIntent.getBroadcast(c, key.hashCode(), i.setClass(c, AlarmReceiver::class.java).setAction(key), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    private fun set(c: Context, at: Long, p: PendingIntent) {
        val m = c.getSystemService(AlarmManager::class.java)
        if (Build.VERSION.SDK_INT < 31 || m.canScheduleExactAlarms()) m.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, p) else m.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, p)
    }
    fun timer(c: Context, t: CookTimer) = set(c, t.endsAt, intent(c, "timer:${t.id}", Intent().putExtra("timer", t.id).putExtra("label", t.label)))
    fun cancelTimer(c: Context, id: Long) = c.getSystemService(AlarmManager::class.java).cancel(intent(c, "timer:$id", Intent()))

    /** Seintje bij het berekende begin van het koken. Alleen als dit account meldingen aan heeft. */
    fun cooking(c: Context, week: JSONObject) {
        val z = ZoneId.of("Europe/Amsterdam")
        for (n in 0L..7L) {
            val date = LocalDate.now(z).plusDays(n).toString()
            val d = View.dinner(week, date)
            val at = d?.let { View.start(it) }?.let { runCatching { LocalDate.parse(date).atTime(LocalTime.parse(it)).atZone(z).toInstant().toEpochMilli() }.getOrNull() }
            val p = intent(c, "koken:$n", Intent().putExtra("cook", d?.s("name") ?: "").putExtra("date", date))
            if (at != null && at > System.currentTimeMillis() && c.repo.notifies()) set(c, at, p) else c.getSystemService(AlarmManager::class.java).cancel(p)
        }
    }
}

private fun BroadcastReceiver.work(f: suspend () -> Unit) { val r = goAsync(); CoroutineScope(Dispatchers.IO).launch { try { f() } finally { r.finish() } } }

class AlarmReceiver : BroadcastReceiver() {
    override fun onReceive(c: Context, i: Intent) = work {
        val id = i.getLongExtra("timer", 0)
        if (id > 0) {
            c.repo.dao.ring(id)
            Notify.show(c, "timer:$id".hashCode(), "Timer klaar", i.getStringExtra("label") ?: "", "timer", "kook")
        } else {
            val dish = i.getStringExtra("cook") ?: ""
            val date = i.getStringExtra("date") ?: ""
            val w = c.repo.now()
            // Bij het afgaan opnieuw controleren: het menu kan intussen zijn veranderd.
            val d = w?.let { View.dinner(it, date) }
            if (d != null && d.s("name") == dish && c.repo.notifies() && !View.cooked(w, date, d.s("recipe_id"))) Notify.show(c, "koken".hashCode(), "Tijd om te beginnen", "$dish, ${d.l("minutes")} minuten.", "koken", "vandaag")
        }
    }
}

class BootReceiver : BroadcastReceiver() {
    override fun onReceive(c: Context, i: Intent) = work {
        c.repo.dao.timers().filter { !it.rung }.forEach { Alarms.timer(c, it) }
        c.repo.now()?.let { Alarms.cooking(c, it) }
        TodayWidget.refresh(c)
    }
}

class TodayWidget : AppWidgetProvider() {
    override fun onUpdate(c: Context, m: AppWidgetManager, ids: IntArray) = work { draw(c, m, ids) }
    companion object {
        suspend fun refresh(c: Context) { val m = AppWidgetManager.getInstance(c); draw(c, m, m.getAppWidgetIds(ComponentName(c, TodayWidget::class.java))) }
        private suspend fun draw(c: Context, m: AppWidgetManager, ids: IntArray) {
            if (ids.isEmpty()) return
            val w = c.repo.now()
            val d = w?.let { View.dinner(it, Repo.today()) }
            val low = c.repo.dao.cache("stock")?.let { JSONObject(it.json).a("lots") }?.filter { !it.isNull("days_left") && it.l("days_left") <= 2 || it.o("lot")!!.let { l -> l.l("qty") * 4 <= l.l("pack_size") } }?.map { it.o("lot")!!.s("name") }?.distinct()?.take(4) ?: emptyList()
            val v = RemoteViews(c.packageName, R.layout.widget)
            v.setTextViewText(R.id.w_top, d?.let { View.start(it) }?.let { "Begin om $it" } ?: "Vandaag")
            v.setTextViewText(R.id.w_dish, d?.s("name") ?: "Geen gerecht gepland")
            v.setTextViewText(R.id.w_low, if (low.isEmpty()) "" else "Bijna op: " + low.joinToString(", "))
            v.setOnClickPendingIntent(R.id.w, Notify.open(c, "vandaag"))
            v.setOnClickPendingIntent(R.id.w_low, Notify.open(c, "voorraad"))
            m.updateAppWidget(ids, v)
        }
    }
}
