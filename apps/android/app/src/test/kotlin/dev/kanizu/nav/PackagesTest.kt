package dev.kanizu.nav

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.zip.ZipEntry
import java.util.zip.ZipException
import java.util.zip.ZipOutputStream

class PackagesTest {
    @get:Rule val dir = TemporaryFolder()

    private val pushed by lazy { dir.newFolder("external") }
    private val private by lazy { dir.newFolder("files") }

    private fun pkg(name: String, bytes: ByteArray): File = File(pushed, name).apply { writeBytes(bytes) }

    private fun bundle(version: Int) = ByteArrayOutputStream().apply {
        ZipOutputStream(this).use { zip ->
            zip.putNextEntry(ZipEntry("manifest.json"))
            zip.write("""{"station_id":"demo","version":$version}""".encodeToByteArray())
        }
    }.toByteArray()

    private fun importBytes(name: String?, bytes: ByteArray) =
        Packages.importDocument(private, name, { bytes.inputStream() }) { _, staged -> staged.inputStream() }

    @Test
    fun importedSyntheticFixtureIsListedAndReadableAfterThePickerCloses() {
        val fixture = File("build/generated/knz/assets/fixtures/sample-interchange.knznav")
        assumeTrue("-x knzNative skips fixture generation", fixture.isFile)
        val bytes = fixture.readBytes()
        importBytes(fixture.name, bytes).close()
        val entry = Packages.imported(private).single()
        assertEquals("sample-interchange", entry.title)
        assertArrayEquals(bytes, entry.file.readBytes())
    }

    @Test
    fun importsUseOnlySafeLeafNamesAndHandleMissingMetadata() {
        val bytes = bundle(1)
        importBytes("../../folder\\駅..\u0000名.KNZNAV", bytes).close()
        importBytes(null, bytes).close()
        importBytes("   ", bytes).close()
        assertEquals(setOf("駅名.knznav", "station.knznav"), Packages.imported(private).map { it.file.name }.toSet())
    }

    @Test
    fun invalidOrUnreadableDocumentsLeaveNoTempsAndDoNotReplaceAStation() {
        val name = "test.knznav"
        val original = bundle(1)
        importBytes(name, original).close()
        val file = Packages.imported(private).single().file
        assertThrows(IllegalArgumentException::class.java) { importBytes("wrong.zip", original) }
        assertThrows(ZipException::class.java) { importBytes(name, "bad".encodeToByteArray()) }
        assertThrows(IllegalStateException::class.java) {
            Packages.importDocument(private, name, { bundle(2).inputStream() }) { _, _ -> error("native open failed") }
        }
        assertThrows(IllegalStateException::class.java) {
            Packages.importDocument(private, name, { null }) { _, staged -> staged.inputStream() }
        }
        assertEquals(listOf(file), file.parentFile!!.listFiles()!!.toList())
        assertArrayEquals(original, file.readBytes())
    }

    @Test
    fun reimportReplacesOneEntryWithoutChangingAnOpenReader() {
        val first = bundle(1)
        val second = bundle(2)
        importBytes("demo.knznav", first).use { old ->
            importBytes("demo.knznav", second).close()
            assertArrayEquals(first, old.readBytes())
            assertArrayEquals(second, Packages.imported(private).single().file.readBytes())
        }
    }

    @Test
    fun aPushedPackageOpensFromAPrivateCopyThatAnUnchangedFileReuses() {
        val source = pkg("a.knznav", byteArrayOf(1, 2, 3))
        val copy = Packages.openableCopy(source, private)
        assertTrue(copy.absolutePath.startsWith(private.absolutePath))
        assertArrayEquals(byteArrayOf(1, 2, 3), copy.readBytes())
        val stamp = copy.lastModified()
        assertEquals(copy, Packages.openableCopy(source, private))
        assertEquals("not copied again", stamp, copy.lastModified())
    }

    @Test
    fun aRewrittenPackageGetsANewCopyAndTheOldOneGoes() {
        val source = pkg("a.knznav", byteArrayOf(1, 2, 3))
        val first = Packages.openableCopy(source, private)
        source.writeBytes(byteArrayOf(4, 5, 6, 7))
        val second = Packages.openableCopy(source, private)
        assertNotEquals(first, second)
        assertArrayEquals(byteArrayOf(4, 5, 6, 7), second.readBytes())
        assertFalse("the old copy is removed", first.exists())
        // The copy is what an open maps: rewriting the original leaves it alone.
        source.writeBytes(byteArrayOf(9))
        assertArrayEquals(byteArrayOf(4, 5, 6, 7), second.readBytes())
    }

    @Test
    fun tempFilesLeftByAnInterruptedCopyArePrunedButNotOneStillBeingWritten() {
        val source = pkg("a.knznav", byteArrayOf(1, 2, 3))
        val copy = Packages.openableCopy(source, private)
        val leftBehind = File(copy.parentFile, "a.knznav123.tmp").apply {
            writeBytes(byteArrayOf(1))
            setLastModified(System.currentTimeMillis() - Packages.STALE_TMP_MS - 1_000)
        }
        val writing = File(copy.parentFile, "a.knznav456.tmp").apply { writeBytes(byteArrayOf(1)) }
        assertEquals(copy, Packages.openableCopy(source, private))
        assertFalse("a copy killed midway leaves nothing behind for long", leftBehind.exists())
        assertTrue("a copy still running keeps its temp file", writing.exists())
        assertTrue(copy.exists())
    }

    @Test
    fun copiesOfPackagesNoLongerPushedArePruned() {
        val (a, b) = pkg("a.knznav", byteArrayOf(1)) to pkg("b.knznav", byteArrayOf(2))
        val copyA = Packages.openableCopy(a, private)
        val copyB = Packages.openableCopy(b, private)
        Packages.pruneCopies(private, keep = setOf("b.knznav"))
        assertFalse(copyA.exists())
        assertTrue(copyB.exists())
    }
}
