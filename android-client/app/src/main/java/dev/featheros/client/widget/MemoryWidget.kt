package dev.featheros.client.widget

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.graphics.BitmapFactory
import android.widget.RemoteViews
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import com.google.gson.Gson
import com.google.gson.JsonArray
import dev.featheros.client.MainActivity
import dev.featheros.client.R
import dev.featheros.client.network.FeatherApiClient
import dev.featheros.client.network.MediaApi
import dev.featheros.client.network.RouteKind
import dev.featheros.client.network.ServerDiscovery
import dev.featheros.client.security.TokenStore
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.Request
import java.time.LocalDate
import java.util.concurrent.TimeUnit

/** "On this day" home-screen widget: one photo from this day in past years (Gallery's Memories). */
class MemoryWidgetProvider : AppWidgetProvider() {
    override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) {
        MemoryWidget.refreshSoon(context)
        MemoryWidget.schedule(context)
    }

    override fun onDisabled(context: Context) {
        WorkManager.getInstance(context).cancelUniqueWork(MemoryWidget.PERIODIC)
    }
}

object MemoryWidget {
    const val PERIODIC = "feather_memory_widget"

    fun schedule(context: Context) {
        val req = PeriodicWorkRequestBuilder<MemoryWorker>(6, TimeUnit.HOURS)
            .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
            .build()
        WorkManager.getInstance(context).enqueueUniquePeriodicWork(PERIODIC, ExistingPeriodicWorkPolicy.KEEP, req)
    }

    fun refreshSoon(context: Context) {
        WorkManager.getInstance(context).enqueueUniqueWork(
            "feather_memory_widget_now",
            ExistingWorkPolicy.REPLACE,
            OneTimeWorkRequestBuilder<MemoryWorker>().setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build()).build(),
        )
    }

    fun ids(context: Context): IntArray =
        AppWidgetManager.getInstance(context).getAppWidgetIds(ComponentName(context, MemoryWidgetProvider::class.java))
}

class MemoryWorker(appContext: Context, params: WorkerParameters) : CoroutineWorker(appContext, params) {
    override suspend fun doWork(): Result {
        val ctx = applicationContext
        val ids = MemoryWidget.ids(ctx)
        if (ids.isEmpty()) return Result.success()
        val store = TokenStore(ctx)
        val token = store.loadToken() ?: return draw(ctx, ids, null, "Sign in to Feather", null)
        val ep = ServerDiscovery.resolve(ctx, FeatherApiClient(), store)
        if (ep.routeKind == RouteKind.OFFLINE || ep.url.isBlank()) return Result.retry()
        val http = FeatherApiClient.defaultHttpClient()
        val memories = withContext(Dispatchers.IO) {
            runCatching {
                val req = Request.Builder().url("${ep.url.trimEnd('/')}/api/v1/media/gallery/memories?today=${LocalDate.now()}")
                    .header("Authorization", "Bearer $token").build()
                http.newCall(req).execute().use { r -> if (r.isSuccessful) Gson().fromJson(r.body?.string(), JsonArray::class.java) else null }
            }.getOrNull()
        }
        val memory = memories?.map { it.asJsonObject }?.firstOrNull { it["kind"].asString == "on_this_day" && it["items"].asJsonArray.size() > 0 }
            ?: return draw(ctx, ids, null, "On this day", "No photos from this day in past years yet")
        val items = memory["items"].asJsonArray.map { it.asJsonObject }
        // A different photo each refresh, the same one all day long between refreshes.
        val pick = items[((System.currentTimeMillis() / (6 * 3600_000)) % items.size).toInt()]
        val api = MediaApi()
        val link = runCatching { api.linkToken(ep.url, token) }.getOrNull() ?: return Result.retry()
        val url = api.url(ep.url, link, "/gallery/items/${pick["id"].asLong}/thumb?size=preview")
        val bitmap = withContext(Dispatchers.IO) {
            runCatching {
                http.newCall(Request.Builder().url(url).build()).execute().use { r -> r.body?.bytes()?.let { BitmapFactory.decodeByteArray(it, 0, it.size) } }
            }.getOrNull()
        }
        return draw(ctx, ids, bitmap, memory["title"].asString, memory["subtitle"].asString)
    }

    private fun draw(ctx: Context, ids: IntArray, bitmap: android.graphics.Bitmap?, title: String, subtitle: String?): Result {
        val open = PendingIntent.getActivity(
            ctx, 7, Intent(ctx, MainActivity::class.java).putExtra(StatusWidget.EXTRA_TAB, "photos").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val views = RemoteViews(ctx.packageName, R.layout.widget_memory).apply {
            if (bitmap != null) setImageViewBitmap(R.id.memory_photo, bitmap)
            setTextViewText(R.id.memory_title, title)
            setTextViewText(R.id.memory_subtitle, subtitle ?: "")
            setOnClickPendingIntent(R.id.memory_root, open)
        }
        AppWidgetManager.getInstance(ctx).updateAppWidget(ids, views)
        return Result.success()
    }
}
