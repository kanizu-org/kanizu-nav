package dev.kanizu.nav.state

import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.L10n
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.nio.file.Files

class PlaceContentTest {
    private val session = FakeSession()
    private val controller = StationController(session).also {
        it.load(KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON), KnzJson.decodeFromString<List<Poi>>(POIS_JSON), Lang.En)
    }
    private val cafeChip get() = controller.state.value.categories.first { it.id == "cafe" }

    @Test
    fun sections_render_strictly_on_data() {
        assertEquals(StoreSections(), StoreSections.of(null))
        assertFalse(StoreSections.of(ContentRecord(poiId = "p")).any)
        assertEquals(StoreSections(hours = true), StoreSections.of(ContentRecord(poiId = "p", hours = "07:00-21:00")))
        // Unknown badges are not badges.
        assertEquals(StoreSections(), StoreSections.of(ContentRecord(poiId = "p", badges = listOf("parking"))))
        val full = ContentRecord(
            poiId = "p",
            summary = "s",
            description = "d",
            hours = "h",
            heroImage = "images/p.jpg",
            phone = "000",
            url = "https://example.invalid",
            badges = listOf("power", "wifi"),
        )
        assertEquals(StoreSections(hero = true, summary = true, description = true, hours = true, badges = true, contact = true), StoreSections.of(full))
        assertEquals(listOf(ContentBadge.Wifi, ContentBadge.Power), full.contentBadges)
        for (badge in ContentBadge.entries) for (lang in Lang.entries) assertTrue(badge.label.get(lang).isNotBlank())
    }

    @Test
    fun malformed_contact_never_renders() {
        for (bad in listOf("https://", "https://[invalid]", "https:// spaced", "http://example.com", "javascript:alert(1)", "example.com", "", null)) {
            val record = ContentRecord(poiId = "p", url = bad)
            assertNull(bad, record.safeUrl)
            assertFalse(bad, StoreSections.of(record).contact)
        }
        assertEquals("https://example.com/menu", ContentRecord(poiId = "p", url = " https://example.com/menu ").safeUrl)
        for (bad in listOf("", "  ", "---", "+", "(tel)", null)) {
            val record = ContentRecord(poiId = "p", phone = bad)
            assertNull(bad, record.dialablePhone)
            assertFalse(bad, StoreSections.of(record).contact)
        }
        assertEquals("+81312345678", ContentRecord(poiId = "p", phone = "+81 (3) 1234-5678").dialablePhone)
    }

    @Test
    fun loaded_count_is_singular_for_one() {
        assertEquals("1 place with rich content", PlaceContentStrings.loaded(1).get(Lang.En))
        assertEquals("3 places with rich content", PlaceContentStrings.loaded(3).get(Lang.En))
        assertEquals("1件の店舗情報を読み込みました", PlaceContentStrings.loaded(1).get(Lang.Ja))
    }

    @Test
    fun summary_decodes_from_the_core_shape_and_joins_by_poi_id() {
        val json = """{"loaded":true,"matched":2,"unmatched":1,"rejected_images":3,"records":[
            {"poi_id":"a","summary":"x","badges":["wifi"],"future":1},{"poi_id":"b","badges":["tax_free","wifi"]}]}"""
        val summary = KnzJson.decodeFromString<ContentSummary>(json)
        assertEquals(3, summary.rejectedImages)
        val content = PlaceContent.of(summary)
        assertTrue(content.loaded)
        assertEquals(listOf(ContentBadge.Wifi, ContentBadge.TaxFree), content.badges)
        assertTrue(content.has("b", ContentBadge.TaxFree))
        assertFalse(content.has("a", ContentBadge.TaxFree))
        assertNull(content["c"])
        // Each load gets its own photo keys.
        assertNotEquals(content.heroKey("a"), PlaceContent.of(summary).heroKey("a"))
    }

    @Test
    fun sidecars_are_found_imported_first_then_beside_the_packages() {
        val root = Files.createTempDirectory("sidecars").toFile()
        try {
            val imported = java.io.File(root, "files/${Sidecars.DIR}").apply { mkdirs() }
            val pushed = java.io.File(root, "external").apply { mkdirs() }
            val dirs = listOf(imported, null, pushed)
            assertNull(Sidecars.find("demo", dirs))
            java.io.File(pushed, "demo.sidecar.zip").writeBytes(byteArrayOf(1))
            assertEquals(java.io.File(pushed, "demo.sidecar.zip"), Sidecars.find("demo", dirs))
            java.io.File(imported, "demo.sidecar.zip").writeBytes(byteArrayOf(1))
            assertEquals(Sidecars.imported(java.io.File(root, "files"), "demo"), Sidecars.find("demo", dirs))
            // Another station's sidecar and an empty file are not this one's.
            assertNull(Sidecars.find("other", dirs))
            java.io.File(imported, "empty.sidecar.zip").writeBytes(ByteArray(0))
            assertNull(Sidecars.find("empty", listOf(imported)))
        } finally {
            root.deleteRecursively()
        }
    }

    @Test
    fun loading_a_sidecar_lights_badges_and_photos_and_a_bad_one_keeps_it() {
        assertFalse(controller.state.value.placeContent.loaded)
        assertNull(controller.contentImage("poi-cafe"))

        assertTrue(controller.loadSidecar("/sidecars/demo.sidecar.zip"))
        val content = controller.state.value.placeContent
        assertEquals("House-roasted coffee", content["poi-cafe"]?.summary)
        assertEquals(listOf(ContentBadge.Wifi, ContentBadge.Power), content.badges)
        assertEquals("en", session.last("content.load_sidecar")!!["lang"].toString().trim('"'))
        assertArrayEquals(byteArrayOf(1, 2, 3), controller.contentImage("poi-cafe"))
        assertNull(controller.contentImage("poi-exit"))
        assertEquals(L10n(ja = "1件の店舗情報を読み込みました", en = "1 place with rich content", zhHant = "1 個地點已載入店鋪資訊", zhHans = "1 个地点已加载店铺信息", ko = "1곳의 매장 정보를 불러왔습니다"), controller.state.value.toast?.text)

        // A broken sidecar fails cleanly: the loaded one stays.
        assertFalse(controller.loadSidecar(BROKEN_SIDECAR))
        assertEquals(PlaceContentStrings.failed, controller.state.value.toast?.text)
        assertEquals(content, controller.state.value.placeContent)

        // Text follows the language; the photo keys do not change.
        controller.setLang(Lang.Ja)
        assertEquals("自家焙煎のコーヒー", controller.state.value.placeContent["poi-cafe"]?.summary)
        assertEquals(content.token, controller.state.value.placeContent.token)

        controller.clearSidecar()
        assertFalse(controller.state.value.placeContent.loaded)
        assertNotEquals(content.token, controller.state.value.placeContent.token)
        assertNull(controller.contentImage("poi-cafe"))
    }

    @Test
    fun badge_filter_keeps_only_places_carrying_the_badge() {
        session.searchHitsJson = """{"hits":[{"poi_id":"poi-cafe","name":{"ja":"カフェ","en":"Cafe"},"category":"room","level_id":"level-1f"},{"poi_id":"poi-exit","name":{"ja":"南口","en":"South Exit"},"category":"exit","level_id":"level-1f"}]}"""
        controller.loadSidecar("/sidecars/demo.sidecar.zip", announce = false)
        controller.openCategory(cafeChip)
        val results = { (controller.state.value.phase as Phase.Results) }
        assertEquals(2, results().results.size)

        controller.setResultFilter(results().filter.copy(badge = ContentBadge.Wifi))
        assertEquals(listOf("poi-cafe"), results().results.map { it.poiId })
        assertTrue(results().filter.isActive)
        // The filter runs on the hits, so the core is asked for every match, not the first 200.
        val limit = session.calls.last { it.first == "search.query" }.second?.get("limit")?.toString()
        assertEquals(PlaceContent.BADGE_SEARCH_LIMIT.toString(), limit)

        controller.setResultFilter(results().filter.copy(badge = ContentBadge.TaxFree))
        assertTrue(results().results.isEmpty())

        // Removing the sidecar drops a filter it no longer backs.
        controller.setResultFilter(results().filter.copy(badge = ContentBadge.Wifi))
        controller.clearSidecar()
        assertNull(results().filter.badge)
        assertEquals(2, results().results.size)
    }
}
