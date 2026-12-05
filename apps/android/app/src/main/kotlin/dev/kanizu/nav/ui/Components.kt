package dev.kanizu.nav.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** Floating chrome over the map (`.sn-material`): translucent paper with a contact shadow. */
fun Modifier.material(shape: Shape, elevation: Dp = 6.dp): Modifier =
    this.shadow(elevation, shape, ambientColor = SnColor.ink.copy(alpha = 0.18f), spotColor = SnColor.ink.copy(alpha = 0.18f))
        .clip(shape)
        .background(SnColor.material)

/** The bottom sheet's card (`--sn-radius-sheet`, `--sn-shadow-sheet`). */
fun Modifier.sheet(): Modifier =
    this.shadow(16.dp, RoundedCornerShape(topStart = SnRadius.sheet, topEnd = SnRadius.sheet), ambientColor = SnColor.ink.copy(alpha = 0.2f))
        .clip(RoundedCornerShape(topStart = SnRadius.sheet, topEnd = SnRadius.sheet))
        .background(SnColor.surface)

/** `.sn-btn--*`: secondary actions are fills, never outlines. */
enum class ButtonKind(val bg: Color, val bgPressed: Color, val fg: Color) {
    Primary(SnColor.brand, SnColor.brandPress, SnColor.onAccent),
    Soft(SnColor.fill, SnColor.fillPress, SnColor.ink),
    Tinted(SnColor.brandSoft, SnColor.brandSoft.copy(alpha = 0.7f), SnColor.brand),
    Danger(SnColor.dangerSoft, SnColor.dangerSoft.copy(alpha = 0.7f), SnColor.danger),
    StepFree(SnColor.stepfreeSoft, SnColor.stepfreeSoft.copy(alpha = 0.7f), SnColor.stepfreeInk),
}

@Composable
fun SnButton(
    text: String,
    kind: ButtonKind,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    small: Boolean = false,
    onClick: () -> Unit,
) {
    val interaction = remember { MutableInteractionSource() }
    val pressed by interaction.collectIsPressedAsState()
    Box(
        modifier
            .defaultMinSize(minHeight = if (small) 36.dp else SnSpace.hit + 4.dp)
            .clip(RoundedCornerShape(SnRadius.md))
            .background(if (!enabled) SnColor.fill else if (pressed) kind.bgPressed else kind.bg)
            .clickable(interaction, indication = null, enabled = enabled, role = Role.Button, onClick = onClick)
            .padding(horizontal = if (small) 14.dp else SnSpace.s4),
        contentAlignment = Alignment.Center,
    ) {
        Text(text, style = if (small) SnText.caption else SnText.callout.copy(fontWeight = androidx.compose.ui.text.font.FontWeight.Bold), color = if (enabled) kind.fg else SnColor.ink3, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

/** A small filled tag: category, floor code, step-free. */
@Composable
fun Tag(text: String, bg: Color = SnColor.fill, fg: Color = SnColor.ink2, modifier: Modifier = Modifier) {
    Text(
        text,
        style = SnText.caption,
        color = fg,
        modifier = modifier.clip(RoundedCornerShape(SnRadius.xs)).background(bg).padding(horizontal = 8.dp, vertical = 3.dp),
        maxLines = 1,
    )
}

/** A circular icon-sized control drawn as a glyph in text (no icon font is bundled). */
@Composable
fun GlyphButton(glyph: String, label: String, modifier: Modifier = Modifier, onClick: () -> Unit) {
    Box(
        modifier
            .defaultMinSize(SnSpace.hit, SnSpace.hit)
            .clip(RoundedCornerShape(50))
            .clickable(role = Role.Button, onClickLabel = label, onClick = onClick)
            // TalkBack announces the label, never the glyph ("☰", "✕").
            .clearAndSetSemantics {
                contentDescription = label
                role = Role.Button
                onClick(label) { onClick(); true }
            },
        contentAlignment = Alignment.Center,
    ) {
        Text(glyph, style = SnText.headline, color = SnColor.ink)
    }
}

/** `.sn-segmented`: a filled track with a white thumb. */
@Composable
fun <T> Segmented(options: List<T>, selected: T, onSelect: (T) -> Unit, modifier: Modifier = Modifier, content: @Composable RowScope.(T, Boolean) -> Unit) {
    Row(
        modifier.clip(RoundedCornerShape(SnRadius.md)).background(SnColor.fill).padding(3.dp),
        horizontalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        for (option in options) {
            val active = option == selected
            Row(
                Modifier
                    .weight(1f)
                    .let { if (active) it.shadow(2.dp, RoundedCornerShape(SnRadius.sm)) else it }
                    .clip(RoundedCornerShape(SnRadius.sm))
                    .background(if (active) SnColor.surface else Color.Transparent)
                    .clickable(role = Role.Tab) { onSelect(option) }
                    .padding(horizontal = 10.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) { content(option, active) }
        }
    }
}
