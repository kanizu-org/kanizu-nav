package dev.kanizu.nav

import dev.kanizu.nav.core.Verify
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class VerifiedPackagesTest {
    @get:Rule val dir = TemporaryFolder()

    /** The shared preferences, as a map. */
    private class InMemory : VerifiedPackages.Marks {
        val map = mutableMapOf<String, String>()
        override fun get(path: String) = map[path]
        override fun set(path: String, stamp: String) { map[path] = stamp }
        override fun remove(path: String) { map.remove(path) }
        override fun paths() = map.keys.toSet()
    }

    private val marks = InMemory()
    private val verified = VerifiedPackages(marks)

    private fun pkg(name: String, bytes: Int = 64): File = dir.newFile(name).apply { writeBytes(ByteArray(bytes)) }

    /** The mode [file] was opened with. */
    private fun openedWith(file: File): Verify = verified.open(file) { it }

    @Test
    fun firstOpenVerifiesEverythingAndLaterOpensTheIndex() {
        val file = pkg("a.knznav")
        assertEquals(Verify.Full, openedWith(file))
        assertEquals(Verify.Index, openedWith(file))
        assertEquals(Verify.Index, VerifiedPackages(marks).open(file) { it }) // a relaunch: the marks outlive the instance
    }

    @Test
    fun aChangedSizeOrModificationTimeVerifiesEverythingAgain() {
        val file = pkg("a.knznav")
        openedWith(file)
        file.writeBytes(ByteArray(65))
        assertEquals("a new size", Verify.Full, openedWith(file))
        assertEquals(Verify.Index, openedWith(file))
        assertTrue(file.setLastModified(file.lastModified() - 10_000))
        assertEquals("a new modification time", Verify.Full, openedWith(file))
    }

    @Test
    fun aFailedFullVerifyRefusesThePackageAndIsNotRemembered() {
        val file = pkg("a.knznav")
        val refused = runCatching { verified.open(file) { error("hash mismatch ($it)") } }
        assertEquals("hash mismatch (Full)", refused.exceptionOrNull()?.message)
        assertFalse(marks.map.containsKey(file.absolutePath))
        assertEquals(Verify.Full, openedWith(file))
    }

    @Test
    fun aFailedIndexOpenForgetsTheFile() {
        val file = pkg("a.knznav")
        openedWith(file)
        assertTrue(runCatching { verified.open(file) { check(it == Verify.Index); error("corrupt") } }.isFailure)
        assertEquals("verified in full again", Verify.Full, openedWith(file))
    }

    @Test
    fun marksOfFilesThatAreGoneAreDropped() {
        val (a, b) = pkg("a.knznav") to pkg("b.knznav")
        openedWith(a)
        assertTrue(a.delete())
        openedWith(b)
        assertEquals(setOf(b.absolutePath), marks.paths())
    }

    @Test
    fun aFileChangedDuringTheFullVerifyIsNotRemembered() {
        val file = pkg("a.knznav")
        verified.open(file) { file.writeBytes(ByteArray(65)) }
        assertFalse(marks.map.containsKey(file.absolutePath))
        assertEquals(Verify.Full, openedWith(file))
        // Only the modification time: still not the bytes that were verified.
        verified.open(file) { assertTrue(file.setLastModified(file.lastModified() - 10_000)) }
        assertEquals(Verify.Full, openedWith(file))
    }

    @Test
    fun aMapBuildThatFailsAfterAnIndexOpenForgetsTheFile() {
        val file = pkg("a.knznav")
        openedWith(file)
        val failed = runCatching { verified.open(file, { it }) { check(it == Verify.Index); error("mesh does not decode") } }
        assertEquals("mesh does not decode", failed.exceptionOrNull()?.message)
        assertEquals("verified in full again", Verify.Full, openedWith(file))
    }

    @Test
    fun aMapBuildThatFailsAfterAFullVerifyIsNotRemembered() {
        val file = pkg("a.knznav")
        assertTrue(runCatching { verified.open(file, { it }) { error("mesh does not decode") } }.isFailure)
        assertFalse(marks.map.containsKey(file.absolutePath))
    }

    @Test
    fun aLaterFailureForgetsTheFile() {
        val file = pkg("a.knznav")
        openedWith(file)
        verified.forget(file) // an attach, or the meshes of a renderer, failed
        assertEquals(Verify.Full, openedWith(file))
    }
}
