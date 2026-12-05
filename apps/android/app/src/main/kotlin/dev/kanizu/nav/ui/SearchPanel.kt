package dev.kanizu.nav.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.i18n.categoryLabel
import dev.kanizu.nav.state.Phase

/** Search over the station's POIs (`search.query`, bilingual prefix and fuzzy match in the core). */
@Composable
fun SearchPanel(phase: Phase.Search, lang: Lang, floorName: (String?) -> String, onQuery: (String) -> Unit, onPick: (Poi) -> Unit, onClose: () -> Unit) {
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    Column(Modifier.fillMaxSize().background(SnColor.paper).statusBarsPadding().imePadding()) {
        Row(Modifier.padding(SnSpace.s3), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
            Box(Modifier.weight(1f).clip(RoundedCornerShape(SnRadius.md)).background(SnColor.fill).padding(horizontal = SnSpace.s3, vertical = 12.dp)) {
                if (phase.query.isEmpty()) Text(Str.searchPlaceholder.get(lang), style = SnText.body, color = SnColor.ink3)
                BasicTextField(
                    value = phase.query,
                    onValueChange = onQuery,
                    singleLine = true,
                    textStyle = SnText.body.copy(color = SnColor.ink),
                    cursorBrush = SolidColor(SnColor.brand),
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                    modifier = Modifier.fillMaxWidth().focusRequester(focus),
                )
            }
            SnButton(Str.cancel.get(lang), ButtonKind.Soft, small = true, onClick = onClose)
        }
        if (phase.results.isEmpty()) {
            Column(Modifier.padding(SnSpace.s6)) {
                Text(Str.noResults.get(lang), style = SnText.headline, color = SnColor.ink)
                Text(Str.noResultsHint.get(lang), style = SnText.callout, color = SnColor.ink3)
            }
        }
        LazyColumn(Modifier.fillMaxSize()) {
            items(phase.results, key = { it.poiId }) { poi ->
                Row(
                    Modifier.fillMaxWidth().clickable(role = Role.Button) { onPick(poi) }.padding(horizontal = SnSpace.s4, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Tag(floorName(poi.levelId), bg = SnColor.ink, fg = SnColor.onAccent)
                    Column(Modifier.weight(1f).padding(start = SnSpace.s3)) {
                        Text(poi.name.get(lang), style = SnText.body.copy(fontWeight = androidx.compose.ui.text.font.FontWeight.Medium), color = SnColor.ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text(listOfNotNull(categoryLabel(poi.category).get(lang), poi.name.other(lang)).joinToString(" · "), style = SnText.caption, color = SnColor.ink3, maxLines = 1)
                    }
                }
                HorizontalDivider(Modifier.padding(start = 64.dp), thickness = 0.5.dp, color = SnColor.hairline)
            }
        }
    }
}
