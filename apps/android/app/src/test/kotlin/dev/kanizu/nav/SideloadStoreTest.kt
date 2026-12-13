package dev.kanizu.nav

import dev.kanizu.nav.core.JsonCaller
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import kotlin.concurrent.thread
import java.io.File
import java.io.FileOutputStream
import java.time.Instant
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream

class SideloadStoreTest {
    @get:Rule val dir = TemporaryFolder()

    private fun makeBundle(name: String, manifestContent: String, extraPayload: String = "v1"): File {
        val file = dir.newFile(name)
        ZipOutputStream(FileOutputStream(file)).use { zip ->
            zip.putNextEntry(ZipEntry("manifest.json"))
            zip.write(manifestContent.encodeToByteArray())
            zip.closeEntry()
            zip.putNextEntry(ZipEntry("data.bin"))
            zip.write(extraPayload.encodeToByteArray())
            zip.closeEntry()
        }
        return file
    }

    @Test
    fun atomicContentAddressedInstallNeverOverwritesInPlaceAndLeavesNoTemps() {
        val store = SideloadStore(dir.newFolder("store"))
        val srcV1 = makeBundle("station_v1.knznav", """{"station_id":"demo-central","version":1}""", "payload-1")
        val srcV2 = makeBundle("station_v2.knznav", """{"station_id":"demo-central","version":2}""", "payload-2")

        val r1 = store.install("demo.knznav", srcV1, sourceStamp = "stamp-1")
        assertFalse(r1.reused)
        assertEquals(64, r1.hash.length)
        assertTrue(r1.file.isFile)
        assertEquals("${r1.hash}.knznav", r1.file.name)
        assertNull(r1.pointer.previous)

        // Same sourceStamp reuses active file without touching disk.
        val r1Again = store.install("demo.knznav", srcV1, sourceStamp = "stamp-1")
        assertTrue(r1Again.reused)
        assertEquals(r1.hash, r1Again.hash)

        // Installing v2 writes to a NEW content-addressed path, keeping v1 intact (SIGBUS-safe) as `previous`.
        val v1BytesBefore = r1.file.readBytes()
        val r2 = store.install("demo.knznav", srcV2, sourceStamp = "stamp-2")
        assertFalse(r2.reused)
        assertNotEquals(r1.hash, r2.hash)
        assertEquals(r1.hash, r2.pointer.previous)
        assertEquals(r2.hash, r2.pointer.active)
        assertTrue("v1 file remains untouched for open mmap readers", r1.file.isFile)
        assertTrue(v1BytesBefore.contentEquals(r1.file.readBytes()))

        // Zero stray .tmp files left behind.
        val temps = store.stationDir("demo.knznav").listFiles { f -> f.extension == "tmp" }.orEmpty()
        assertTrue("no temp files left behind", temps.isEmpty())
    }

    @Test
    fun validationFailureRejectsBadBundleWithoutDisturbingActivePointer() {
        val store = SideloadStore(dir.newFolder("store-val"))
        val good = makeBundle("good.knznav", """{"station_id":"demo-central"}""", "ok")
        val corrupt = dir.newFile("corrupt.knznav").apply { writeBytes("not a zip archive".encodeToByteArray()) }

        val installed = store.install("demo.knznav", good, sourceStamp = "good-1")
        val failed = runCatching { store.install("demo.knznav", corrupt, sourceStamp = "bad-2") }
        assertTrue(failed.isFailure)

        val ptr = store.readPointer("demo.knznav")
        assertNotNull(ptr)
        assertEquals(installed.hash, ptr!!.active)
        assertNull(ptr.previous)
        val temps = store.stationDir("demo.knznav").listFiles { f -> f.extension == "tmp" }.orEmpty()
        assertTrue(temps.isEmpty())
    }

    @Test
    fun automaticRollbackOnCorruptOpenPersistsHealthyPreviousPointer() {
        val store = SideloadStore(dir.newFolder("store-rb"))
        val v1 = makeBundle("rb_v1.knznav", """{"station_id":"demo-central","v":1}""", "healthy-v1")
        val v2 = makeBundle("rb_v2.knznav", """{"station_id":"demo-central","v":2}""", "bad-semantic-v2")

        val r1 = store.install("demo.knznav", v1, sourceStamp = "s1")
        val r2 = store.install("demo.knznav", v2, sourceStamp = "s2")
        assertEquals(r2.hash, store.readPointer("demo.knznav")?.active)
        assertEquals(r1.hash, store.readPointer("demo.knznav")?.previous)

        // Opening v2 fails at knz-core semantic open -> automatically rolls back to v1!
        val opened = store.openWithRollback("demo.knznav") { file ->
            if (file.nameWithoutExtension == r2.hash) error("corrupt graph checksum")
            file.nameWithoutExtension
        }
        assertTrue(opened.rolledBack)
        assertEquals(r1.hash, opened.hash)
        assertEquals(r1.hash, opened.value)

        // Rollback pointer is persisted with rejectedStamp so subsequent opens go directly to v1.
        val ptrAfter = store.readPointer("demo.knznav")
        assertEquals(r1.hash, ptrAfter?.active)
        assertNull(ptrAfter?.previous)
        assertEquals("s2", ptrAfter?.rejectedStamp)

        // Re-opening the same bad source stamp short-circuits cleanly to healthy v1 with zero re-install.
        var validateCalls = 0
        val skippedBad = store.install("demo.knznav", v2, sourceStamp = "s2") {
            validateCalls++
            SideloadStore.validateZipManifest(it)
        }
        assertTrue(skippedBad.reused)
        assertEquals(r1.hash, skippedBad.hash)
        assertEquals(0, validateCalls)

        val reopen = store.openWithRollback("demo.knznav") { it.nameWithoutExtension }
        assertFalse(reopen.rolledBack)
        assertEquals(r1.hash, reopen.hash)

        // A new fixed bundle with a new source stamp installs normally and clears rejectedStamp.
        val v3 = makeBundle("rb_v3.knznav", """{"station_id":"demo-central","v":3}""", "fixed-v3")
        val r3 = store.install("demo.knznav", v3, sourceStamp = "s3")
        assertFalse(r3.reused)
        assertEquals(r3.hash, r3.pointer.active)
        assertEquals(r1.hash, r3.pointer.previous)
        assertNull(r3.pointer.rejectedStamp)
    }

    @Test
    fun deferredGcPreservesActivePreviousAndInUseHashes() {
        val store = SideloadStore(dir.newFolder("store-gc"))
        val v1 = makeBundle("gc_v1.knznav", """{"v":1}""", "p1")
        val v2 = makeBundle("gc_v2.knznav", """{"v":2}""", "p2")
        val v3 = makeBundle("gc_v3.knznav", """{"v":3}""", "p3")

        val r1 = store.install("demo.knznav", v1, sourceStamp = "s1")
        val r2 = store.install("demo.knznav", v2, sourceStamp = "s2")
        val r3 = store.install("demo.knznav", v3, sourceStamp = "s3")

        // While v1 is still open (inUse), GC must not delete it.
        assertEquals(0, store.gc("demo.knznav", inUseHashes = setOf(r1.hash)))
        assertTrue(r1.file.isFile)
        assertTrue(r2.file.isFile)
        assertTrue(r3.file.isFile)

        // Once v1 is closed, GC deletes v1 while retaining active (v3) and previous (v2).
        assertEquals(1, store.gc("demo.knznav", inUseHashes = setOf(r3.hash)))
        assertFalse(r1.file.isFile)
        assertTrue(r2.file.isFile)
        assertTrue(r3.file.isFile)
    }

    /**
     * Answers `overlay.apply` the way core does: malformed JSON and another station's overlay are
     * errors; `overlay_seq` orders two overlays when both carry one, otherwise `generated_at` does,
     * and an overlay that cannot be ordered is let in. [mask] is the overlay in force.
     */
    private class FakeOverlayCore(private val stationId: String = "station-alpha") : JsonCaller {
        var mask: String? = null
        val payloads = mutableListOf<String>()
        var afterApply: (String) -> Unit = {}
        private var seq: Long? = null
        private var generatedAt: Long? = null

        override fun call(method: String, payload: String): String {
            assertEquals("overlay.apply", method)
            payloads += payload
            val overlay = Json.parseToJsonElement(payload).jsonObject
            overlay["station_id"]?.jsonPrimitive?.content?.let { require(it == stationId) { "station mismatch" } }
            val nextSeq = overlay["overlay_seq"]?.jsonPrimitive?.long
            val nextAt = overlay["generated_at"]?.jsonPrimitive?.content?.let { Instant.parse(it).toEpochMilli() }
            val newer = when {
                mask == null -> true
                seq != null && nextSeq != null -> nextSeq > seq!!
                generatedAt != null && nextAt != null -> nextAt > generatedAt!!
                else -> true
            }
            if (!newer) return """{"applied":false,"changed":false}"""
            seq = nextSeq
            generatedAt = nextAt
            mask = payload
            afterApply(payload)
            return """{"applied":true,"changed":true}"""
        }
    }

    private fun overlay(
        seq: Int?,
        station: String? = "station-alpha",
        generatedAt: String? = null,
        outages: List<String>? = listOf("ev-$seq"),
    ): String = buildList {
        station?.let { add("\"station_id\":\"$it\"") }
        generatedAt?.let { add("\"generated_at\":\"$it\"") }
        seq?.let { add("\"overlay_seq\":$it") }
        outages?.let { ids -> add("\"outages\":[" + ids.joinToString(",") { "{\"asset_id\":\"$it\"}" } + "]") }
    }.joinToString(",", "{", "}")

    private fun sidecarDir(name: String, text: String): File =
        dir.newFolder().also { File(it, name).writeText(text) }

    private val saved = SideloadStore.OverlayOutcome.Saved
    private val rejected = SideloadStore.OverlayOutcome.Rejected

    @Test
    fun acceptedOverlayPersistsPerStationAndIsRestoredOnReopen() {
        val store = SideloadStore(dir.newFolder("store-ov"))
        val alpha = overlay(5)
        val beta = overlay(2, station = "station-beta")
        assertEquals(saved, store.acceptOverlay("station-alpha", alpha, FakeOverlayCore()))
        assertEquals(saved, store.acceptOverlay("station-beta", beta, FakeOverlayCore("station-beta")))
        assertEquals(alpha, store.loadOverlay("station-alpha"))
        assertEquals(beta, store.loadOverlay("station-beta"))

        val reopened = FakeOverlayCore()
        store.openOverlay("station-alpha", "Alpha", emptyList(), reopened)
        assertEquals(alpha, reopened.mask)

        val other = FakeOverlayCore("station-gamma")
        store.openOverlay("station-gamma", "Gamma", emptyList(), other)
        assertNull(other.mask)
        assertTrue(other.payloads.isEmpty())
    }

    /** Payloads that core accepts, or would accept over an undated overlay, but must not replace stored closures. */
    private val unsafeUpdates = mapOf(
        "empty object" to "{}",
        "outages only" to """{"outages":[]}""",
        "station only" to """{"station_id":"station-alpha"}""",
        "undated all-clear" to overlay(null, outages = emptyList()),
        "undated closures" to overlay(null),
        "no outages list" to """{"station_id":"station-alpha","overlay_seq":9}""",
        "no station" to overlay(9, station = null),
        "truncated" to overlay(9).dropLast(7),
        "wrong station" to overlay(9, station = "station-beta"),
        "older sequence" to overlay(4),
        "same sequence" to overlay(5).replace("ev-5", "ev-other"),
        "dated, stored has only a sequence" to overlay(null, generatedAt = "2099-01-01T00:00:00Z"),
        "bad timestamp" to overlay(9, generatedAt = "yesterday"),
        "not an object" to "[]",
    )

    @Test
    fun coldRestartWithUnsafeSidecarKeepsLastAcceptedOverlay() {
        val good = overlay(5)
        for ((label, text) in unsafeUpdates) {
            val store = SideloadStore(dir.newFolder())
            assertEquals(saved, store.acceptOverlay("station-alpha", good, FakeOverlayCore()))

            val restarted = FakeOverlayCore()
            store.openOverlay("station-alpha", "Alpha", listOf(sidecarDir("station-alpha.overlay.json", text)), restarted)

            assertEquals("$label: mask", good, restarted.mask)
            assertEquals("$label: storage", good, store.loadOverlay("station-alpha"))
            assertEquals("$label: only the stored overlay reaches core", listOf(good), restarted.payloads)
            assertNoTemps(store)
        }
    }

    @Test
    fun directApplyOfUnsafeUpdateKeepsLastAcceptedOverlay() {
        val good = overlay(5)
        for ((label, text) in unsafeUpdates) {
            val store = SideloadStore(dir.newFolder())
            val session = FakeOverlayCore()
            assertEquals(saved, store.acceptOverlay("station-alpha", good, session))

            assertEquals(label, rejected, store.acceptOverlay("station-alpha", text, session))

            assertEquals("$label: mask", good, session.mask)
            assertEquals("$label: storage", good, store.loadOverlay("station-alpha"))
            assertNoTemps(store)
        }
    }

    @Test
    fun explicitNewerAllClearReplacesClosuresAndSurvivesRestart() {
        val store = SideloadStore(dir.newFolder("store-clear"))
        assertEquals(saved, store.acceptOverlay("station-alpha", overlay(5), FakeOverlayCore()))
        val allClear = overlay(6, outages = emptyList())

        val restarted = FakeOverlayCore()
        store.openOverlay("station-alpha", "Alpha", listOf(sidecarDir("Alpha.overlay.json", allClear)), restarted)
        assertEquals(allClear, restarted.mask)

        val again = FakeOverlayCore()
        store.openOverlay("station-alpha", "Alpha", emptyList(), again)
        assertEquals(listOf(allClear), again.payloads)
        assertEquals(allClear, again.mask)
    }

    @Test
    fun timestampsOrderUpdatesWithoutSequenceNumbers() {
        val store = SideloadStore(dir.newFolder("store-ts"))
        val session = FakeOverlayCore()
        val first = overlay(null, generatedAt = "2026-12-04T08:16:11.250Z")
        assertEquals(saved, store.acceptOverlay("station-alpha", first, session))

        // The same instant in JST, and an earlier one, are not newer.
        assertEquals(rejected, store.acceptOverlay("station-alpha", overlay(null, generatedAt = "2026-12-04T17:16:11.250+09:00", outages = emptyList()), session))
        assertEquals(rejected, store.acceptOverlay("station-alpha", overlay(null, generatedAt = "2026-12-04T08:16:11Z", outages = emptyList()), session))
        // A sequence-only update cannot be ordered against a timestamp-only overlay.
        assertEquals(rejected, store.acceptOverlay("station-alpha", overlay(7, outages = emptyList()), session))
        assertEquals(first, store.loadOverlay("station-alpha"))

        val later = overlay(null, generatedAt = "2026-12-04T08:16:11.251Z", outages = emptyList())
        assertEquals(saved, store.acceptOverlay("station-alpha", later, session))
        assertEquals(later, session.mask)

        // With both stamps stored, an update that carries only a later timestamp is ordered by it, as in core.
        val both = overlay(3, generatedAt = "2026-12-05T00:00:00Z")
        assertEquals(saved, store.acceptOverlay("station-alpha", both, session))
        val dated = overlay(null, generatedAt = "2026-12-05T00:00:01Z")
        assertEquals(saved, store.acceptOverlay("station-alpha", dated, session))

        val restarted = FakeOverlayCore()
        store.openOverlay("station-alpha", "Alpha", emptyList(), restarted)
        assertEquals(dated, restarted.mask)
    }

    @Test
    fun legacyUndatedStoredOverlayStillLoadsAndYieldsOnlyToLaterDatedUpdates() {
        val store = SideloadStore(dir.newFolder("store-legacy"))
        val legacy = """{"outages":[{"asset_id":"ev-legacy"}]}"""
        store.overlayFile("station-alpha").apply { parentFile!!.mkdirs(); writeText(legacy) }
        store.overlayFile("station-alpha").setLastModified(Instant.parse("2026-06-01T00:00:00Z").toEpochMilli())

        val restarted = FakeOverlayCore()
        store.openOverlay("station-alpha", "Alpha", emptyList(), restarted)
        assertEquals(legacy, restarted.mask)

        assertEquals(rejected, store.acceptOverlay("station-alpha", overlay(9), restarted))
        assertEquals(rejected, store.acceptOverlay("station-alpha", overlay(9, generatedAt = "2026-05-31T23:59:59Z"), restarted))
        assertEquals(legacy, store.loadOverlay("station-alpha"))

        val newer = overlay(9, generatedAt = "2026-06-01T00:00:01Z")
        assertEquals(saved, store.acceptOverlay("station-alpha", newer, restarted))
        assertEquals(newer, restarted.mask)
        assertEquals(newer, store.loadOverlay("station-alpha"))
    }

    @Test
    fun freshSidecarReplacesStoredOverlayAfterRestore() {
        val store = SideloadStore(dir.newFolder("store-fresh"))
        assertEquals(saved, store.acceptOverlay("station-alpha", overlay(5), FakeOverlayCore()))

        val restarted = FakeOverlayCore()
        store.openOverlay("station-alpha", "Alpha", listOf(null, sidecarDir("Alpha.overlay.json", overlay(6))), restarted)

        assertEquals(listOf(overlay(5), overlay(6)), restarted.payloads)
        assertEquals(overlay(6), restarted.mask)
        assertEquals(overlay(6), store.loadOverlay("station-alpha"))
        assertNoTemps(store)
    }

    @Test
    fun coldStartWithoutStoredOverlayIngestsSidecar() {
        val store = SideloadStore(dir.newFolder("store-cold"))
        val session = FakeOverlayCore()
        store.openOverlay("station-alpha", "Alpha", listOf(sidecarDir("station-alpha.overlay.json", overlay(1))), session)
        assertEquals(overlay(1), session.mask)
        assertEquals(overlay(1), store.loadOverlay("station-alpha"))
    }

    @Test
    fun acceptOverlayRespectsAppliedFalse() {
        val store = SideloadStore(dir.newFolder("store-stale"))
        val session = FakeOverlayCore()
        assertEquals(saved, store.acceptOverlay("station-alpha", overlay(5), session))
        // A newer overlay held only by the session (for example from the network) outranks the update.
        session.call("overlay.apply", overlay(8))

        assertEquals(rejected, store.acceptOverlay("station-alpha", overlay(6), session))

        assertEquals(overlay(8), session.mask)
        assertEquals(overlay(5), store.loadOverlay("station-alpha"))
        assertNoTemps(store)
    }

    @Test
    fun failedWriteLeavesSessionAndStorageOnLastAcceptedOverlay() {
        val store = SideloadStore(dir.newFolder("store-ro"))
        val session = FakeOverlayCore()
        assertEquals(saved, store.acceptOverlay("station-alpha", overlay(5), session))
        val overlays = store.overlayFile("station-alpha").parentFile!!
        assertTrue(overlays.setWritable(false))
        try {
            assertEquals(rejected, store.acceptOverlay("station-alpha", overlay(6), session))
        } finally {
            overlays.setWritable(true)
        }
        assertEquals(listOf(overlay(5)), session.payloads)
        assertEquals(overlay(5), session.mask)
        assertEquals(overlay(5), store.loadOverlay("station-alpha"))
    }

    @Test
    fun failedRenameIsReportedAndRecoveredOnColdRestart() {
        val store = SideloadStore(dir.newFolder("store-rename"))
        assertEquals(saved, store.acceptOverlay("station-alpha", overlay(5), FakeOverlayCore()))
        val target = store.overlayFile("station-alpha")
        // A non-empty directory in the target's place makes the final rename fail.
        target.delete()
        File(target, "blocker").apply { parentFile!!.mkdirs(); writeText("x") }

        val session = FakeOverlayCore()
        assertEquals(SideloadStore.OverlayOutcome.AppliedNotSaved, store.acceptOverlay("station-alpha", overlay(6), session))
        assertEquals(overlay(6), session.mask)

        target.deleteRecursively()
        target.writeText(overlay(5))
        val restarted = FakeOverlayCore()
        store.openOverlay("station-alpha", "Alpha", emptyList(), restarted)
        assertEquals(listOf(overlay(5), overlay(6)), restarted.payloads)
        assertEquals(overlay(6), restarted.mask)
        assertEquals(overlay(6), store.loadOverlay("station-alpha"))
        assertNoTemps(store)
    }

    @Test
    fun concurrentUpdatesLeaveTheNewestStored() {
        val store = SideloadStore(dir.newFolder("store-race"))
        val other = SideloadStore(store.overlayFile("station-alpha").parentFile!!.parentFile!!)
        val session = FakeOverlayCore()
        assertEquals(saved, store.acceptOverlay("station-alpha", overlay(5), session))

        // While overlay 6 sits between core and its rename, overlay 7 arrives through another store.
        var racer: Thread? = null
        session.afterApply = { payload ->
            if (payload == overlay(6)) {
                racer = thread { other.acceptOverlay("station-alpha", overlay(7), session) }
                racer!!.join(300)
            }
        }
        assertEquals(saved, store.acceptOverlay("station-alpha", overlay(6), session))
        racer!!.join()

        assertEquals(overlay(7), session.mask)
        assertEquals(overlay(7), store.loadOverlay("station-alpha"))
        assertNoTemps(store)
    }

    @Test
    fun timestampParsingMatchesCore() {
        assertEquals(0L, OverlayStamp.parseRfc3339("1970-01-01T00:00:00Z"))
        assertEquals(951_868_800_000L, OverlayStamp.parseRfc3339("2000-03-01T00:00:00Z"))
        assertEquals(1_796_372_171_000L, OverlayStamp.parseRfc3339("2026-12-04T17:16:11+09:00"))
        assertEquals(1_796_372_171_250L, OverlayStamp.parseRfc3339("2026-12-04T08:16:11.250Z"))
        assertEquals(1_796_372_171_500L, OverlayStamp.parseRfc3339("2026-12-04T08:16:11.5Z"))
        assertEquals(1_796_372_171_000L, OverlayStamp.parseRfc3339("2026-12-04 08:16:11z"))
        for (bad in listOf("2026-12-04", "2026-12-04T08:16:11", "2026-13-04T08:16:11Z", "2026-12-04T08:16:11.Z", "2026-12-04T08:16:11+0900")) {
            assertNull(bad, OverlayStamp.parseRfc3339(bad))
        }
    }

    @Test
    fun acceptOverlayReportingReturnsCoreReportOnlyWhenApplied() {
        val store = SideloadStore(dir.newFolder("store-report"))
        val session = FakeOverlayCore()
        val applied = """{"applied":true,"changed":true}"""

        assertEquals(AcceptedOverlay(saved, applied), store.acceptOverlayReporting("station-alpha", overlay(5), session))
        // Not newer: never offered to core, so there is no report to follow.
        assertEquals(AcceptedOverlay(rejected, null), store.acceptOverlayReporting("station-alpha", overlay(4), session))
        // Offered, but core keeps a newer overlay it holds: its report is not followed either.
        session.call("overlay.apply", overlay(8))
        assertEquals(AcceptedOverlay(rejected, null), store.acceptOverlayReporting("station-alpha", overlay(6), session))
        assertEquals(overlay(5), store.loadOverlay("station-alpha"))
        assertNoTemps(store)
    }

    @Test
    fun acceptOverlayReportingReturnsCoreReportWhenAppliedButNotSaved() {
        val store = SideloadStore(dir.newFolder("store-report-unsaved"))
        assertEquals(saved, store.acceptOverlay("station-alpha", overlay(5), FakeOverlayCore()))
        val target = store.overlayFile("station-alpha")
        target.delete()
        File(target, "blocker").apply { parentFile!!.mkdirs(); writeText("x") }
        val session = FakeOverlayCore()

        val accepted = store.acceptOverlayReporting("station-alpha", overlay(6), session)

        assertEquals(AcceptedOverlay(SideloadStore.OverlayOutcome.AppliedNotSaved, """{"applied":true,"changed":true}"""), accepted)
        assertEquals(overlay(6), session.mask)
    }

    private fun assertNoTemps(store: SideloadStore) {
        val overlays = store.overlayFile("station-alpha").parentFile!!
        assertEquals(emptyList<String>(), overlays.list()!!.filter { it.endsWith(".tmp") })
    }
}
