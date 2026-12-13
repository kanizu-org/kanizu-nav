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
import java.io.File
import java.io.FileOutputStream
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
     * errors, and an overlay whose sequence is not newer than the applied one returns `applied=false`.
     * [mask] is the overlay currently in force.
     */
    private class FakeOverlayCore(private val stationId: String = "station-alpha") : JsonCaller {
        var mask: String? = null
        val payloads = mutableListOf<String>()
        private var seq: Long? = null

        override fun call(method: String, payload: String): String {
            assertEquals("overlay.apply", method)
            payloads += payload
            val overlay = Json.parseToJsonElement(payload).jsonObject
            overlay["station_id"]?.jsonPrimitive?.content?.let { require(it == stationId) { "station mismatch" } }
            val next = overlay["overlay_seq"]?.jsonPrimitive?.long
            val current = seq
            if (current != null && next != null && next <= current) return """{"applied":false,"changed":false}"""
            seq = next
            mask = payload
            return """{"applied":true,"changed":true}"""
        }
    }

    private fun overlay(seq: Int, station: String = "station-alpha") =
        """{"station_id":"$station","overlay_seq":$seq,"outages":[{"asset_id":"ev-$seq"}]}"""

    private fun sidecarDir(name: String, text: String): File =
        dir.newFolder().also { File(it, name).writeText(text) }

    @Test
    fun acceptedOverlayPersistsPerStationAndIsRestoredOnReopen() {
        val store = SideloadStore(dir.newFolder("store-ov"))
        val alpha = overlay(5)
        val beta = overlay(2, station = "station-beta")
        assertTrue(store.acceptOverlay("station-alpha", alpha, FakeOverlayCore()))
        assertTrue(store.acceptOverlay("station-beta", beta, FakeOverlayCore("station-beta")))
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

    @Test
    fun restartWithBadSidecarKeepsLastAcceptedOverlay() {
        val good = overlay(5)
        val bad = mapOf(
            "truncated" to good.dropLast(7),
            "wrong station" to overlay(9, station = "station-beta"),
            "older sequence" to overlay(4),
            "same sequence" to overlay(5).replace("ev-5", "ev-other"),
            "not an object" to "[]",
        )
        for ((label, text) in bad) {
            val store = SideloadStore(dir.newFolder())
            assertTrue(store.acceptOverlay("station-alpha", good, FakeOverlayCore()))

            val restarted = FakeOverlayCore()
            store.openOverlay("station-alpha", "Alpha", listOf(sidecarDir("station-alpha.overlay.json", text)), restarted)

            assertEquals("$label: mask", good, restarted.mask)
            assertEquals("$label: storage", good, store.loadOverlay("station-alpha"))
            assertEquals("$label: restored before the sidecar", good, restarted.payloads.first())
            assertNoTemps(store)
        }
    }

    @Test
    fun freshSidecarReplacesStoredOverlayAfterRestore() {
        val store = SideloadStore(dir.newFolder("store-fresh"))
        assertTrue(store.acceptOverlay("station-alpha", overlay(5), FakeOverlayCore()))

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
        assertTrue(store.acceptOverlay("station-alpha", overlay(5), session))

        assertFalse(store.acceptOverlay("station-alpha", overlay(4), session))
        assertFalse(store.acceptOverlay("station-alpha", "{\"station_id\":", session))
        assertFalse(store.acceptOverlay("station-alpha", overlay(9, station = "station-beta"), session))

        assertEquals(overlay(5), session.mask)
        assertEquals(overlay(5), store.loadOverlay("station-alpha"))
        assertNoTemps(store)
    }

    @Test
    fun failedWriteLeavesSessionAndStorageOnLastAcceptedOverlay() {
        val store = SideloadStore(dir.newFolder("store-ro"))
        val session = FakeOverlayCore()
        assertTrue(store.acceptOverlay("station-alpha", overlay(5), session))
        val overlays = store.overlayFile("station-alpha").parentFile!!
        assertTrue(overlays.setWritable(false))
        try {
            assertFalse(store.acceptOverlay("station-alpha", overlay(6), session))
        } finally {
            overlays.setWritable(true)
        }
        assertEquals(listOf(overlay(5)), session.payloads)
        assertEquals(overlay(5), session.mask)
        assertEquals(overlay(5), store.loadOverlay("station-alpha"))
    }

    private fun assertNoTemps(store: SideloadStore) {
        val overlays = store.overlayFile("station-alpha").parentFile!!
        assertEquals(emptyList<String>(), overlays.list()!!.filter { it.endsWith(".tmp") })
    }
}
