package dev.kanizu.nav

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.lightColorScheme
import dev.kanizu.nav.ui.SnColor
import dev.kanizu.nav.ui.StaNaviApp

class MainActivity : ComponentActivity() {
    private val vm: StationViewModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        if (savedInstanceState == null) {
            intent?.dataString?.let { vm.handleIncomingAnchorUrl(it) }
        }
        setContent {
            MaterialTheme(
                colorScheme = lightColorScheme(
                    primary = SnColor.brand,
                    onPrimary = SnColor.onAccent,
                    background = SnColor.paper,
                    surface = SnColor.surface,
                    onSurface = SnColor.ink,
                ),
            ) {
                StaNaviApp(vm)
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        intent.dataString?.let { vm.handleIncomingAnchorUrl(it) }
    }

    override fun onResume() {
        super.onResume()
        vm.onHostResume()
        // Pick up packages pushed with adb while the app was away.
        vm.refreshPackages()
    }

    override fun onPause() {
        // Returns once the GPU is idle: nothing is drawn while the app is not in front.
        vm.onHostPause()
        super.onPause()
    }

    override fun onStop() {
        vm.onHostStop()
        super.onStop()
    }

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        vm.onHostTrimMemory(level)
    }

    @Suppress("DEPRECATION")
    override fun onLowMemory() {
        super.onLowMemory()
        vm.onHostLowMemory()
    }
}
