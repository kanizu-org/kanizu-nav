package dev.kanizu.nav.i18n

import org.junit.Assert.assertTrue
import org.junit.Test

class StringsTest {
    @Test
    fun every_string_ships_in_both_languages() {
        val all = allStrings()
        assertTrue("found ${all.size} keys", all.size > 40)
        for ((key, value) in all) {
            assertTrue("$key has no ja", value.ja.isNotBlank())
            assertTrue("$key has no en", value.en.isNotBlank())
        }
    }
}
