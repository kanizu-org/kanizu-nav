package dev.kanizu.nav

import dev.kanizu.nav.core.JsonCaller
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

    @Test
    fun offlineOverlayPersistsPerStationIdAndReappliesOnReopen() {
        val store = SideloadStore(dir.newFolder("store-ov"))
        val overlayA = """{"station_id":"station-alpha","outages":[{"asset_id":"ev-a"}]}"""
        val overlayB = """{"station_id":"station-beta","outages":[{"asset_id":"ev-b"}]}"""

        store.saveOverlay("station-alpha", overlayA)
        store.saveOverlay("station-beta", overlayB)

        assertEquals(overlayA, store.loadOverlay("station-alpha"))
        assertEquals(overlayB, store.loadOverlay("station-beta"))
        assertNull(store.loadOverlay("station-gamma"))

        // Simulate offline reopen applying persisted overlay to a fresh session.
        val applied = mutableListOf<Pair<String, String>>()
        val fakeSession = JsonCaller { method, payload ->
            applied += method to payload
            """{"applied":1}"""
        }
        assertTrue(store.reapplyOverlay("station-alpha", fakeSession))
        assertEquals(listOf("overlay.apply" to overlayA), applied)
        assertFalse(store.reapplyOverlay("station-gamma", fakeSession))

        store.clearOverlay("station-alpha")
        assertNull(store.loadOverlay("station-alpha"))
        assertEquals(overlayB, store.loadOverlay("station-beta"))
    }
}
