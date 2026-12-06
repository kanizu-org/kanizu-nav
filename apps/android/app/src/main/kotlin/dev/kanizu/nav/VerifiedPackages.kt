package dev.kanizu.nav

import android.content.Context
import dev.kanizu.nav.core.Verify
import java.io.File

/**
 * Which package files have passed a full verify, as they were then: a file
 * opens with [Verify.Full] the first time, or when its size or modification
 * time changed since, and with [Verify.Index] (the archive's index and
 * manifest, not every byte) on later opens. A failed open forgets the file,
 * so the next open verifies it in full again; a failed full verify refuses
 * the package as before.
 */
class VerifiedPackages(private val marks: Marks) {
    /** Where the marks live: path → stamp. */
    interface Marks {
        operator fun get(path: String): String?
        operator fun set(path: String, stamp: String)
        fun remove(path: String)
        fun paths(): Set<String>
    }

    /** Opens [file] through [open], with the mode it needs now, and remembers a full verify that passed. */
    fun <T> open(file: File, open: (Verify) -> T): T {
        val path = file.absolutePath
        val before = stamp(file)
        val verify = if (marks[path] == before) Verify.Index else Verify.Full
        val opened = try {
            open(verify)
        } catch (e: Throwable) {
            marks.remove(path)
            throw e
        }
        // Remembered only for the bytes that were verified: not if the file changed under the open.
        if (verify == Verify.Full && stamp(file) == before) {
            marks.paths().filterNot { File(it).exists() }.forEach(marks::remove)
            marks[path] = before
        }
        return opened
    }

    private fun stamp(file: File): String = "${file.length()}:${file.lastModified()}"

    companion object {
        /** The app's marks, in its own shared preferences. */
        fun of(context: Context): VerifiedPackages {
            val prefs = context.getSharedPreferences("verified_packages", Context.MODE_PRIVATE)
            return VerifiedPackages(object : Marks {
                override fun get(path: String): String? = prefs.getString(path, null)
                override fun set(path: String, stamp: String) = prefs.edit().putString(path, stamp).apply()
                override fun remove(path: String) = prefs.edit().remove(path).apply()
                override fun paths(): Set<String> = prefs.all.keys
            })
        }
    }
}
