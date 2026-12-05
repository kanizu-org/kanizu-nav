package dev.kanizu.nav

import android.app.Application
import android.content.Context
import android.provider.Settings
import android.util.Log
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.KnzMap
import dev.kanizu.nav.core.KnzPackage
import dev.kanizu.nav.core.KnzSession
import dev.kanizu.nav.core.LabelCatalog
import dev.kanizu.nav.core.LabelInfo
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.core.Verify
import dev.kanizu.nav.map.MapHost
import dev.kanizu.nav.state.StationController
import dev.kanizu.nav.ui.PackageEntry
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.util.Locale

/**
 * Owns the native handles of the station on show — package, session, map —
 * and the [MapHost] that draws it. A package switch builds the new set off the
 * main thread (opening verifies every byte, and the map decodes the meshes),
 * then swaps it in on the main thread and frees the old one there.
 */
class StationViewModel(app: Application) : AndroidViewModel(app) {
    val mapHost = MapHost()

    private class Loaded(val entry: PackageEntry, val pkg: KnzPackage, val session: KnzSession, val map: KnzMap, val catalog: List<LabelInfo>, val controller: StationController)

    private var loaded: Loaded? = null

    private val _controller = MutableStateFlow<StationController?>(null)
    val controller: StateFlow<StationController?> = _controller

    private val _catalog = MutableStateFlow<List<LabelInfo>>(emptyList())
    val catalog: StateFlow<List<LabelInfo>> = _catalog

    private val _packages = MutableStateFlow<List<PackageEntry>>(emptyList())
    val packages: StateFlow<List<PackageEntry>> = _packages

    private val _current = MutableStateFlow<PackageEntry?>(null)
    val current: StateFlow<PackageEntry?> = _current

    private val _error = MutableStateFlow<String?>(null)
    val error: StateFlow<String?> = _error

    val abiVersion: Int by lazy { KnzPackage.abiVersion }

    private var lang = if (Locale.getDefault().language == "ja") Lang.Ja else Lang.En

    init {
        mapHost.onError = { _error.value = it.message }
        viewModelScope.launch {
            val entries = withContext(Dispatchers.IO) { Packages.list(getApplication()) }
            _packages.value = entries
            entries.firstOrNull()?.let { open(it) }
        }
    }

    fun refreshPackages() {
        viewModelScope.launch { _packages.value = withContext(Dispatchers.IO) { Packages.list(getApplication()) } }
    }

    fun setLang(next: Lang) {
        lang = next
        _controller.value?.setLang(next)
    }

    fun open(entry: PackageEntry) {
        viewModelScope.launch {
            val next = runCatching { withContext(Dispatchers.Default) { build(entry) } }
                .onFailure { Log.e(TAG, "cannot open ${entry.title}", it) }
                .getOrElse {
                    _error.value = it.message
                    return@launch
                }
            val old = loaded
            loaded = next
            // The old map is detached and freed by the host before anything of the old set goes.
            mapHost.setMap(next.map)
            old?.let {
                it.session.close()
                it.pkg.close()
            }
            _catalog.value = next.catalog
            _current.value = entry
            _error.value = null
            _controller.value = next.controller
        }
    }

    private fun build(entry: PackageEntry): Loaded {
        val pkg = KnzPackage.open(entry.file, Verify.Full)
        var session: KnzSession? = null
        var map: KnzMap? = null
        try {
            session = KnzSession(pkg)
            map = KnzMap(pkg, session)
            val info = KnzJson.decodeFromString<PackageInfo>(pkg.describe("info"))
            val pois = KnzJson.decodeFromString<List<Poi>>(pkg.describe("pois"))
            val catalog = KnzJson.decodeFromString<LabelCatalog>(map.call("map.labels_catalog", "")).labels
            if (reducedMotion(getApplication())) map.call("map.set_reduced_motion", """{"reduced":true}""")
            val controller = StationController(session).also {
                it.map = map
                it.load(info, pois, lang)
            }
            return Loaded(entry, pkg, session, map, catalog, controller)
        } catch (e: Throwable) {
            map?.close()
            session?.close()
            pkg.close()
            throw e
        }
    }

    override fun onCleared() {
        mapHost.release()
        loaded?.let {
            it.session.close()
            it.pkg.close()
        }
        loaded = null
    }

    private fun reducedMotion(context: Context): Boolean =
        Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f

    companion object {
        private const val TAG = "StationViewModel"
    }
}

/** Where `.knznav` packages come from. */
object Packages {
    private const val FIXTURES = "fixtures"

    /** The bundled synthetic fixtures first, then whatever was pushed to the app's external files folder. */
    fun list(context: Context): List<PackageEntry> {
        val bundled = installBundled(context).map { PackageEntry(it, bundled = true) }
        val pushed = context.getExternalFilesDir(null)
            ?.listFiles { f -> f.isFile && f.extension == "knznav" }
            ?.sortedBy { it.name }
            ?.map { PackageEntry(it, bundled = false) }
            .orEmpty()
        return bundled + pushed
    }

    /**
     * Copies the fixtures out of the APK (a package is memory-mapped from a
     * file), replacing any copy not stamped with the installed APK's update time.
     */
    private fun installBundled(context: Context): List<File> {
        val names = context.assets.list(FIXTURES).orEmpty().filter { it.endsWith(".knznav") }.sorted()
        val dir = File(context.filesDir, FIXTURES).apply { mkdirs() }
        val installed = context.packageManager.getPackageInfo(context.packageName, 0).lastUpdateTime
        return names.map { name ->
            val target = File(dir, name)
            if (!target.exists() || target.lastModified() != installed) {
                // A unique temp file and an atomic move keep concurrent refreshes from tripping over each other.
                val tmp = File.createTempFile(name, ".tmp", dir)
                try {
                    context.assets.open("$FIXTURES/$name").use { input -> tmp.outputStream().use { input.copyTo(it) } }
                    // Stamp the copy with the APK's install time so clock changes can't cause recopies or stale copies.
                    tmp.setLastModified(installed)
                    Files.move(tmp.toPath(), target.toPath(), StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE)
                } finally {
                    tmp.delete()
                }
            }
            target
        }
    }
}
