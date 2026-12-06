package dev.featheros.client

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.mutableStateOf
import dev.featheros.client.network.FeatherApiClient
import dev.featheros.client.security.TokenStore
import dev.featheros.client.ui.theme.FeatherTheme
import dev.featheros.client.ui.v3.FeatherApp
import dev.featheros.client.widget.StatusWidget

class MainActivity : ComponentActivity() {
    /** Tab asked for by the home-screen widget, if any. */
    private val requestedTab = mutableStateOf<String?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        requestedTab.value = intent?.getStringExtra(StatusWidget.EXTRA_TAB)
        val store = TokenStore(this)
        dev.featheros.client.ui.theme.AppTheme.load(store)
        // "Remember me" off: start signed out each time the app is opened fresh.
        if (savedInstanceState == null && !store.getFlag(dev.featheros.client.ui.v3.REMEMBER, true) && store.isPaired()) store.clearToken()
        val api = FeatherApiClient()
        // Keep the automatic photo backups armed (off the main thread).
        val appContext = applicationContext
        Thread { runCatching { dev.featheros.client.workers.MediaBackupWorker.restore(appContext) } }.start()

        setContent {
            FeatherTheme(dark = dev.featheros.client.ui.theme.AppTheme.isDark()) {
                FeatherApp(store, api, requestedTab.value)
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        intent.getStringExtra(StatusWidget.EXTRA_TAB)?.let { requestedTab.value = it }
    }
}
