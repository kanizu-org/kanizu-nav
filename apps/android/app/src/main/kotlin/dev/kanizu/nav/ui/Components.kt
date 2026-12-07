package dev.kanizu.nav.ui

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.IndicationNodeFactory
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.FocusInteraction
import androidx.compose.foundation.interaction.InteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.material3.minimumInteractiveComponentSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Paint
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.drawOutline
import androidx.compose.ui.graphics.drawscope.ContentDrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.node.DelegatableNode
import androidx.compose.ui.node.DrawModifierNode
import androidx.compose.ui.node.invalidateDraw
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch

/**
 * A soft drop shadow under [shape], with the colour, blur and drop SwiftUI's `shadow` takes.
 * Material elevation would light it from the top of the screen and tint it by height; this is the same everywhere.
 */
fun Modifier.softShadow(shape: Shape, shadow: SnShadow.Shadow): Modifier = drawWithCache {
    val outline = shape.createOutline(size, layoutDirection, this)
    val paint = Paint().apply {
        color = Color.Transparent
        // A SwiftUI radius is the blur's standard deviation; the framework's is about 1.7 times that.
        asFrameworkPaint().setShadowLayer(shadow.radius.toPx() * 1.7f, 0f, shadow.y.toPx(), shadow.color.toArgb())
    }
    onDrawBehind { drawIntoCanvas { it.drawOutline(outline, paint) } }
}

/** Floating chrome over the map (`.sn-material`): the material's tint with a contact shadow. */
fun Modifier.material(shape: Shape, shadow: SnShadow.Shadow = SnShadow.material): Modifier =
    softShadow(shape, shadow).clip(shape).background(SnColor.material)

/**
 * How every control answers a press: it dims, as the iOS button styles do, instead of rippling.
 * What is drawn after the `clickable` dims; a background put before it does not. A keyboard's focus gets a brand ring.
 */
object SnIndication : IndicationNodeFactory {
    override fun create(interactionSource: InteractionSource): DelegatableNode = Node(interactionSource)

    override fun equals(other: Any?): Boolean = other === this

    override fun hashCode(): Int = 0x534E

    private class Node(private val source: InteractionSource) : Modifier.Node(), DrawModifierNode {
        private var presses = 0
        private var focused = false
        private val dim = Paint().apply { alpha = SnMotion.PRESSED_ALPHA }

        override fun onAttach() {
            coroutineScope.launch {
                source.interactions.collect { interaction ->
                    when (interaction) {
                        is PressInteraction.Press -> presses++
                        is PressInteraction.Release, is PressInteraction.Cancel -> presses = (presses - 1).coerceAtLeast(0)
                        is FocusInteraction.Focus -> focused = true
                        is FocusInteraction.Unfocus -> focused = false
                    }
                    invalidateDraw()
                }
            }
        }

        override fun ContentDrawScope.draw() {
            if (presses > 0) {
                drawIntoCanvas { canvas ->
                    canvas.saveLayer(Rect(Offset.Zero, size), dim)
                    drawContent()
                    canvas.restore()
                }
            } else {
                drawContent()
            }
            if (focused) {
                val width = 2.dp.toPx()
                val radius = minOf(size.minDimension / 2, SnRadius.md.toPx())
                drawRoundRect(SnColor.brand, Offset(width / 2, width / 2), size.copy(size.width - width, size.height - width), CornerRadius(radius), Stroke(width))
            }
        }
    }
}

/** `.sn-btn--*`: secondary actions are fills, never outlines. */
enum class ButtonKind(val bg: Color, val fg: Color) {
    Primary(SnColor.brand, SnColor.onAccent),
    Soft(SnColor.fill, SnColor.ink),
    Tinted(SnColor.brandSoft, SnColor.brand),
    Danger(SnColor.dangerSoft, SnColor.danger),
}

/** A filled button. A long title, or a large font scale, takes a second line unless [maxLines] is 1. */
@Composable
fun SnButton(
    text: String,
    kind: ButtonKind,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    small: Boolean = false,
    icon: ImageVector? = null,
    maxLines: Int = 2,
    onClick: () -> Unit,
) {
    val fg = if (enabled) kind.fg else SnColor.ink3
    Row(
        modifier
            // A small button is drawn 36 dp tall but takes a touch anywhere in the 48 dp around it.
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .minimumInteractiveComponentSize()
            .defaultMinSize(minHeight = if (small) 36.dp else SnSpace.hit + 4.dp)
            .clip(RoundedCornerShape(SnRadius.md))
            .background(if (enabled) kind.bg else SnColor.fill)
            .padding(horizontal = if (small) 10.dp else SnSpace.s4, vertical = if (small) 4.dp else 6.dp),
        horizontalArrangement = Arrangement.spacedBy(if (small) 6.dp else SnSpace.s2, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        icon?.let { SnIcon(it, fg, size = 19.sp) }
        Text(
            text,
            style = if (small) SnText.caption else SnText.callout.copy(fontWeight = FontWeight.Bold),
            color = fg,
            maxLines = maxLines,
            softWrap = maxLines > 1,
            overflow = TextOverflow.Ellipsis,
            textAlign = TextAlign.Center,
            modifier = Modifier.weight(1f, fill = false),
        )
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
        overflow = TextOverflow.Ellipsis,
    )
}

/** An icon button: the icon on screen, [label] for TalkBack. [modifier] gives it its shape and fill, drawn [SnSpace.hit] across inside a 48 dp touch target. */
@Composable
fun SnIconButton(icon: ImageVector, label: String, modifier: Modifier = Modifier, onClick: () -> Unit, tint: Color = SnColor.ink) {
    Box(
        Modifier
            .clickable(role = Role.Button, onClick = onClick)
            .semantics { contentDescription = label }
            .minimumInteractiveComponentSize()
            .then(modifier)
            .defaultMinSize(SnSpace.hit, SnSpace.hit),
        contentAlignment = Alignment.Center,
    ) {
        SnIcon(icon, tint)
    }
}

/** The round ✕ of a sheet: a filled circle. */
@Composable
fun CloseButton(label: String, onClick: () -> Unit, modifier: Modifier = Modifier) {
    SnIconButton(SnIcons.close, label, modifier.clip(CircleShape).background(SnColor.fill), onClick)
}

/** `.sn-segmented`: a filled track with a white thumb. Each option is a tab that says whether it is selected. */
@Composable
fun <T> Segmented(options: List<T>, selected: T, onSelect: (T) -> Unit, modifier: Modifier = Modifier, content: @Composable BoxScope.(T, Boolean) -> Unit) {
    Row(
        modifier.clip(RoundedCornerShape(SnRadius.md)).background(SnColor.fill).padding(3.dp).height(IntrinsicSize.Min).selectableGroup(),
        horizontalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        val thumb = RoundedCornerShape(SnRadius.sm)
        for (option in options) {
            val active = option == selected
            Box(
                Modifier
                    .weight(1f)
                    .fillMaxHeight()
                    .then(if (active) Modifier.softShadow(thumb, SnShadow.thumb) else Modifier)
                    .clip(thumb)
                    .selectable(selected = active, role = Role.Tab) { onSelect(option) }
                    .background(if (active) SnColor.surface else Color.Transparent)
                    .padding(horizontal = 10.dp, vertical = 8.dp),
                contentAlignment = Alignment.CenterStart,
            ) { content(option, active) }
        }
    }
}

/** The system switch of iOS: a capsule track, brand when on, with a round white knob. The row it sits in is what toggles. */
@Composable
fun SnSwitch(checked: Boolean, modifier: Modifier = Modifier) {
    val on by animateFloatAsState(if (checked) 1f else 0f, label = "switch")
    Canvas(modifier.size(width = 51.dp, height = 31.dp)) {
        drawRoundRect(lerp(SnColor.fillPress, SnColor.brand, on), cornerRadius = CornerRadius(size.height / 2))
        val radius = size.height / 2 - 2.dp.toPx()
        val centre = Offset(size.height / 2 + (size.width - size.height) * on, size.height / 2)
        drawCircle(SnShadow.knob.color, radius + 0.5.dp.toPx(), centre + Offset(0f, SnShadow.knob.y.toPx()))
        drawCircle(SnColor.surface, radius, centre)
    }
}
