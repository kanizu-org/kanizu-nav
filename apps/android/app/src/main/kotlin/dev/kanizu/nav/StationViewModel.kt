package dev.kanizu.nav

import android.app.Application
import android.content.Context
import android.graphics.Bitmap
import android.net.Uri
import android.provider.OpenableColumns
import android.provider.Settings
import android.util.Log
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import dev.kanizu.nav.core.JsonCaller
import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.KnzMap
import dev.kanizu.nav.core.KnzPackage
import dev.kanizu.nav.core.KnzSession
import dev.kanizu.nav.core.LabelCatalog
import dev.kanizu.nav.core.LabelInfo
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.guidance.AnnouncePriority
import dev.kanizu.nav.guidance.GuidanceHaptics
import dev.kanizu.nav.guidance.GuidanceSpeaker
import dev.kanizu.nav.guidance.VoicePreference
import dev.kanizu.nav.map.BuildingLogoCache
import dev.kanizu.nav.map.GpuBackendPrefs
import dev.kanizu.nav.map.LabelBitmapCache
import dev.kanizu.nav.map.MapHost
import dev.kanizu.nav.map.ThermalMonitor
import dev.kanizu.nav.map.trimMemoryLevelFor
import dev.kanizu.nav.sensors.EngineSnapshotSample
import dev.kanizu.nav.sensors.FieldTraceRawSink
import dev.kanizu.nav.sensors.FieldTraceRecorder
import dev.kanizu.nav.sensors.FieldTraceRecording
import dev.kanizu.nav.sensors.LiveSensorCollector
import dev.kanizu.nav.sensors.RawLocationSample
import dev.kanizu.nav.sensors.RawSensorsSample
import dev.kanizu.nav.sensors.SensorCollecting
import dev.kanizu.nav.sensors.SensorCollectorListener
import dev.kanizu.nav.sensors.SessionDispatcher
import dev.kanizu.nav.sensors.SystemTelemetrySnapshot
import dev.kanizu.nav.sensors.TripRecorder
import dev.kanizu.nav.sensors.TripRecording
import dev.kanizu.nav.state.FileMySpotPersistence
import dev.kanizu.nav.state.GuidancePrefsStore
import dev.kanizu.nav.state.InMemoryMySpotPersistence
import dev.kanizu.nav.state.MySpotStore
import dev.kanizu.nav.state.OnboardingCoordinator
import dev.kanizu.nav.state.ScreenReaderCue
import dev.kanizu.nav.state.SharedPrefsOnboardingStore
import dev.kanizu.nav.state.Sidecars
import dev.kanizu.nav.state.StationController
import dev.kanizu.nav.ui.HeroPhotoCache
import dev.kanizu.nav.ui.PackageEntry
import dev.kanizu.nav.ui.PackageImportStrings
import dev.kanizu.nav.ui.PackageSource
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import java.io.File
import java.io.InputStream
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.util.Locale
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference

/**
 * Owns the native handles of the station on show — package, session, map —
 * and the [MapHost] that draws it. A package switch builds the new set off the
 * main thread (opening verifies the package, and the map decodes the meshes),
 * then swaps it in on the main thread and frees the old one there. The latest
 * pick wins: a set built for a superseded or cancelled pick is freed unused.
 */
class StationViewModel(app: Application) : AndroidViewModel(app) {
    val mapHost = MapHost()
    val onboarding = OnboardingCoordinator(SharedPrefsOnboardingStore(app))

    /** Downsampled sidecar hero photos of the station on show; emptied on every station or sidecar swap. */
    val heroPhotos = HeroPhotoCache()

    /** Pre-rendered haloed map label bitmaps; cleared on backgrounding and OS memory trims. */
    val labelBitmapCache = LabelBitmapCache()

    private class Loaded(
        val entry: PackageEntry,
        val file: File,
        val contentHash: String?,
        val stationKey: String?,
        val stationId: String,
        val pkg: KnzPackage,
        val session: KnzSession,
        val dispatcher: SessionDispatcher,
        val map: KnzMap,
        val catalog: List<LabelInfo>,
        val buildingLogos: Map<String, Bitmap>,
        val controller: StationController,
    ) : AutoCloseable {
        /** Frees a set the host never took. Once installed, the host owns [map] and the rest is freed in [install]'s order. */
        override fun close() {
            map.close()
            dispatcher.closeSession(session)
            pkg.close()
        }
    }

    private var loaded: Loaded? = null
    private val verified = VerifiedPackages.of(app)
    private val sideloadStore = SideloadStore(File(app.filesDir, SideloadStore.DIR))
    private val gpuBackendPrefs = GpuBackendPrefs.of(app)
    private val thermalMonitor = ThermalMonitor(app) { tier -> mapHost.setThermalTier(tier) }
    private val loads = LatestLoad<Loaded>(viewModelScope, Dispatchers.IO)
    private val guidancePrefs = SharedPrefsGuidanceStore(app)
    private val mySpotsStore = MySpotStore(FileMySpotPersistence(File(app.filesDir, "my_spots.json")))
    private val guidanceHaptics = GuidanceHaptics(app)
    private val guidanceSpeaker = GuidanceSpeaker(app)
    private val tripRecorder = TripRecorder(app)
    private val fieldTraceRecorder = FieldTraceRecorder(app) {
        val thermal = thermalMonitor.snapshot
        SystemTelemetrySnapshot(
            thermalTier = thermal.tier,
            thermalHeadroom = thermal.headroom,
            lowPowerMode = thermal.lowPowerMode,
            availMemMb = FieldTraceRecorder.readAvailableMemoryMb(app),
        )
    }
    private val sensorCollector = LiveSensorCollector(
        context = app,
        listener = object : SensorCollectorListener {
            override fun onSensorFlush(payload: JsonObject) {
                viewModelScope.launch {
                    val active = loaded ?: return@launch
                    val ctrl = active.controller
                    if (_controller.value !== ctrl || !ctrl.shouldAcceptLiveSensors()) return@launch
                    ctrl.recordLiveSensorBatch(payload)
                    val raw = runCatching { active.dispatcher.callAsync("position.sensors", payload.toString()) }.getOrNull() ?: return@launch
                    if (_controller.value === ctrl) {
                        ctrl.applyLiveSensorResponse(raw)
                    }
                }
            }
        },
    )

    private val _controller = MutableStateFlow<StationController?>(null)
    val controller: StateFlow<StationController?> = _controller

    private val _catalog = MutableStateFlow<List<LabelInfo>>(emptyList())
    val catalog: StateFlow<List<LabelInfo>> = _catalog

    private val _buildingLogos = MutableStateFlow<Map<String, Bitmap>>(emptyMap())
    val buildingLogos: StateFlow<Map<String, Bitmap>> = _buildingLogos

    private var packageRefresh: Job? = null
    private val _packages = MutableStateFlow<List<PackageEntry>>(emptyList())
    val packages: StateFlow<List<PackageEntry>> = _packages

    private val _current = MutableStateFlow<PackageEntry?>(null)
    val current: StateFlow<PackageEntry?> = _current

    private val _error = MutableStateFlow<String?>(null)
    val error: StateFlow<String?> = _error

    private val _loading = MutableStateFlow(false)
    val loading: StateFlow<Boolean> = _loading

    private val announceSeq = AtomicLong(0L)
    private val _announcements = MutableSharedFlow<ScreenReaderCue>(extraBufferCapacity = 16)
    val announcements: SharedFlow<ScreenReaderCue> = _announcements.asSharedFlow()

    val abiVersion: Int by lazy { KnzPackage.abiVersion }

    @Volatile private var lang = Lang.of(Locale.getDefault())
    @Volatile private var themeScheme = "light"
    private var pendingAnchorUrl: String? = null

    init {
        mapHost.backendPrefs = gpuBackendPrefs
        thermalMonitor.start()
        mapHost.onError = { error, failed ->
            _error.value = error.message
            // The map could not draw the package: verify every byte of it on its next open. Only if that map is still the
            // one on show: a late report after a switch is about a package already gone, not the new one.
            loaded?.takeIf { it.map === failed }?.let { verified.forget(it.file) }
        }
        // By the map, not the installed controller: install hands the host its map before it publishes the controller.
        mapHost.onFirstAttach = { attached -> loaded?.takeIf { it.map === attached }?.controller?.onMapAttached() == true }
        mapHost.onViewportChanged = { _controller.value?.onViewportChanged() }
        mapHost.onAzimuthDelta = { dAz -> _controller.value?.onGestureAzimuthDelta(dAz) }
        refreshPackages()
    }

    /**
     * The sheet rests for [controller]'s phase and the host has its padding. Only for the controller on show: one a
     * newer package replaced has no map left to move.
     */
    fun onLayoutSettled(controller: StationController) {
        loaded?.controller?.takeIf { it === controller }?.onLayoutSettled()
    }

    /** Resumes map rendering and single-thread ADPF thermal monitoring on foreground entry. */
    fun onHostResume() {
        thermalMonitor.start()
        mapHost.onResume()
    }

    /** Pauses ADPF thermal polling and drains map rendering on background transition. */
    fun onHostPause() {
        mapHost.onPause()
        thermalMonitor.stop()
    }

    /** Sheds transient bitmap caches and offscreen GPU targets when the activity stops. */
    fun onHostStop() {
        heroPhotos.clear()
        labelBitmapCache.clear()
        mapHost.trimMemory("background")
    }

    /** Responds to OS memory-trim callbacks (`TRIM_MEMORY_RUNNING_CRITICAL`, `TRIM_MEMORY_UI_HIDDEN`, etc.). */
    fun onHostTrimMemory(level: Int) {
        val trimLevel = trimMemoryLevelFor(level) ?: return
        heroPhotos.clear()
        labelBitmapCache.clear()
        mapHost.trimMemory(trimLevel)
    }

    /** Responds to legacy `onLowMemory()` callbacks with critical GPU and bitmap eviction. */
    fun onHostLowMemory() {
        heroPhotos.clear()
        labelBitmapCache.clear()
        mapHost.trimMemory("critical")
    }

    /** The user read the load failure; a station still on show carries on. */
    fun dismissError() {
        _error.value = null
    }

    fun refreshPackages() {
        // A scan started on return from the picker must not replace the post-import list.
        packageRefresh?.cancel()
        packageRefresh = viewModelScope.launch {
            val entries = withContext(Dispatchers.IO) { Packages.list(getApplication()) }
            _packages.value = entries
            if (loaded == null && !_loading.value && _error.value == null) entries.firstOrNull()?.let(::open)
        }
    }

    fun setLang(next: Lang) {
        lang = next
        _controller.value?.setLang(next)
    }

    /** Map colour scheme (`"light"` or `"dark"`): updates the 2D plan palette and 3D dark remap. */
    fun setTheme(scheme: String) {
        themeScheme = scheme
        runCatching { loaded?.map?.call("map.set_theme", """{"scheme":"$scheme"}""") }
        mapHost.requestRender()
    }

    fun setMapPointerDown(down: Boolean) {
        guidanceHaptics.fingerDown = down
    }

    fun isHeadphonesConnected(): Boolean =
        GuidanceSpeaker.isHeadphonesConnected(getApplication())

    fun refreshSensorPermissions() {
        sensorCollector.refreshPermissions()
    }

    /** Handles an incoming `https://` Universal/App Link or `knznav://`/`stanavi://` anchor URI. */
    fun handleIncomingAnchorUrl(url: String) {
        val trimmed = url.trim()
        if (trimmed.isEmpty()) return
        val ctrl = _controller.value
        if (ctrl != null) {
            ctrl.handleIncomingAnchorUrl(trimmed)
        } else {
            pendingAnchorUrl = trimmed
        }
    }

    /**
     * Applies an offline `overlay.json` to the live session and saves it, only when it is for this
     * station and provably newer than the stored overlay. Returns true once it is saved; false
     * when it was rejected or, rarely, applied but not saved (it is offered again on next open).
     * A trip in progress follows what the overlay did to its route, saved or not.
     */
    suspend fun applyOfflineOverlay(overlayJson: String): Boolean = withContext(Dispatchers.Main.immediate) {
        val active = loaded ?: return@withContext false
        // Staging, fsync and the core call run off the UI thread, under the store's lock.
        val accepted = withContext(Dispatchers.IO) {
            sideloadStore.acceptOverlayReporting(active.stationId, overlayJson, active.dispatcher)
        }
        if (accepted.outcome == SideloadStore.OverlayOutcome.Rejected) return@withContext false
        mapHost.requestRender()
        // The report is about the session it went to: a station swapped in meanwhile never hears it.
        if (loaded === active && _controller.value === active.controller) {
            accepted.report?.let(active.controller::applyOverlayReport)
        }
        accepted.outcome == SideloadStore.OverlayOutcome.Saved
    }

    /** Debug reset for sticky Vulkan -> GLES fallback. */
    fun resetGpuBackendFallback() {
        mapHost.resetGpuBackendFallback()
    }

    val isUsingGlesFallback: Boolean
        get() = gpuBackendPrefs.preferGles
    fun open(entry: PackageEntry) {
        _loading.value = true
        loads.start(
            build = { build(entry) },
            install = ::install,
            failed = {
                Log.e(TAG, "cannot open ${entry.title}", it)
                _loading.value = false
                _error.value = it.message
            },
        )
    }

    fun importPackage(uri: Uri) {
        _loading.value = true
        loads.start(
            build = {
                val app = getApplication<Application>()
                val resolver = app.contentResolver
                val name = resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
                    val column = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                    if (column >= 0 && cursor.moveToFirst()) cursor.getString(column) else null
                }
                Packages.importDocument(app.filesDir, name, { resolver.openInputStream(uri) }) { entry, staged ->
                    load(entry, staged, null, null, KnzPackage.open(staged))
                }
            },
            install = {
                install(it)
                refreshPackages()
            },
            failed = {
                _loading.value = false
                _error.value = PackageImportStrings.failed.get(lang)
            },
        )
    }

    private fun install(next: Loaded) {
        _controller.value?.shutdownSensors()
        guidanceSpeaker.cancel()
        val old = loaded
        loaded = next
        // The old map is detached and freed by the host before anything of the old set goes.
        mapHost.setMap(next.map)
        old?.let {
            it.dispatcher.closeSession(it.session)
            it.pkg.close()
            // Deferred GC: only delete unreferenced bundle files AFTER the previous map/session/package is closed.
            val oldKey = it.stationKey
            if (oldKey != null) {
                val inUse = if (next.stationKey == oldKey) setOfNotNull(next.contentHash) else emptySet()
                viewModelScope.launch(Dispatchers.IO) { sideloadStore.gc(oldKey, inUseHashes = inUse) }
            }
        }
        next.stationKey?.let { key ->
            val inUse = setOfNotNull(next.contentHash)
            viewModelScope.launch(Dispatchers.IO) { sideloadStore.gc(key, inUseHashes = inUse) }
        }
        heroPhotos.clear()
        _catalog.value = next.catalog
        _buildingLogos.value = next.buildingLogos
        _current.value = next.entry
        _error.value = null
        _loading.value = false
        _controller.value = next.controller
        next.controller.syncLastFieldTracePath()
        pendingAnchorUrl?.let { pending ->
            pendingAnchorUrl = null
            next.controller.handleIncomingAnchorUrl(pending)
        }
    }

    // Every byte the first time a file is opened, the index on later opens of the same file;
    // the file is remembered only once its map was built too. Sideloaded packages go through
    // the immutable content-addressed SideloadStore with 1-step rollback on corrupt bundles.
    private fun build(entry: PackageEntry): Loaded {
        if (entry.source != PackageSource.Pushed) {
            val file = entry.file
            return verified.open(file, { KnzPackage.open(file, it) }) { pkg -> load(entry, file, null, null, pkg) }
        }
        val key = entry.file.name
        // Stage atomically with fsync + manifest sanity check; never overwrites an mmap'd inode in place.
        runCatching { sideloadStore.install(key, entry.file) }
            .onFailure { err ->
                // If an earlier healthy bundle is already installed, fall through to openWithRollback below.
                if (sideloadStore.readPointer(key) == null) throw err
                Log.w(TAG, "sideload install rejected for $key; keeping last healthy bundle", err)
            }
        val opened = sideloadStore.openWithRollback(key) { file ->
            verified.open(file, { KnzPackage.open(file, it) }) { pkg ->
                load(entry, file, file.nameWithoutExtension, key, pkg)
            }
        }
        if (opened.rolledBack) {
            Log.w(TAG, "rolled back corrupt sideload for $key to ${opened.hash}")
        }
        return opened.value
    }

    private fun load(entry: PackageEntry, file: File, contentHash: String?, stationKey: String?, pkg: KnzPackage): Loaded {
        var session: KnzSession? = null
        var dispatcher: SessionDispatcher? = null
        var map: KnzMap? = null
        try {
            session = KnzSession(pkg)
            // Overlap wgpu::Instance initialization off the main thread with package metadata setup,
            // honoring sticky GLES fallback so we never dlopen Vulkan when pinned to GLES.
            val prewarmBackend = if (gpuBackendPrefs.preferGles) "gles" else "auto"
            runCatching { session.call("session.prewarm_gpu", """{"backend":"$prewarmBackend"}""") }
            dispatcher = SessionDispatcher(session)
            map = KnzMap(pkg, session)
            // Configure persistent Vulkan VkPipelineCache directory before surface attach.
            val pipelineCacheDir = File(getApplication<Application>().cacheDir, PIPELINE_CACHE_DIR).absolutePath
            runCatching {
                map.call(
                    "map.set_pipeline_cache_dir",
                    buildJsonObject { put("dir", pipelineCacheDir) }.toString(),
                )
            }
            val info = KnzJson.decodeFromString<PackageInfo>(pkg.describe("info"))
            val connectorViews = dev.kanizu.nav.state.ConnectorViewsIndex.loadFromPackage(file, info)
            // Restore the last accepted offline overlay.json, then offer any newer sideloaded one.
            sideloadStore.openOverlay(info.stationId, entry.title, sidecarDirs(), session)
            val pois = KnzJson.decodeFromString<List<Poi>>(pkg.describe("pois"))
            val catalogReply = KnzJson.decodeFromString<LabelCatalog>(map.call("map.labels_catalog", ""))
            val catalog = catalogReply.labels
            val loadedMap = map
            val buildingLogos = BuildingLogoCache.forBitmaps().loadAll(catalogReply.packageGeneration, catalog) { labelId ->
                loadedMap.call("map.label_logo", """{"label_id":$labelId}""")
            }
            if (reducedMotion(getApplication())) map.call("map.set_reduced_motion", """{"reduced":true}""")
            val scheme = themeScheme
            if (scheme != "light") map.call("map.set_theme", """{"scheme":"$scheme"}""")
            val controller = buildGatedController(
                activeController = { _controller.value },
                session = dispatcher,
                requestRender = mapHost::requestRender,
                prefs = guidancePrefs,
                onSpeak = guidanceSpeaker::speak,
                onCancelSpeech = guidanceSpeaker::cancel,
                onHaptic = guidanceHaptics::pulse,
                isHeadphonesConnected = ::isHeadphonesConnected,
                isScreenReaderActive = { GuidanceSpeaker.isScreenReaderActive(getApplication()) },
                onAnnounce = { text, _, priority ->
                    if (text.isNotBlank()) {
                        _announcements.tryEmit(ScreenReaderCue(announceSeq.incrementAndGet(), text, priority))
                    }
                },
                sensorCollector = sensorCollector,
                tripRecorder = tripRecorder,
                fieldTraceRecorder = fieldTraceRecorder,
                mySpotsStore = mySpotsStore,
            ).also {
                it.map = map
                it.load(info, pois, lang, connectorViews)
                Sidecars.find(entry.title, sidecarDirs())?.let { sidecar -> it.loadSidecar(sidecar.path, announce = false) }
            }
            val backingFile = if (stationKey == null) entry.file else file
            return Loaded(entry, backingFile, contentHash, stationKey, info.stationId, pkg, session, dispatcher, map, catalog, buildingLogos, controller)
        } catch (e: Throwable) {
            map?.close()
            if (dispatcher != null) {
                dispatcher.closeSession(session)
            } else {
                session?.close()
            }
            pkg.close()
            throw e
        }
    }

    /** Imported sidecars first, then ones pushed beside the packages. */
    private fun sidecarDirs(): List<File?> {
        val app = getApplication<Application>()
        return listOf(File(app.filesDir, Sidecars.DIR), app.getExternalFilesDir(null))
    }

    /**
     * Imports the sidecar the file picker returned for the station on show: copied into the
     * app's files, loaded, and kept as that station's sidecar only once the core took it.
     */
    fun importSidecar(uri: Uri) {
        val active = loaded ?: return
        viewModelScope.launch {
            val app = getApplication<Application>()
            val target = Sidecars.imported(app.filesDir, active.entry.title)
            val tmp = withContext(Dispatchers.IO) {
                runCatching { copyBounded(target.parentFile!!, Sidecars.MAX_BYTES) { app.contentResolver.openInputStream(uri) } }.getOrNull()
            }
            // The controller is driven from the main thread; the core reads only the index and `stores.json` here.
            val took = tmp != null && loaded === active && active.controller.loadSidecar(tmp.path)
            if (tmp == null) active.controller.loadSidecarFailed()
            if (took) heroPhotos.clear()
            withContext(Dispatchers.IO) {
                // The core keeps the file open: moving it into place leaves that handle valid.
                if (took) Files.move(tmp.toPath(), target.toPath(), StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE) else tmp?.delete()
            }
        }
    }

    /** Removes the imported sidecar of the station on show and drops the loaded one. */
    fun clearSidecar() {
        val active = loaded ?: return
        heroPhotos.clear()
        active.controller.clearSidecar()
        viewModelScope.launch(Dispatchers.IO) { Sidecars.imported(getApplication<Application>().filesDir, active.entry.title).delete() }
    }

    override fun onCleared() {
        thermalMonitor.stop()
        _controller.value?.shutdownSensors()
        sensorCollector.setTraceSink(null)
        sensorCollector.stop()
        tripRecorder.stop()
        fieldTraceRecorder.stop()
        guidanceSpeaker.shutdown()
        heroPhotos.clear()
        labelBitmapCache.clear()
        _buildingLogos.value = emptyMap()
        mapHost.release()
        loaded?.let {
            it.dispatcher.closeSession(it.session)
            it.pkg.close()
        }
        loaded = null
    }

    private class SharedPrefsGuidanceStore(context: Context) : GuidancePrefsStore {
        private val prefs = context.getSharedPreferences("kanizu_guidance_prefs", Context.MODE_PRIVATE)

        override fun getVoicePref(): VoicePreference {
            val raw = prefs.getString(KEY_VOICE_PREF, null) ?: return VoicePreference.AUTO
            return runCatching { VoicePreference.valueOf(raw) }.getOrDefault(VoicePreference.AUTO)
        }

        override fun setVoicePref(pref: VoicePreference) {
            prefs.edit().putString(KEY_VOICE_PREF, pref.name).apply()
        }

        override fun getHapticsEnabled(): Boolean = prefs.getBoolean(KEY_HAPTICS_ENABLED, true)

        override fun setHapticsEnabled(enabled: Boolean) {
            prefs.edit().putBoolean(KEY_HAPTICS_ENABLED, enabled).apply()
        }

        override fun getPrepareHaptics(): Boolean = prefs.getBoolean(KEY_PREPARE_HAPTICS, false)

        override fun setPrepareHaptics(enabled: Boolean) {
            prefs.edit().putBoolean(KEY_PREPARE_HAPTICS, enabled).apply()
        }

        override fun getLiveSensorsEnabled(): Boolean = prefs.getBoolean(KEY_LIVE_SENSORS_ENABLED, false)

        override fun setLiveSensorsEnabled(enabled: Boolean) {
            prefs.edit().putBoolean(KEY_LIVE_SENSORS_ENABLED, enabled).apply()
        }

        override fun getTripRecordingEnabled(): Boolean = prefs.getBoolean(KEY_TRIP_RECORDING_ENABLED, false)

        override fun setTripRecordingEnabled(enabled: Boolean) {
            prefs.edit().putBoolean(KEY_TRIP_RECORDING_ENABLED, enabled).apply()
        }

        override fun getShowDemoControls(): Boolean = prefs.getBoolean(KEY_SHOW_DEMO_CONTROLS, false)

        override fun setShowDemoControls(enabled: Boolean) {
            prefs.edit().putBoolean(KEY_SHOW_DEMO_CONTROLS, enabled).apply()
        }

        override fun getFieldToolsUnlocked(): Boolean = prefs.getBoolean(KEY_FIELD_TOOLS_UNLOCKED, false)

        override fun setFieldToolsUnlocked(unlocked: Boolean) {
            prefs.edit().putBoolean(KEY_FIELD_TOOLS_UNLOCKED, unlocked).apply()
        }

        private companion object {
            const val KEY_VOICE_PREF = "voice_pref"
            const val KEY_HAPTICS_ENABLED = "haptics_enabled"
            const val KEY_PREPARE_HAPTICS = "prepare_haptics"
            const val KEY_LIVE_SENSORS_ENABLED = "live_sensors_enabled"
            const val KEY_TRIP_RECORDING_ENABLED = "trip_recording_enabled"
            const val KEY_SHOW_DEMO_CONTROLS = "show_demo_controls"
            const val KEY_FIELD_TOOLS_UNLOCKED = "field_tools_unlocked"
        }
    }

    private fun reducedMotion(context: Context): Boolean =
        Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f

    companion object {
        private const val TAG = "StationViewModel"
        private const val PIPELINE_CACHE_DIR = "wgpu_pipeline_cache"

        /**
         * Builds a [StationController] whose shared host side-effects (render requests, speech,
         * haptics, live sensors, trip recorder) are gated on this controller being the currently
         * installed instance ([activeController] === self). Background or superseded `load()` calls
         * therefore cannot cancel active speech, trigger renders, or write to shared sensor/recorder
         * state before [install] swaps the controller in.
         */
        internal fun buildGatedController(
            activeController: () -> StationController?,
            session: JsonCaller,
            requestRender: () -> Unit,
            prefs: GuidancePrefsStore,
            onSpeak: (text: String, lang: String) -> Unit,
            onCancelSpeech: () -> Unit,
            onHaptic: (kind: String) -> Unit,
            isHeadphonesConnected: () -> Boolean,
            sensorCollector: SensorCollecting,
            tripRecorder: TripRecording,
            fieldTraceRecorder: FieldTraceRecording? = null,
            mySpotsStore: MySpotStore = MySpotStore(InMemoryMySpotPersistence()),
            isScreenReaderActive: () -> Boolean = { false },
            onAnnounce: (text: String, lang: String, priority: AnnouncePriority) -> Unit = { _, _, _ -> },
        ): StationController {
            val selfRef = AtomicReference<StationController?>(null)
            fun isInstalled(): Boolean {
                val self = selfRef.get()
                return self != null && activeController() === self
            }
            val gatedSensors = object : SensorCollecting {
                override val isActive: Boolean
                    get() = isInstalled() && sensorCollector.isActive
                override fun start() {
                    if (isInstalled()) sensorCollector.start()
                }
                override fun stop() {
                    if (isInstalled()) sensorCollector.stop()
                }
                override fun refreshPermissions() {
                    if (isInstalled()) sensorCollector.refreshPermissions()
                }
                override fun setTraceSink(sink: FieldTraceRawSink?) {
                    if (isInstalled()) sensorCollector.setTraceSink(sink)
                }
            }
            val gatedRecorder = object : TripRecording {
                override val isRecording: Boolean
                    get() = isInstalled() && tripRecorder.isRecording
                override fun start(stationId: String, packageGeneration: Int) {
                    if (isInstalled()) tripRecorder.start(stationId, packageGeneration)
                }
                override fun stop(): File? =
                    if (isInstalled()) tripRecorder.stop() else null
                override fun recordSensors(payload: JsonObject) {
                    if (isInstalled()) tripRecorder.recordSensors(payload)
                }
                override fun recordPin(levelId: String, timestampMs: Long) {
                    if (isInstalled()) tripRecorder.recordPin(levelId, timestampMs)
                }
                override fun recordConfirmFloor(levelId: String, timestampMs: Long) {
                    if (isInstalled()) tripRecorder.recordConfirmFloor(levelId, timestampMs)
                }
            }
            val gatedFieldTrace = fieldTraceRecorder?.let { recorder ->
                object : FieldTraceRecording {
                    override val isRecording: Boolean
                        get() = isInstalled() && recorder.isRecording
                    override val startedMonotonicMs: Long?
                        get() = if (isInstalled()) recorder.startedMonotonicMs else null
                    override val markCount: Int
                        get() = if (isInstalled()) recorder.markCount else 0
                    override val lastFinishedPath: String?
                        get() = recorder.lastFinishedPath
                    override fun start(stationId: String, packageGeneration: Int, liveSensorsActive: Boolean): Long? =
                        if (isInstalled()) recorder.start(stationId, packageGeneration, liveSensorsActive) else null
                    override fun stop(): File? =
                        if (isInstalled()) recorder.stop() else null
                    override fun recordLocation(sample: RawLocationSample) {
                        if (isInstalled()) recorder.recordLocation(sample)
                    }
                    override fun recordSensors(sample: RawSensorsSample) {
                        if (isInstalled()) recorder.recordSensors(sample)
                    }
                    override fun recordEngineSnapshot(sample: EngineSnapshotSample, force: Boolean) {
                        if (isInstalled()) recorder.recordEngineSnapshot(sample, force)
                    }
                    override fun recordUserFix(kind: String, payload: JsonObject) {
                        if (isInstalled()) recorder.recordUserFix(kind, payload)
                    }
                    override fun recordMark(
                        label: String?,
                        floorId: String?,
                        xM: Double?,
                        yM: Double?,
                        gtLabel: String?,
                        gtNodeId: Int?,
                        gtFloorId: String?,
                        gtXM: Double?,
                        gtYM: Double?,
                    ): Int? =
                        if (isInstalled()) {
                            recorder.recordMark(
                                label = label,
                                floorId = floorId,
                                xM = xM,
                                yM = yM,
                                gtLabel = gtLabel,
                                gtNodeId = gtNodeId,
                                gtFloorId = gtFloorId,
                                gtXM = gtXM,
                                gtYM = gtYM,
                            )
                        } else {
                            null
                        }
                }
            }
            return StationController(
                session = session,
                requestRender = { if (isInstalled()) requestRender() },
                prefs = prefs,
                onSpeak = { text, lang -> if (isInstalled()) onSpeak(text, lang) },
                onCancelSpeech = { if (isInstalled()) onCancelSpeech() },
                onHaptic = { kind -> if (isInstalled()) onHaptic(kind) },
                isHeadphonesConnected = isHeadphonesConnected,
                sensorCollector = gatedSensors,
                tripRecorder = gatedRecorder,
                fieldTraceRecorder = gatedFieldTrace,
                mySpotsStore = mySpotsStore,
                isScreenReaderActive = isScreenReaderActive,
                onAnnounce = { text, lang, priority -> if (isInstalled()) onAnnounce(text, lang, priority) },
            ).also { selfRef.set(it) }
        }
    }
}

private fun copyBounded(dir: File, maxBytes: Long, openInput: () -> InputStream?): File {
    val tmp = File.createTempFile("import", ".tmp", dir.apply { mkdirs() })
    try {
        checkNotNull(openInput()).use { src ->
            tmp.outputStream().use { out ->
                val buf = ByteArray(64 * 1024)
                var total = 0L
                while (true) {
                    val n = src.read(buf)
                    if (n < 0) break
                    total += n
                    check(total <= maxBytes) { "document over $maxBytes B" }
                    out.write(buf, 0, n)
                }
                out.fd.sync()
            }
        }
        return tmp
    } catch (e: Throwable) {
        tmp.delete()
        throw e
    }
}

/** Where `.knznav` packages come from. */
object Packages {
    private const val FIXTURES = "fixtures"
    private const val OPENED = "opened"
    private const val IMPORTED = "imported"
    private const val MAX_PACKAGE_BYTES = 512L shl 20 // KNZ_MAX_PACKAGE_BYTES

    fun list(context: Context): List<PackageEntry> {
        val bundled = installBundled(context).map { PackageEntry(it, PackageSource.Bundled) }
        val pushed = entries(context.getExternalFilesDir(null), PackageSource.Pushed)
        pruneCopies(context.filesDir, keep = pushed.map { it.file.name }.toSet())
        return bundled + imported(context.filesDir) + pushed
    }

    internal fun imported(root: File) = entries(File(root, IMPORTED), PackageSource.Imported)

    private fun entries(dir: File?, source: PackageSource) = dir
        ?.listFiles { f -> f.isFile && f.extension == "knznav" }
        ?.sortedBy { it.name }
        ?.map { PackageEntry(it, source) }
        .orEmpty()

    /** Build the entire station before publishing it. Rename keeps both old and new mappings valid. */
    internal fun <T : AutoCloseable> importDocument(
        root: File,
        displayName: String?,
        openInput: () -> InputStream?,
        open: (PackageEntry, File) -> T,
    ): T {
        val leaf = displayName.orEmpty().substringAfterLast('/').substringAfterLast('\\').trim()
        require(leaf.isBlank() || leaf.endsWith(".knznav", ignoreCase = true))
        // Leave room for UTF-8 names and suffixes such as .sidecar.zip within 255 bytes.
        val stem = leaf.substringBeforeLast('.').filter { it.isLetterOrDigit() || it in "-_. " }
            .replace(Regex("\\.{2,}"), "").take(72).trim(' ', '.').ifBlank { "station" }
        val dir = File(root, IMPORTED)
        val entry = PackageEntry(File(dir, "$stem.knznav"), PackageSource.Imported)
        val tmp = copyBounded(dir, MAX_PACKAGE_BYTES, openInput)
        try {
            SideloadStore.validateZipManifest(tmp)
            val loaded = open(entry, tmp)
            try {
                Files.move(tmp.toPath(), entry.file.toPath(), StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE)
            } catch (e: Throwable) {
                loaded.close()
                throw e
            }
            return loaded
        } finally {
            tmp.delete()
        }
    }

    /** Only externally writable packages need an [openableCopy]. */
    fun openable(context: Context, entry: PackageEntry): File =
        if (entry.source == PackageSource.Pushed) openableCopy(entry.file, context.filesDir) else entry.file

    /**
     * A private copy of a pushed package, under [root] (the app's own files),
     * to open instead of the original. The external files folder can be
     * written by adb and file managers at any time, and an open package must
     * not change: it is memory-mapped, and read again whenever the map builds
     * a renderer, so a rewrite in place could fault (SIGBUS). Named after the
     * original's size and modification time: an unchanged file reuses its
     * copy, a changed one gets a new copy and the older copies of it go (one
     * still open stays readable through its mapping until closed). Costs one
     * copy of each pushed package in the app's storage, and the copy's time
     * on its first open. Temp files a copy killed midway left behind go too;
     * one written within [STALE_TMP_MS] is taken for a copy still running.
     */
    fun openableCopy(source: File, root: File): File {
        val dir = File(File(root, OPENED), source.name).apply { mkdirs() }
        val target = File(dir, "${source.length()}-${source.lastModified()}.knznav")
        if (!target.exists()) {
            val tmp = File.createTempFile(source.name, ".tmp", dir)
            try {
                source.inputStream().use { input -> tmp.outputStream().use { input.copyTo(it) } }
                Files.move(tmp.toPath(), target.toPath(), StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE)
            } finally {
                tmp.delete()
            }
        }
        val stale = System.currentTimeMillis() - STALE_TMP_MS
        dir.listFiles { f -> (f.extension == "knznav" && f.name != target.name) || (f.extension == "tmp" && f.lastModified() < stale) }?.forEach { it.delete() }
        return target
    }

    /** How long a temp file may go unwritten before it counts as left behind. */
    const val STALE_TMP_MS = 60_000L

    /** Removes the private copies of packages no longer pushed ([keep]: the names still there). */
    fun pruneCopies(root: File, keep: Set<String>) {
        File(root, OPENED).listFiles { f -> f.isDirectory && f.name !in keep }?.forEach { it.deleteRecursively() }
    }

    /**
     * Copies the fixtures out of the APK (a package is memory-mapped from a
     * file), replacing any copy whose sidecar stamp is not the installed APK's
     * update time. A sidecar file, not the copy's mtime: filesystems round or
     * refuse mtimes, and a mismatch would recopy on every launch.
     */
    private fun installBundled(context: Context): List<File> {
        val names = context.assets.list(FIXTURES).orEmpty().filter { it.endsWith(".knznav") }.sorted()
        val dir = File(context.filesDir, FIXTURES).apply { mkdirs() }
        val installed = context.packageManager.getPackageInfo(context.packageName, 0).lastUpdateTime.toString()
        return names.map { name ->
            val target = File(dir, name)
            val stamp = File(dir, "$name.stamp")
            if (!target.exists() || runCatching { stamp.readText() }.getOrNull() != installed) {
                // A unique temp file and an atomic move keep concurrent refreshes from tripping over each other.
                val tmp = File.createTempFile(name, ".tmp", dir)
                try {
                    context.assets.open("$FIXTURES/$name").use { input -> tmp.outputStream().use { input.copyTo(it) } }
                    Files.move(tmp.toPath(), target.toPath(), StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE)
                } finally {
                    tmp.delete()
                }
                // Stamped only once the copy is in place: a crash in between recopies rather than trusting a stale file.
                stamp.writeText(installed)
            }
            target
        }
    }
}
