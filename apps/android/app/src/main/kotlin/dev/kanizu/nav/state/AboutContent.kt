package dev.kanizu.nav.state

import dev.kanizu.nav.BuildConfig
import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.i18n.Str
import kotlinx.serialization.Serializable

enum class LegalDocumentKind {
    Terms,
    Privacy,
    Contact,
}

data class LegalDocument(
    val kind: LegalDocumentKind,
    val title: String,
    val badge: String,
    val body: String,
)

data class TutorialCardData(
    val index: Int,
    val title: String,
    val body: String,
    val placeholderCaption: String,
)

@Serializable
data class LicenceEntry(
    val name: String,
    val license: String,
    val category: String = "",
    val notice: String = "",
)

@Serializable
data class LicenceCatalog(
    val schema: String = "",
    val entries: List<LicenceEntry> = emptyList(),
)

enum class MenuSectionId {
    Language,
    Stations,
    Guidance,
    About,
    Developer,
}

data class MenuSectionsConfig(
    val sections: List<MenuSectionId>,
    val showDeveloper: Boolean,
    val showMachineTranslationDisclosure: Boolean,
)

/**
 * Pure, offline data resolver for the About/Legal views, onboarding tutorial cards,
 * open-source licence attributions, and debug-only Developer menu gating.
 */
object AboutContent {
    fun menuSections(isDebugBuild: Boolean, lang: Lang): MenuSectionsConfig {
        val list = buildList {
            add(MenuSectionId.Language)
            add(MenuSectionId.Stations)
            add(MenuSectionId.Guidance)
            add(MenuSectionId.About)
            if (isDebugBuild) add(MenuSectionId.Developer)
        }
        return MenuSectionsConfig(
            sections = list,
            showDeveloper = isDebugBuild,
            showMachineTranslationDisclosure = Str.hasMachineTranslations(lang),
        )
    }

    fun legalDocument(kind: LegalDocumentKind, lang: Lang): LegalDocument {
        val badge = Str.legalPlaceholderBadge.get(lang)
        return when (kind) {
            LegalDocumentKind.Terms -> LegalDocument(
                kind = kind,
                title = Str.termsOfUse.get(lang),
                badge = badge,
                body = Str.termsPlaceholderBody.get(lang),
            )
            LegalDocumentKind.Privacy -> LegalDocument(
                kind = kind,
                title = Str.privacyPolicy.get(lang),
                badge = badge,
                body = Str.privacyPlaceholderBody.get(lang),
            )
            LegalDocumentKind.Contact -> LegalDocument(
                kind = kind,
                title = Str.contactFeedback.get(lang),
                badge = badge,
                body = Str.contactPlaceholderBody.get(lang),
            )
        }
    }

    fun tutorialCards(lang: Lang): List<TutorialCardData> {
        val caption = Str.tutorialPlaceholderCaption.get(lang)
        return listOf(
            TutorialCardData(0, Str.tutorialCard1Title.get(lang), Str.tutorialCard1Body.get(lang), caption),
            TutorialCardData(1, Str.tutorialCard2Title.get(lang), Str.tutorialCard2Body.get(lang), caption),
            TutorialCardData(2, Str.tutorialCard3Title.get(lang), Str.tutorialCard3Body.get(lang), caption),
            TutorialCardData(3, Str.tutorialCard4Title.get(lang), Str.tutorialCard4Body.get(lang), caption),
        )
    }

    fun contentVersionText(station: PackageInfo?, lang: Lang): String {
        if (station == null) return Str.contentVersionUnloaded.get(lang)
        val schema = station.schemaVersion.ifBlank { "1.0" }
        return Str.contentVersionFormat(schema, station.generation.toInt()).get(lang)
    }

    fun unreviewedKeysForLang(lang: Lang, isDebugBuild: Boolean = BuildConfig.DEBUG): List<String> {
        if (!isDebugBuild) return emptyList()
        return Str.unreviewedStringKeys
            .filterValues { lang in it }
            .keys
            .sorted()
    }

    fun loadLicences(): List<LicenceEntry> {
        val stream = AboutContent::class.java.classLoader?.getResourceAsStream("licences.json")
            ?: return emptyList()
        val raw = stream.bufferedReader(Charsets.UTF_8).use { it.readText() }
        return KnzJson.decodeFromString<LicenceCatalog>(raw).entries
    }
}
