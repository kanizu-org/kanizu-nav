package dev.kanizu.nav

import dev.kanizu.nav.core.JsonCaller
import dev.kanizu.nav.core.KnzJson
import kotlinx.serialization.Serializable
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

    /**
     * Applies [overlayJson] to [session] and stores it as the station's last accepted overlay.
     *
     * Core validates the payload, the station and the sequence; only a report with
     * `applied=true` replaces the stored file. The replacement is staged (`tmp` + `fsync`)
     * before core sees it, so a failed write leaves both the session and storage on the last
     * accepted overlay. Returns true when core accepted the overlay.
     */
    fun acceptOverlay(stationId: String, overlayJson: String, session: JsonCaller): Boolean {
        val dir = overlaysRoot.apply { mkdirs() }
        val tmp = File(dir, ".overlay-${UUID.randomUUID()}.tmp")
        try {
            if (runCatching { writeBytesFsync(tmp, overlayJson.encodeToByteArray()) }.isFailure) return false
            if (!isApplied(runCatching { session.call("overlay.apply", overlayJson) }.getOrNull())) return false
            // Core now holds this overlay; a failed rename leaves the previous file for the next launch.
            runCatching { atomicMove(tmp, overlayFile(stationId)) }
            return true
        } finally {
            tmp.delete()
        }
    }

    /**
     * Restores the last accepted overlay for [stationId] into a freshly opened [session], then
     * offers a sideloaded `<stationId>.overlay.json` or `<entryTitle>.overlay.json` from
     * [searchDirs]. Restoring first lets core reject a sidecar that is older than, or not for,
     * the overlay already in force, so a bad sidecar never displaces it.
     */
    fun openOverlay(stationId: String, entryTitle: String, searchDirs: List<File?>, session: JsonCaller) {
        loadOverlay(stationId)?.let { runCatching { session.call("overlay.apply", it) } }
        val candidates = listOf("$stationId.overlay.json", "$entryTitle.overlay.json")
        for (dir in searchDirs) {
            if (dir == null || !dir.isDirectory) continue
            for (name in candidates) {
                val f = File(dir, name)
                if (!f.isFile || f.length() !in 2..MAX_OVERLAY_BYTES) continue
                val text = runCatching { f.readText() }.getOrNull() ?: continue
                if (acceptOverlay(stationId, text, session)) return
            }
        }
    }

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
