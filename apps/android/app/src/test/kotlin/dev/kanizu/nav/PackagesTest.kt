package dev.kanizu.nav

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class PackagesTest {
    @get:Rule val dir = TemporaryFolder()

    private val pushed by lazy { dir.newFolder("external") }
    private val private by lazy { dir.newFolder("files") }

    private fun pkg(name: String, bytes: ByteArray): File = File(pushed, name).apply { writeBytes(bytes) }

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
