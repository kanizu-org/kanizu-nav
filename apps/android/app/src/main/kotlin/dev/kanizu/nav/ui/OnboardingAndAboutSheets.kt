package dev.kanizu.nav.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.material3.minimumInteractiveComponentSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.state.AboutContent
import dev.kanizu.nav.state.LegalDocument
import dev.kanizu.nav.state.LegalDocumentKind
import dev.kanizu.nav.state.LicenceEntry
import kotlinx.coroutines.launch

/**
 * First-run non-dismissible Terms & Privacy consent modal.
 * Users can inspect the bundled offline Terms of Use and Privacy Policy before tapping Agree & Continue.
 */
@Composable
fun TermsConsentModal(
    lang: Lang,
    onAgree: () -> Unit,
) {
    var inspectedDoc by remember { mutableStateOf<LegalDocumentKind?>(null) }

    Dialog(
        onDismissRequest = {},
        properties = DialogProperties(
            dismissOnBackPress = false,
            dismissOnClickOutside = false,
            usePlatformDefaultWidth = false,
        ),
    ) {
        Box(
            Modifier
                .fillMaxSize()
                .background(SnColor.dim)
                .statusBarsPadding()
                .navigationBarsPadding()
                .padding(SnSpace.s4),
            contentAlignment = Alignment.Center,
        ) {
            Column(
                Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(SnRadius.sheet))
                    .background(SnColor.paper)
                    .padding(SnSpace.s5)
                    .testTag("onboarding.consent"),
                verticalArrangement = Arrangement.spacedBy(SnSpace.s4),
            ) {
                Column(verticalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
                    Text(
                        Str.appName.get(lang),
                        style = SnText.footnote,
                        color = SnColor.brand,
                    )
                    Text(
                        Str.consentTitle.get(lang),
                        style = SnText.title.inLang(lang),
                        color = SnColor.ink,
                        modifier = Modifier.semantics { heading() },
                    )
                    Text(
                        Str.consentBody.get(lang),
                        style = SnText.callout.inLang(lang),
                        color = SnColor.ink2,
                    )
                }

                Column(
                    Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(SnRadius.sm))
                        .background(SnColor.surface),
                ) {
                    ConsentDocLinkRow(
                        title = Str.termsOfUse.get(lang),
                        tag = "consent.terms",
                        onClick = { inspectedDoc = LegalDocumentKind.Terms },
                    )
                    HorizontalDivider(Modifier.padding(start = SnSpace.s4), thickness = 0.5.dp, color = SnColor.hairline)
                    ConsentDocLinkRow(
                        title = Str.privacyPolicy.get(lang),
                        tag = "consent.privacy",
                        onClick = { inspectedDoc = LegalDocumentKind.Privacy },
                    )
                }

                SnButton(
                    text = Str.agreeAndContinue.get(lang),
                    kind = ButtonKind.Primary,
                    modifier = Modifier.fillMaxWidth().testTag("consent.agree"),
                    onClick = onAgree,
                )
            }
        }
    }

    inspectedDoc?.let { kind ->
        LegalDocumentModal(
            doc = AboutContent.legalDocument(kind, lang),
            lang = lang,
            onClose = { inspectedDoc = null },
        )
    }
}

@Composable
private fun ConsentDocLinkRow(title: String, tag: String, onClick: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .clickable(role = Role.Button, onClick = onClick)
            .minimumInteractiveComponentSize()
            .padding(horizontal = SnSpace.s4, vertical = SnSpace.s3)
            .testTag(tag),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
    ) {
        Text(title, style = SnText.row, color = SnColor.ink, modifier = Modifier.weight(1f))
        SnIcon(SnIcons.chevronRight, SnColor.ink3, size = 16.sp)
    }
}

/**
 * 4-card swipeable offline onboarding tutorial, shown once after Terms consent and re-openable via "How to Use".
 */
@Composable
fun OnboardingTutorialModal(
    lang: Lang,
    onComplete: () -> Unit,
) {
    val cards = remember(lang) { AboutContent.tutorialCards(lang) }
    val pagerState = rememberPagerState(pageCount = { cards.size })
    val scope = rememberCoroutineScope()
    val icons = remember { listOf(SnIcons.layers, SnIcons.map, SnIcons.turnRight, SnIcons.mapPin) }

    Dialog(
        onDismissRequest = onComplete,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Column(
            Modifier
                .fillMaxSize()
                .background(SnColor.paper)
                .statusBarsPadding()
                .navigationBarsPadding()
                .padding(horizontal = SnSpace.s4, vertical = SnSpace.s3)
                .testTag("onboarding.tutorial"),
        ) {
            Row(
                Modifier.fillMaxWidth().defaultMinSize(minHeight = SnSpace.hit),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    Str.tutorialTitle.get(lang),
                    style = SnText.headline.inLang(lang),
                    color = SnColor.ink,
                    modifier = Modifier.weight(1f).semantics { heading() },
                )
                Text(
                    Str.tutorialSkip.get(lang),
                    style = SnText.callout,
                    color = SnColor.brand,
                    modifier = Modifier
                        .clip(RoundedCornerShape(SnRadius.sm))
                        .clickable(role = Role.Button, onClick = onComplete)
                        .minimumInteractiveComponentSize()
                        .padding(horizontal = SnSpace.s3, vertical = 10.dp)
                        .testTag("tutorial.skip"),
                )
            }

            HorizontalPager(
                state = pagerState,
                modifier = Modifier.weight(1f).fillMaxWidth(),
            ) { page ->
                val card = cards[page]
                val icon = icons[page % icons.size]
                Column(
                    Modifier
                        .fillMaxSize()
                        .padding(horizontal = SnSpace.s2, vertical = SnSpace.s4),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.Center,
                ) {
                    Column(
                        Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(SnRadius.sheet))
                            .background(SnColor.surface)
                            .padding(SnSpace.s5),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(SnSpace.s4),
                    ) {
                        Column(
                            horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
                        ) {
                            Box(
                                Modifier
                                    .size(88.dp)
                                    .clip(CircleShape)
                                    .background(SnColor.brandSoft),
                                contentAlignment = Alignment.Center,
                            ) {
                                SnIcon(icon, SnColor.brand, size = 38.sp)
                            }
                            Tag(card.placeholderCaption, bg = SnColor.fill, fg = SnColor.ink3)
                        }
                        Text(
                            card.title,
                            style = SnText.title.inLang(lang),
                            color = SnColor.ink,
                            textAlign = TextAlign.Center,
                        )
                        Text(
                            card.body,
                            style = SnText.body.inLang(lang),
                            color = SnColor.ink2,
                            textAlign = TextAlign.Center,
                        )
                    }
                }
            }

            Row(
                Modifier.fillMaxWidth().padding(vertical = SnSpace.s3),
                horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                repeat(cards.size) { idx ->
                    val selected = pagerState.currentPage == idx
                    Box(
                        Modifier
                            .size(if (selected) 10.dp else 7.dp)
                            .clip(CircleShape)
                            .background(if (selected) SnColor.brand else SnColor.fillPress),
                    )
                }
            }

            val isLast = pagerState.currentPage >= cards.lastIndex
            SnButton(
                text = (if (isLast) Str.tutorialGetStarted else Str.nextStep).get(lang),
                kind = ButtonKind.Primary,
                modifier = Modifier.fillMaxWidth().padding(bottom = SnSpace.s2).testTag("tutorial.primary"),
                onClick = {
                    if (isLast) {
                        onComplete()
                    } else {
                        scope.launch { pagerState.animateScrollToPage(pagerState.currentPage + 1) }
                    }
                },
            )
        }
    }
}

/** Offline viewer for bundled placeholder legal documents (Terms, Privacy, Contact). */
@Composable
fun LegalDocumentModal(
    doc: LegalDocument,
    lang: Lang,
    onClose: () -> Unit,
) {
    Dialog(
        onDismissRequest = onClose,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Column(
            Modifier
                .fillMaxSize()
                .background(SnColor.paper)
                .statusBarsPadding()
                .navigationBarsPadding(),
        ) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .defaultMinSize(minHeight = SnSpace.hit)
                    .padding(horizontal = SnSpace.s4, vertical = SnSpace.s2),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    doc.title,
                    style = SnText.headline.inLang(lang),
                    color = SnColor.ink,
                    modifier = Modifier.weight(1f).semantics { heading() },
                )
                CloseButton(Str.close.get(lang), onClose)
            }
            HorizontalDivider(thickness = 0.5.dp, color = SnColor.hairline)
            Column(
                Modifier
                    .weight(1f)
                    .verticalScroll(rememberScrollState())
                    .padding(SnSpace.s4),
                verticalArrangement = Arrangement.spacedBy(SnSpace.s3),
            ) {
                Tag(doc.badge, bg = SnColor.fill, fg = SnColor.ink2)
                Text(
                    doc.body,
                    style = SnText.body.inLang(lang),
                    color = SnColor.ink,
                )
                Spacer(Modifier.height(SnSpace.s4))
            }
        }
    }
}

/** Offline viewer for open-source licence attributions loaded from the bundled licences asset. */
@Composable
fun LicencesModal(
    entries: List<LicenceEntry>,
    lang: Lang,
    onClose: () -> Unit,
) {
    Dialog(
        onDismissRequest = onClose,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Column(
            Modifier
                .fillMaxSize()
                .background(SnColor.paper)
                .statusBarsPadding()
                .navigationBarsPadding(),
        ) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .defaultMinSize(minHeight = SnSpace.hit)
                    .padding(horizontal = SnSpace.s4, vertical = SnSpace.s2),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    Str.openSourceLicences.get(lang),
                    style = SnText.headline.inLang(lang),
                    color = SnColor.ink,
                    modifier = Modifier.weight(1f).semantics { heading() },
                )
                CloseButton(Str.close.get(lang), onClose)
            }
            HorizontalDivider(thickness = 0.5.dp, color = SnColor.hairline)
            Column(
                Modifier
                    .weight(1f)
                    .verticalScroll(rememberScrollState())
                    .padding(SnSpace.s4),
                verticalArrangement = Arrangement.spacedBy(SnSpace.s3),
            ) {
                Text(Str.licencesIntro.get(lang), style = SnText.callout.inLang(lang), color = SnColor.ink2)
                Column(
                    Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(SnRadius.sm))
                        .background(SnColor.surface),
                ) {
                    entries.forEachIndexed { idx, entry ->
                        if (idx > 0) {
                            HorizontalDivider(Modifier.padding(start = SnSpace.s4), thickness = 0.5.dp, color = SnColor.hairline)
                        }
                        Column(
                            Modifier.fillMaxWidth().padding(horizontal = SnSpace.s4, vertical = SnSpace.s3),
                            verticalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            Row(
                                Modifier.fillMaxWidth(),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
                            ) {
                                Text(
                                    entry.name,
                                    style = SnText.body.copy(fontWeight = FontWeight.SemiBold),
                                    color = SnColor.ink,
                                    modifier = Modifier.weight(1f),
                                )
                                Tag(entry.license, bg = SnColor.fill, fg = SnColor.ink2)
                            }
                            if (entry.notice.isNotBlank()) {
                                Text(entry.notice, style = SnText.caption, color = SnColor.ink3)
                            }
                        }
                    }
                }
            }
        }
    }
}

/** Debug-only modal listing Q8 unreviewed UI string keys for the active language. */
@Composable
fun Q8InspectorModal(
    lang: Lang,
    keys: List<String>,
    onClose: () -> Unit,
) {
    Dialog(
        onDismissRequest = onClose,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Column(
            Modifier
                .fillMaxSize()
                .background(SnColor.paper)
                .statusBarsPadding()
                .navigationBarsPadding(),
        ) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .defaultMinSize(minHeight = SnSpace.hit)
                    .padding(horizontal = SnSpace.s4, vertical = SnSpace.s2),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    Str.q8UnreviewedInspector.get(lang),
                    style = SnText.headline.inLang(lang),
                    color = SnColor.ink,
                    modifier = Modifier.weight(1f).semantics { heading() },
                )
                CloseButton(Str.close.get(lang), onClose)
            }
            HorizontalDivider(thickness = 0.5.dp, color = SnColor.hairline)
            Column(
                Modifier
                    .weight(1f)
                    .verticalScroll(rememberScrollState())
                    .padding(SnSpace.s4),
                verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
            ) {
                Text(
                    if (keys.isEmpty()) Str.q8AllReviewed.get(lang) else Str.q8UnreviewedCount(keys.size).get(lang),
                    style = SnText.callout.inLang(lang),
                    color = SnColor.ink2,
                )
                if (keys.isNotEmpty()) {
                    Column(
                        Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(SnRadius.sm))
                            .background(SnColor.surface)
                            .padding(SnSpace.s3),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        for (key in keys) {
                            Text(key, style = SnText.caption, color = SnColor.ink)
                        }
                    }
                }
            }
        }
    }
}
