package dev.kanizu.nav

import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.test.ext.junit.runners.AndroidJUnit4
import dev.kanizu.nav.core.L10n
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.state.ContentRecord
import dev.kanizu.nav.ui.DetailContent
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** The detail sheet draws sidecar sections only where the record has data, on a device. */
@RunWith(AndroidJUnit4::class)
class PlaceContentComposeTest {
    @get:Rule
    val compose = createComposeRule()

    private val cafe = Poi(poiId = "poi-cafe", name = L10n(ja = "カフェ", en = "Cafe"), category = "cafe", levelId = "level-1f")

    @Test
    fun a_place_without_content_shows_no_rich_sections() {
        compose.setContent { DetailContent(cafe, "1F", Lang.En, onClose = {}, onDirections = {}, onStartHere = {}) }
        for (tag in listOf("content.summary", "content.badges", "content.hours", "content.description", "content.contact", "content.hero")) {
            compose.onNodeWithTag(tag).assertDoesNotExist()
        }
    }

    @Test
    fun a_record_shows_exactly_its_sections() {
        val record = ContentRecord(poiId = "poi-cafe", summary = "House-roasted coffee", hours = "07:00-21:00", badges = listOf("wifi", "tax_free"))
        compose.setContent { DetailContent(cafe, "1F", Lang.En, onClose = {}, onDirections = {}, onStartHere = {}, content = record) }
        compose.onNodeWithText("House-roasted coffee").assertExists()
        compose.onNodeWithTag("content.badges").assertExists()
        compose.onNodeWithText("Wi-Fi").assertExists()
        compose.onNodeWithText("Tax-free").assertExists()
        compose.onNodeWithText("07:00-21:00").assertExists()
        compose.onNodeWithTag("content.description").assertDoesNotExist()
        compose.onNodeWithTag("content.contact").assertDoesNotExist()
        // A record naming a photo shows none until the photo is decoded.
        compose.onNodeWithTag("content.hero").assertDoesNotExist()
    }
}
