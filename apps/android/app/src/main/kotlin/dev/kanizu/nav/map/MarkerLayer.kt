package dev.kanizu.nav.map

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.layout.layout
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.kanizu.nav.core.LabelInfo
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.MapFrame
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.state.MapMarker
import dev.kanizu.nav.state.MarkerKind
import dev.kanizu.nav.state.MySpotStrings
import dev.kanizu.nav.ui.SnColor
import dev.kanizu.nav.ui.SnIcon
import dev.kanizu.nav.ui.SnIcons
import dev.kanizu.nav.ui.SnText
import dev.kanizu.nav.ui.StaNaviIcon

/**
 * The shell's own markers, drawn where the latest frame projected them (`KNZ_LABEL_MARKER`
 * records): the selected point's pin, and the floor-change bubbles of a route paged a storey
 * at a time, which page it on when tapped. Each stands on its anchor, as the core reserved
 * its box. A marker the core left out (under the chrome, on a storey not on show) is not here.
 */
@Composable
fun MarkerLayer(
    frame: MapFrame?,
    markers: List<MapMarker>,
    catalog: List<LabelInfo>,
    lang: Lang,
    onTap: (Int) -> Unit,
    onResultPinTap: (Int) -> Unit,
    modifier: Modifier = Modifier,
) {
    val anchors = frame?.markers.orEmpty()
    if (anchors.isEmpty()) return
    Box(modifier) {
        for (anchor in anchors) {
            val standOn = Modifier.layout { measurable, constraints ->
                val p = measurable.measure(constraints.copy(minWidth = 0, minHeight = 0))
                layout(p.width, p.height) { p.place(anchor.xPt.dp.roundToPx() - p.width / 2, anchor.yPt.dp.roundToPx() - p.height) }
            }
            if (anchor.markerClass == MapFrame.MARKER_RESULT_PIN) {
                val info = catalog.getOrNull(anchor.id)
                key(anchor.key) {
                    ResultPin(
                        info = info,
                        selected = anchor.selected,
                        lang = lang,
                        modifier = standOn,
                        onClick = { onResultPinTap(anchor.id) },
                    )
                }
                continue
            }
            // A frame drawn before the last set reached the map may still carry a marker since dropped.
            val marker = markers.firstOrNull { it.id == anchor.id } ?: continue
            key(anchor.key) {
                when (marker.kind) {
                    MarkerKind.DesignatedPoint -> DesignatedPin(standOn.semantics { contentDescription = Str.selectedPoint.get(lang) })
                    MarkerKind.TransitionNext, MarkerKind.TransitionBack -> FloorBubble(marker, lang, standOn) { onTap(marker.id) }
                    MarkerKind.SavedSpot -> SavedSpotPin(marker, lang, standOn) { onTap(marker.id) }
                }
            }
        }
    }
}

/** A search/category result pin standing on its anchor (`KNZ_MARKER_RESULT_PIN`, `[y-32, y]` box). */
@Composable
private fun ResultPin(
    info: LabelInfo?,
    selected: Boolean,
    lang: Lang,
    modifier: Modifier,
    onClick: () -> Unit,
) {
    val pinSize = if (selected) 34.dp else 28.dp
    val label = info?.name?.get(lang) ?: Str.searchResults.get(lang)
    Box(
        modifier
            .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
            .clickable(role = Role.Button, onClickLabel = label, onClick = onClick)
            .clearAndSetSemantics {
                contentDescription = label
                role = Role.Button
            },
        contentAlignment = Alignment.BottomCenter,
    ) {
        Box(
            Modifier
                .size(pinSize)
                .shadow(if (selected) 4.dp else 2.5.dp, CircleShape)
                .clip(CircleShape)
                .background(SnColor.surface)
                .border(if (selected) 2.5.dp else 1.5.dp, if (selected) SnColor.brand else SnColor.surface, CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            StaNaviIcon(iconId = info?.stanaviIcon, category = info?.category, size = pinSize - 4.dp)
        }
    }
}

/** A brand teardrop with a paper ring and eye; its tip is the spot. */
@Composable
private fun DesignatedPin(modifier: Modifier) {
    Canvas(modifier.size(30.dp, 40.dp)) {
        val r = size.width / 2f - 2.dp.toPx()
        val cx = size.width / 2f
        val cy = r + 2.dp.toPx()
        val drop = Path().apply {
            moveTo(cx, size.height - 1.dp.toPx())
            // Out of the tip, round the head, back to the tip: the head's circle meets the tip's
            // flanks where they leave it at 141.5° and 38.5° (screen angles, clockwise from +x).
            lineTo(cx - r * 0.78f, cy + r * 0.62f)
            arcTo(Rect(Offset(cx, cy), r), 141.5f, 257f, false)
            close()
        }
        translate(top = 1.5.dp.toPx()) { drawPath(drop, SnColor.ink.copy(alpha = 0.22f)) }
        drawPath(drop, SnColor.brand)
        drawPath(drop, SnColor.surface, style = Stroke(width = 2.dp.toPx()))
        drawCircle(SnColor.surface, r * 0.38f, Offset(cx, cy))
    }
}

/**
 * `→ B1F` where the route leaves the storey in view, `← 1F` where it arrived: a pill with a
 * tail onto the landing. Next is filled in the brand colour, back is quieter.
 */
@Composable
private fun FloorBubble(marker: MapMarker, lang: Lang, modifier: Modifier, onClick: () -> Unit) {
    val next = marker.kind == MarkerKind.TransitionNext
    val floor = marker.floorName.orEmpty()
    val text = if (next) "→ $floor" else "← $floor"
    val (fill, ink) = if (next) SnColor.brand to SnColor.onAccent else SnColor.surface to SnColor.brandInk
    val shape = RoundedCornerShape(50)
    val what = (if (next) Str.nextFloor else Str.previousFloor).get(lang)
    Column(
        modifier
            // A finger-sized target: the pill and tail stand at its foot, under a clear band, so the
            // tail still meets the landing and the pill stays compact.
            .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
            .clickable(role = Role.Button, onClickLabel = what, onClick = onClick)
            .clearAndSetSemantics {
                contentDescription = if (floor.isBlank()) what else "$what: $floor"
                role = Role.Button
            },
        verticalArrangement = Arrangement.Bottom,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(
            Modifier
                .shadow(3.dp, shape)
                .clip(shape)
                .background(fill)
                .then(if (next) Modifier else Modifier.border(1.5.dp, SnColor.brand, shape))
                .defaultMinSize(minWidth = 56.dp, minHeight = 30.dp)
                .padding(horizontal = 12.dp, vertical = 6.dp),
            contentAlignment = Alignment.Center,
        ) {
            Text(text, style = SnText.caption.copy(fontWeight = FontWeight.Bold), color = ink, maxLines = 1)
        }
        Canvas(Modifier.size(12.dp, 7.dp)) {
            val tail = Path().apply {
                moveTo(0f, 0f)
                lineTo(size.width, 0f)
                lineTo(size.width / 2f, size.height)
                close()
            }
            drawPath(tail, SnColor.brand)
        }
    }
}

/** A golden star pin standing on its anchor (`KNZ_MARKER_SAVED_SPOT`, `[y-32, y]` box). */
@Composable
private fun SavedSpotPin(marker: MapMarker, lang: Lang, modifier: Modifier, onClick: () -> Unit) {
    val label = marker.label?.takeIf { it.isNotBlank() } ?: MySpotStrings.mySpots.get(lang)
    Box(
        modifier
            .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
            .clickable(role = Role.Button, onClickLabel = label, onClick = onClick)
            .clearAndSetSemantics {
                contentDescription = label
                role = Role.Button
            },
        contentAlignment = Alignment.BottomCenter,
    ) {
        Box(
            Modifier
                .size(28.dp)
                .shadow(3.dp, CircleShape)
                .clip(CircleShape)
                .background(SnColor.star)
                .border(2.dp, SnColor.surface, CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            SnIcon(SnIcons.starFilled, SnColor.onAccent, size = 15.sp)
        }
    }
}
