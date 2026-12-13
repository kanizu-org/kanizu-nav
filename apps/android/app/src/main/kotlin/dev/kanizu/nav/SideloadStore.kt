package dev.kanizu.nav

import dev.kanizu.nav.core.JsonCaller
import dev.kanizu.nav.core.KnzJson
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import java.io.File
import java.io.FileOutputStream
import java.nio.file.AtomicMoveNotSupportedException
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.security.MessageDigest
import java.util.UUID
import java.util.zip.ZipFile

/**
 * Immutable content-addressed, SIGBUS-safe atomic sideload store for `.knznav` bundles
 * and per-station offline `overlay.json` files.
 *
 * Guarantees:
 * - Never overwrites an mmap'd `.knznav` file in place (prevents `SIGBUS`).
 * - Stages incoming bundles to a unique `.tmp` file, calls `fsync`, validates the bundle
 *   before activation, and atomically renames to `<sha256>.knznav`.
 * - Tracks `active` + `previous` hashes in an atomically replaced `active.json` pointer
 *   for 1-step automatic rollback if opening the newly activated bundle fails.
 * - Defers garbage collection ([gc]) until after the caller closes the previous map/session.
 * - Persists the last accepted offline `overlay.json` per `station_id` and restores it on reopen.
 *   An offline update replaces it only when it is for the station and provably newer.
 */
class SideloadStore(private val root: File) {
    @Serializable
    data class Pointer(
        val active: String,
        val previous: String? = null,
        val sourceStamp: String? = null,
        val rejectedStamp: String? = null,
        val updatedAtMs: Long = 0L,
    )

    data class InstallResult(
        val hash: String,
        val file: File,
        val pointer: Pointer,
        val reused: Boolean,
    )

    data class OpenResult<T>(
        val hash: String,
        val file: File,
        val value: T,
        val rolledBack: Boolean,
    )

    private val bundlesRoot: File get() = File(root, "bundles")
    private val overlaysRoot: File get() = File(root, "overlays")

    fun stationDir(stationKey: String): File = File(bundlesRoot, sanitizeKey(stationKey))

    fun bundleFile(stationKey: String, hash: String): File = File(stationDir(stationKey), "$hash.knznav")

    fun pointerFile(stationKey: String): File = File(stationDir(stationKey), ACTIVE_POINTER)

    fun readPointer(stationKey: String): Pointer? {
        val f = pointerFile(stationKey)
        if (!f.isFile) return null
        return runCatching { KnzJson.decodeFromString<Pointer>(f.readText()) }.getOrNull()
    }

    /**
     * Stages [source] into a unique temp file, `fsync`s, validates via [validate], atomically
     * publishes to immutable `<sha256>.knznav`, and atomically updates `active.json`.
     *
     * If [sourceStamp] matches the active pointer and the active bundle exists on disk,
     * returns immediately without copying or touching any open mapping.
     */
    fun install(
        stationKey: String,
        source: File,
        sourceStamp: String? = "${source.length()}-${source.lastModified()}",
        nowMs: Long = System.currentTimeMillis(),
        validate: (File) -> Unit = ::validateZipManifest,
    ): InstallResult {
        val dir = stationDir(stationKey).apply { mkdirs() }
        val existing = readPointer(stationKey)
        if (existing != null && sourceStamp != null &&
            (existing.sourceStamp == sourceStamp || existing.rejectedStamp == sourceStamp)
        ) {
            val activeFile = bundleFile(stationKey, existing.active)
            if (activeFile.isFile) {
                return InstallResult(existing.active, activeFile, existing, reused = true)
            }
        }

        val tmp = File(dir, ".stage-${UUID.randomUUID()}.tmp")
        val hash: String
        try {
            hash = copyFsyncAndHash(source, tmp)
            validate(tmp)
            val target = bundleFile(stationKey, hash)
            if (target.isFile) {
                // Immutable content-addressed file already present: never overwrite an mmap'd inode.
                tmp.delete()
            } else {
                atomicMove(tmp, target)
            }
            val nextPrevious = when {
                existing == null -> null
                existing.active == hash -> existing.previous
                else -> existing.active
            }
            val pointer = Pointer(
                active = hash,
                previous = nextPrevious,
                sourceStamp = sourceStamp,
                rejectedStamp = null,
                updatedAtMs = nowMs,
            )
            writePointerAtomically(dir, pointer)
            return InstallResult(hash, target, pointer, reused = false)
        } catch (e: Throwable) {
            tmp.delete()
            throw e
        }
    }

    /**
     * Opens the active bundle for [stationKey] through [opener]. If opening fails and a healthy
     * `previous` bundle exists, rolls back `active.json` atomically to `previous` and opens it
     * so a bad sideload never bricks the app offline.
     */
    fun <T> openWithRollback(stationKey: String, opener: (File) -> T): OpenResult<T> {
        val pointer = readPointer(stationKey)
            ?: throw IllegalStateException("no installed bundle for $stationKey")
        val activeFile = bundleFile(stationKey, pointer.active)
        val firstError = try {
            return OpenResult(pointer.active, activeFile, opener(activeFile), rolledBack = false)
        } catch (e: Throwable) {
            e
        }

        val prevHash = pointer.previous
        if (prevHash != null && prevHash != pointer.active) {
            val prevFile = bundleFile(stationKey, prevHash)
            if (prevFile.isFile) {
                val value = opener(prevFile)
                val rolledPointer = Pointer(
                    active = prevHash,
                    previous = null,
                    sourceStamp = null,
                    rejectedStamp = pointer.sourceStamp,
                    updatedAtMs = System.currentTimeMillis(),
                )
                writePointerAtomically(stationDir(stationKey), rolledPointer)
                return OpenResult(prevHash, prevFile, value, rolledBack = true)
            }
        }
        throw firstError
    }

    /**
     * Garbage-collects unreferenced `.knznav` bundles and stale `.tmp` files for [stationKey].
     * MUST ONLY be invoked after the previous map/session/package has been closed.
     * Always retains `active`, `previous` (for 1-step rollback), and any hash in [inUseHashes].
     */
    fun gc(
        stationKey: String,
        inUseHashes: Set<String> = emptySet(),
        nowMs: Long = System.currentTimeMillis(),
        staleTmpMs: Long = STALE_TMP_MS,
    ): Int {
        val dir = stationDir(stationKey)
        if (!dir.isDirectory) return 0
        val pointer = readPointer(stationKey)
        val keep = buildSet {
            pointer?.active?.let(::add)
            pointer?.previous?.let(::add)
            addAll(inUseHashes)
        }
        var deleted = 0
        val staleCutoff = nowMs - staleTmpMs
        dir.listFiles()?.forEach { f ->
            when {
                f.isFile && f.extension == "knznav" -> {
                    val hash = f.nameWithoutExtension
                    if (hash !in keep && f.delete()) deleted++
                }
                f.isFile && f.extension == "tmp" && f.lastModified() < staleCutoff -> {
                    if (f.delete()) deleted++
                }
            }
        }
        return deleted
    }

    /** Removes bundle directories for stations no longer pushed and not currently open. */
    fun pruneRemovedStations(keepKeys: Set<String>, inUseKeys: Set<String> = emptySet()) {
        val kept = (keepKeys + inUseKeys).map(::sanitizeKey).toSet()
        bundlesRoot.listFiles { f -> f.isDirectory && f.name !in kept }?.forEach { it.deleteRecursively() }
    }

    // ── Offline overlay.json persistence per station_id ──────────────────

    fun overlayFile(stationId: String): File = File(overlaysRoot, "${sanitizeKey(stationId)}.overlay.json")

    /** Reads the last accepted offline `overlay.json` for [stationId], or null if none is stored. */
    fun loadOverlay(stationId: String): String? {
        val f = overlayFile(stationId)
        if (!f.isFile) return null
        return runCatching { f.readText() }.getOrNull()?.takeIf { it.isNotBlank() }
    }

    /** Removes any persisted offline `overlay.json` for [stationId]. */
    fun clearOverlay(stationId: String) {
        overlayFile(stationId).delete()
    }

    /** What [acceptOverlay] did with an offline overlay. */
    enum class OverlayOutcome {
        /** Not newer than the stored overlay, not for this station, malformed, or refused by core. */
        Rejected,

        /** Core applied it and it is the station's stored overlay. */
        Saved,

        /**
         * Core applied it, but it could not be moved into place. The session shows it; the staged
         * copy stays on disk and [openOverlay] offers it again on the next open.
         */
        AppliedNotSaved,
    }

    /**
     * Offers an untrusted offline [overlayJson] to [session] and stores it as the station's
     * overlay when core applies it.
     *
     * Core lets an overlay without ordering metadata replace the one in force, so this checks
     * first ([admits]) that the payload is for [stationId], states its outages explicitly, and is
     * provably newer than the stored overlay. The payload is staged (`tmp` + `fsync`) before core
     * sees it, and calls are serialised so that a slower, older update cannot overwrite a newer
     * stored file.
     */
    fun acceptOverlay(stationId: String, overlayJson: String, session: JsonCaller): OverlayOutcome =
        synchronized(OVERLAY_LOCK) { acceptLocked(stationId, overlayJson, session) }

    /**
     * Restores the last accepted overlay for [stationId] into a freshly opened [session], then
     * offers any update staged by an earlier run that was never moved into place, and any
     * sideloaded `<stationId>.overlay.json` or `<entryTitle>.overlay.json` from [searchDirs].
     * The stored overlay is trusted as is, so data saved by earlier versions still loads.
     */
    fun openOverlay(stationId: String, entryTitle: String, searchDirs: List<File?>, session: JsonCaller) {
        synchronized(OVERLAY_LOCK) {
            loadOverlay(stationId)?.let { runCatching { session.call("overlay.apply", it) } }
            val prefix = stagePrefix(stationId)
            overlaysRoot.listFiles { f -> f.isFile && f.name.startsWith(prefix) && f.name.endsWith(".tmp") }
                ?.sortedBy { it.lastModified() }
                ?.forEach { staged ->
                    readCandidate(staged)?.let { acceptLocked(stationId, it, session) }
                    staged.delete()
                }
            val names = listOf("$stationId.overlay.json", "$entryTitle.overlay.json")
            for (dir in searchDirs) {
                if (dir == null || !dir.isDirectory) continue
                for (name in names) {
                    readCandidate(File(dir, name))?.let { acceptLocked(stationId, it, session) }
                }
            }
        }
    }

    /** Whether an untrusted [overlayJson] may replace the overlay stored for [stationId]. */
    private fun admits(stationId: String, overlayJson: String): Boolean {
        val incoming = OverlayStamp.ofUpdate(overlayJson, stationId) ?: return false
        val stored = loadOverlay(stationId) ?: return true
        val current = OverlayStamp.of(stored) ?: return true
        return incoming.supersedes(current, storedAtMs = overlayFile(stationId).lastModified())
    }

    private fun acceptLocked(stationId: String, overlayJson: String, session: JsonCaller): OverlayOutcome {
        if (!admits(stationId, overlayJson)) return OverlayOutcome.Rejected
        val dir = overlaysRoot.apply { mkdirs() }
        val staged = File(dir, "${stagePrefix(stationId)}${UUID.randomUUID()}.tmp")
        var keepStaged = false
        try {
            if (runCatching { writeBytesFsync(staged, overlayJson.encodeToByteArray()) }.isFailure) return OverlayOutcome.Rejected
            if (!isApplied(runCatching { session.call("overlay.apply", overlayJson) }.getOrNull())) return OverlayOutcome.Rejected
            if (runCatching { atomicMove(staged, overlayFile(stationId)) }.isSuccess) return OverlayOutcome.Saved
            keepStaged = true
            return OverlayOutcome.AppliedNotSaved
        } finally {
            if (!keepStaged) staged.delete()
        }
    }

    private fun stagePrefix(stationId: String) = ".${sanitizeKey(stationId)}.overlay-"

    private fun readCandidate(f: File): String? =
        if (f.isFile && f.length() in 2..MAX_OVERLAY_BYTES) runCatching { f.readText() }.getOrNull() else null

    private fun writePointerAtomically(dir: File, pointer: Pointer) {
        dir.mkdirs()
        val tmp = File(dir, ".$ACTIVE_POINTER.${UUID.randomUUID()}.tmp")
        try {
            val bytes = KnzJson.encodeToString(Pointer.serializer(), pointer).encodeToByteArray()
            writeBytesFsync(tmp, bytes)
            atomicMove(tmp, File(dir, ACTIVE_POINTER))
        } catch (e: Throwable) {
            tmp.delete()
            throw e
        }
    }

    companion object {
        const val DIR = "sideload"
        const val ACTIVE_POINTER = "active.json"
        const val STALE_TMP_MS = 60_000L
        const val MAX_OVERLAY_BYTES = 4L * 1024 * 1024

        /** One lock for every store instance: the overlay files and sessions are process-wide. */
        private val OVERLAY_LOCK = Any()

        fun sanitizeKey(raw: String): String {
            val cleaned = raw.trim().map { ch ->
                if (ch.isLetterOrDigit() || ch == '-' || ch == '_' || ch == '.') ch else '_'
            }.joinToString("").trim('.')
            return cleaned.ifEmpty { "default" }
        }

        /** Default structural check: valid ZIP archive containing `manifest.json`. */
        fun validateZipManifest(file: File) {
            ZipFile(file).use { zip ->
                val manifest = zip.getEntry("manifest.json")
                    ?: throw IllegalArgumentException("bundle missing manifest.json")
                if (manifest.size == 0L) {
                    throw IllegalArgumentException("bundle manifest.json is empty")
                }
            }
        }

        private fun copyFsyncAndHash(source: File, dest: File): String {
            val digest = MessageDigest.getInstance("SHA-256")
            source.inputStream().use { input ->
                FileOutputStream(dest).use { fos ->
                    val buf = ByteArray(64 * 1024)
                    while (true) {
                        val n = input.read(buf)
                        if (n < 0) break
                        digest.update(buf, 0, n)
                        fos.write(buf, 0, n)
                    }
                    fos.flush()
                    fos.fd.sync()
                }
            }
            return digest.digest().joinToString("") { "%02x".format(it) }
        }

        private fun isApplied(report: String?): Boolean = report != null && runCatching {
            KnzJson.parseToJsonElement(report).jsonObject["applied"]?.jsonPrimitive?.booleanOrNull == true
        }.getOrDefault(false)

        private fun writeBytesFsync(dest: File, bytes: ByteArray) {
            FileOutputStream(dest).use { fos ->
                fos.write(bytes)
                fos.flush()
                fos.fd.sync()
            }
        }

        private fun atomicMove(from: File, to: File) {
            try {
                Files.move(from.toPath(), to.toPath(), StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE)
            } catch (_: AtomicMoveNotSupportedException) {
                Files.move(from.toPath(), to.toPath(), StandardCopyOption.REPLACE_EXISTING)
            }
        }
    }
}

/**
 * The ordering metadata of an `overlay.json`, read the way core reads it: `overlay_seq` orders two
 * overlays when both carry one, otherwise `generated_at` (RFC 3339, to the millisecond) does.
 */
internal data class OverlayStamp(val seq: Long?, val generatedAtMs: Long?) {
    /**
     * Whether this update is provably newer than [current], the stored overlay accepted at
     * [storedAtMs]. Core would let an update in whenever the two cannot be ordered; here that
     * update is refused, except that a dated update may replace an undated overlay stored by an
     * earlier version once it was generated after that overlay was stored.
     */
    fun supersedes(current: OverlayStamp, storedAtMs: Long): Boolean = when {
        seq != null && current.seq != null -> seq > current.seq
        generatedAtMs != null && current.generatedAtMs != null -> generatedAtMs > current.generatedAtMs
        generatedAtMs != null && current.seq == null && current.generatedAtMs == null -> generatedAtMs > storedAtMs
        else -> false
    }

    companion object {
        /** The stamp of a stored overlay, or null if it is not a JSON object with usable stamps. */
        fun of(json: String): OverlayStamp? = parseObject(json)?.let(::stampOf)

        /**
         * The stamp of an untrusted update for [stationId], or null unless it names that station,
         * lists its `outages` (an empty list is an explicit all-clear), and carries an ordering stamp.
         */
        fun ofUpdate(json: String, stationId: String): OverlayStamp? {
            if (json.length > SideloadStore.MAX_OVERLAY_BYTES) return null
            val obj = parseObject(json) ?: return null
            val station = obj["station_id"] as? JsonPrimitive ?: return null
            if (!station.isString || station.content != stationId) return null
            if (obj["outages"] !is JsonArray) return null
            return stampOf(obj)?.takeIf { it.seq != null || it.generatedAtMs != null }
        }

        private fun parseObject(json: String): JsonObject? =
            runCatching { KnzJson.parseToJsonElement(json) }.getOrNull() as? JsonObject

        private fun stampOf(obj: JsonObject): OverlayStamp? {
            val seq = when (val v = obj["overlay_seq"]) {
                null, JsonNull -> null
                is JsonPrimitive -> if (v.isString) return null else v.content.toLongOrNull()?.takeIf { it >= 0 } ?: return null
                else -> return null
            }
            val generated = when (val v = obj["generated_at"]) {
                null, JsonNull -> null
                is JsonPrimitive -> if (v.isString) parseRfc3339(v.content) ?: return null else return null
                else -> return null
            }
            return OverlayStamp(seq, generated)
        }

        /** Unix milliseconds of an RFC 3339 timestamp; the same grammar as core's `parse_rfc3339`. */
        fun parseRfc3339(s: String): Long? {
            if (s.length < 20) return null
            fun num(from: Int, to: Int): Long? {
                if (to > s.length || from >= to) return null
                var acc = 0L
                for (i in from until to) {
                    val c = s[i]
                    if (c !in '0'..'9') return null
                    acc = acc * 10 + (c - '0')
                }
                return acc
            }
            val year = num(0, 4) ?: return null
            val month = num(5, 7) ?: return null
            val day = num(8, 10) ?: return null
            val hour = num(11, 13) ?: return null
            val minute = num(14, 16) ?: return null
            val second = num(17, 19) ?: return null
            if (s[4] != '-' || s[7] != '-' || s[10] !in "Tt " || s[13] != ':' || s[16] != ':') return null
            if (month !in 1..12 || day !in 1..31 || hour > 23 || minute > 59 || second > 60) return null
            var i = 19
            var millis = 0L
            if (s.getOrNull(i) == '.') {
                i++
                val start = i
                while (s.getOrNull(i)?.isAsciiDigit() == true) {
                    if (i - start < 3) millis += (s[i] - '0') * longArrayOf(100, 10, 1)[i - start]
                    i++
                }
                if (i == start) return null
            }
            val offsetMin = when (s.getOrNull(i)) {
                'Z', 'z' -> if (i + 1 == s.length) 0L else return null
                '+', '-' -> {
                    if (i + 6 != s.length || s[i + 3] != ':') return null
                    val h = num(i + 1, i + 3) ?: return null
                    val m = num(i + 4, i + 6) ?: return null
                    if (h > 23 || m > 59) return null
                    (h * 60 + m) * if (s[i] == '-') -1 else 1
                }
                else -> return null
            }
            val y = if (month <= 2) year - 1 else year
            val era = Math.floorDiv(y, 400L)
            val yoe = Math.floorMod(y, 400L)
            val doy = (153 * (month + if (month > 2) -3 else 9) + 2) / 5 + day - 1
            val doe = yoe * 365 + yoe / 4 - yoe / 100 + doy
            val days = era * 146_097 + doe - 719_468
            return (days * 86_400 + hour * 3_600 + minute * 60 + second - offsetMin * 60) * 1_000 + millis
        }

        private fun Char.isAsciiDigit() = this in '0'..'9'
    }
}

/** What [acceptOverlayReporting] did, and core's `overlay.apply` report when the overlay took. */
data class AcceptedOverlay(val outcome: SideloadStore.OverlayOutcome, val report: String?)

/**
 * [SideloadStore.acceptOverlay], also returning core's `overlay.apply` report when core applied
 * the overlay (saved or not). The report carries what the overlay did to a trip in progress: the
 * replanned or withdrawn route, and the trip's one-shot cues about it.
 */
fun SideloadStore.acceptOverlayReporting(stationId: String, overlayJson: String, session: JsonCaller): AcceptedOverlay {
    var report: String? = null
    val outcome = acceptOverlay(stationId, overlayJson) { method, payload ->
        session.call(method, payload).also { if (method == "overlay.apply") report = it }
    }
    return AcceptedOverlay(outcome, report.takeIf { outcome != SideloadStore.OverlayOutcome.Rejected })
}
