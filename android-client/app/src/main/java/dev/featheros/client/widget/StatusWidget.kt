package dev.featheros.client.widget

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.widget.RemoteViews
import dev.featheros.client.MainActivity
import dev.featheros.client.R
import dev.featheros.client.network.FeatherApiClient
import dev.featheros.client.network.RouteKind
import dev.featheros.client.network.ServerDiscovery
import dev.featheros.client.network.TelemetrySnapshot
import dev.featheros.client.security.TokenStore
import kotlin.math.roundToInt

/** Home-screen widget: the server's name, online state, CPU/memory, and a PeerDrop button. */
class StatusWidgetProvider : AppWidgetProvider() {
    override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) {
        StatusWidget.render(context, manager, ids)
    }
}

object StatusWidget {
    private const val KEY_ONLINE = "widget_online"
    private const val KEY_LINE = "widget_line"
    const val EXTRA_TAB = "feather_tab"

    /** Saves the latest status and redraws every placed widget. */
    fun publish(context: Context, online: Boolean, snap: TelemetrySnapshot?) {
        val store = TokenStore(context)
        store.setFlag(KEY_ONLINE, online)
        store.setText(KEY_LINE, snap?.let(::summary))
        redraw(context)
    }

    /** Resolves the server and publishes its state (used by the background worker). */
    suspend fun refresh(context: Context, api: FeatherApiClient = FeatherApiClient()) {
        if (!hasWidgets(context)) return
        val store = TokenStore(context)
        val token = store.loadToken() ?: return redraw(context)
        val profile = store.getProfile()
        val ep = ServerDiscovery.resolve(context, api, store)
        if (ep.routeKind == RouteKind.OFFLINE || ep.url.isBlank()) return publish(context, false, null)
        publish(context, true, api.fetchSnapshot(ep.url, token).getOrNull())
    }

    fun redraw(context: Context) {
        val manager = AppWidgetManager.getInstance(context)
        val ids = manager.getAppWidgetIds(ComponentName(context, StatusWidgetProvider::class.java))
        if (ids.isNotEmpty()) render(context, manager, ids)
    }

    private fun hasWidgets(context: Context): Boolean =
        AppWidgetManager.getInstance(context).getAppWidgetIds(ComponentName(context, StatusWidgetProvider::class.java)).isNotEmpty()

    private fun summary(s: TelemetrySnapshot): String {
        val mem = if (s.memory.total > 0) (s.memory.used * 100.0 / s.memory.total).roundToInt() else 0
        return "CPU ${s.cpu.usage.roundToInt()}% · Memory $mem%"
    }

    fun render(context: Context, manager: AppWidgetManager, ids: IntArray) {
        val store = TokenStore(context)
        val paired = store.isPaired()
        val online = paired && store.getFlag(KEY_ONLINE, false)
        val views = RemoteViews(context.packageName, R.layout.widget_status).apply {
            setTextViewText(R.id.widget_name, if (paired) store.getProfile().serverName else context.getString(R.string.app_name))
            setImageViewResource(R.id.widget_dot, if (online) R.drawable.widget_dot_on else R.drawable.widget_dot_off)
            setTextViewText(
                R.id.widget_state,
                context.getString(if (online) R.string.widget_online else if (paired) R.string.widget_offline else R.string.widget_unknown),
            )
            setTextViewText(
                R.id.widget_line,
                when {
                    !paired -> context.getString(R.string.widget_open_app)
                    online -> store.getText(KEY_LINE) ?: context.getString(R.string.widget_online)
                    else -> "Can't reach the server"
                },
            )
            setOnClickPendingIntent(R.id.widget_root, open(context, null, 0))
            setOnClickPendingIntent(R.id.widget_peerdrop, open(context, "peerdrop", 1))
        }
        manager.updateAppWidget(ids, views)
    }

    private fun open(context: Context, tab: String?, request: Int): PendingIntent {
        val intent = Intent(context, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            .apply { if (tab != null) putExtra(EXTRA_TAB, tab) }
        return PendingIntent.getActivity(context, request, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
    }
}
