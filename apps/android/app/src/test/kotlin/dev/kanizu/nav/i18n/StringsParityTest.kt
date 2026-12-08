package dev.kanizu.nav.i18n

import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.state.Format
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

class StringsParityTest {
    private val brandAllowlist = setOf("appName")
    private val hangulRegex = Regex("[\uAC00-\uD7A3]")

    @Test
    fun every_str_key_ships_all_five_languages_non_blank() {
        val all = allStrings()
        assertTrue("expected > 100 keys, found ${all.size}", all.size > 100)

        for ((key, value) in all) {
            assertTrue("$key.ja is blank", value.ja.isNotBlank())
            assertTrue("$key.en is blank", value.en.isNotBlank())
            val zhHant = value.zhHant
            val zhHans = value.zhHans
            val ko = value.ko
            assertNotNull("$key.zhHant is null", zhHant)
            assertTrue("$key.zhHant is blank", zhHant!!.isNotBlank())
            assertNotNull("$key.zhHans is null", zhHans)
            assertTrue("$key.zhHans is blank", zhHans!!.isNotBlank())
            assertNotNull("$key.ko is null", ko)
            assertTrue("$key.ko is blank", ko!!.isNotBlank())

            for (lang in Lang.entries) {
                assertTrue("$key.get($lang) is blank", value.get(lang).isNotBlank())
            }

            if (key !in brandAllowlist) {
                assertNotEquals("$key.zhHant fell back to en", value.en, zhHant)
                assertNotEquals("$key.zhHans fell back to en", value.en, zhHans)
                assertNotEquals("$key.ko fell back to en", value.en, ko)
                assertTrue("$key.ko should contain Hangul: $ko", hangulRegex.containsMatchIn(ko))
            }
        }
    }

    @Test
    fun traditional_and_simplified_chinese_use_distinct_transit_idioms() {
        assertEquals("廁所", categoryLabel("restroom").get(Lang.ZhHant))
        assertEquals("洗手间", categoryLabel("restroom").get(Lang.ZhHans))
        assertEquals("화장실", categoryLabel("restroom").get(Lang.Ko))

        assertEquals("電梯", categoryLabel("elevator").get(Lang.ZhHant))
        assertEquals("电梯", categoryLabel("elevator").get(Lang.ZhHans))
        assertEquals("엘리베이터", categoryLabel("elevator").get(Lang.Ko))

        assertEquals("驗票閘門", categoryLabel("gate").get(Lang.ZhHant))
        assertEquals("检票闸机", categoryLabel("gate").get(Lang.ZhHans))
        assertEquals("개찰구", categoryLabel("gate").get(Lang.Ko))

        assertEquals("寄物櫃", categoryLabel("locker").get(Lang.ZhHant))
        assertEquals("寄存柜", categoryLabel("locker").get(Lang.ZhHans))
        assertEquals("물품보관함", categoryLabel("locker").get(Lang.Ko))

        assertEquals("月台", categoryLabel("platform").get(Lang.ZhHant))
        assertEquals("站台", categoryLabel("platform").get(Lang.ZhHans))
        assertEquals("승강장", categoryLabel("platform").get(Lang.Ko))

        assertEquals("無階梯", Str.stepFree.get(Lang.ZhHant))
        assertEquals("无台阶", Str.stepFree.get(Lang.ZhHans))
        assertEquals("계단 없음", Str.stepFree.get(Lang.Ko))

        // Post-2021 MLIT barrier-free label (never deprecated "多目的").
        assertEquals("バリアフリー", Str.filterAccessible.get(Lang.Ja))
        assertEquals("Accessible", Str.filterAccessible.get(Lang.En))
    }

    @Test
    fun parameterized_helpers_render_cleanly_in_all_five_languages() {
        val helpers = listOf(
            Str.resultCountOne(1),
            Str.explodeLimited(6, "1.5"),
            Str.floorsGap("2F", "B1F"),
            Str.walkMinutes(4),
            Str.showInsideGates(3),
            Str.showOutsideGates(2),
            Str.showOtherFloors(5),
            Str.formatMinutes(3),
            Str.formatRemaining("3 min"),
            Str.formatArrival("14:30"),
            Str.formatGateMany(2),
            Str.rerouteOfferDelta("+", 2),
            Str.wrongFloorHeadline("2F", "1F"),
            Str.switchToFloorLabel("1F"),
            Str.rerouteFromFloorLabel("2F"),
            Str.elevatorWaitPrompt(45),
            Str.wrongStopBadge("2F", "B1F"),
            Str.arrivedOnFloor("2F"),
        )

        for (item in helpers) {
            for (lang in Lang.entries) {
                val rendered = item.get(lang)
                assertTrue("empty helper output for $lang", rendered.isNotBlank())
                assertFalse("unsubstituted '{' in $lang: $rendered", rendered.contains('{'))
                assertFalse("unsubstituted '}' in $lang: $rendered", rendered.contains('}'))
            }
            assertNotEquals("zhHant fell back to en: ${item.en}", item.en, item.get(Lang.ZhHant))
            assertNotEquals("zhHans fell back to en: ${item.en}", item.en, item.get(Lang.ZhHans))
            assertNotEquals("ko fell back to en: ${item.en}", item.en, item.get(Lang.Ko))
        }

        // resultCount across all 5 languages
        assertEquals("1件", Str.resultCount(1, Lang.Ja))
        assertEquals("1 place", Str.resultCount(1, Lang.En))
        assertEquals("2 places", Str.resultCount(2, Lang.En))
        assertEquals("2 個地點", Str.resultCount(2, Lang.ZhHant))
        assertEquals("2 个地点", Str.resultCount(2, Lang.ZhHans))
        assertEquals("2곳", Str.resultCount(2, Lang.Ko))

        // Format helpers across all 5 languages
        for (lang in Lang.entries) {
            assertTrue(Format.minutes(25.0, lang).isNotBlank())
            assertTrue(Format.minutes(180.0, lang).isNotBlank())
            assertTrue(Format.remaining(180.0, lang).isNotBlank())
            assertTrue(Format.arrival(0L, 120.0, lang).isNotBlank())
            assertTrue(Format.gateNote(1, lang)!!.isNotBlank())
            assertTrue(Format.gateNote(2, lang)!!.isNotBlank())
        }
    }

    @Test
    fun all_category_labels_ship_in_five_languages() {
        val categories = listOf(
            "restroom", "locker", "elevator", "escalator", "stairs",
            "gate", "food", "platform", "exit", "shop", "info", "firstaid", "unknown_cat",
        )
        for (cat in categories) {
            val l10n = categoryLabel(cat)
            for (lang in Lang.entries) {
                assertTrue("category $cat blank for $lang", l10n.get(lang).isNotBlank())
            }
            assertNotEquals("category $cat zhHant == en", l10n.en, l10n.get(Lang.ZhHant))
            assertNotEquals("category $cat zhHans == en", l10n.en, l10n.get(Lang.ZhHans))
            assertTrue("category $cat ko missing Hangul", hangulRegex.containsMatchIn(l10n.get(Lang.Ko)))
        }
    }

    @Test
    fun q8_debug_unreviewed_list_is_populated_and_excludes_ja_en() {
        val unreviewed = Str.unreviewedStringKeys
        assertTrue("expected Q8 unreviewed list populated in debug unit tests", unreviewed.size > 100)
        for ((key, langs) in unreviewed) {
            assertTrue("$key has empty unreviewed lang list", langs.isNotEmpty())
            assertFalse("$key should not mark ja unreviewed", Lang.Ja in langs)
            assertFalse("$key should not mark en unreviewed", Lang.En in langs)
        }
    }
}
