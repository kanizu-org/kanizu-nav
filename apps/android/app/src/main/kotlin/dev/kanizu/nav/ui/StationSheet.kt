package dev.kanizu.nav.ui

import androidx.compose.animation.core.animate
import androidx.compose.animation.core.spring
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.collapse
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.expand
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.traversalIndex
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.Velocity
import androidx.compose.ui.unit.dp
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.state.Phase
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/** Which sheet the phase shows; the detents follow it. */
enum class SheetKind {
    Browse, Search, Results, Detail, Preview, Navigating;

    companion object {
        fun of(phase: Phase): SheetKind = when (phase) {
            Phase.Browse -> Browse
            is Phase.Search -> Search
            is Phase.Results, Phase.MySpots -> Results
            is Phase.Detail, is Phase.Designated -> Detail
            is Phase.Preview, is Phase.PickOnMap -> Preview
            is Phase.Navigating -> Navigating
        }
    }
}

/**
 * The nav sheet's raise rule. Collapsed, the nav sheet only has room for the turn strip. When the
 * trip shows something the traveller must act on (any urgent prompt such as `wrong_floor`,
 * `reroute_offer` or `step_free_blocked`, or the arrival card), a collapsed sheet rises to medium,
 * which fits that content. It rises once per new reason, and the traveller can drag it back down.
 * Returns that reason, or null when the collapsed sheet is enough. Mirrors iOS `StationSheet.navRaiseReason`.
 */
internal fun navRaiseReason(phase: Phase.Navigating): String? =
    if (phase.arrived) "arrived" else phase.nav?.prompt?.kind?.takeIf { it.isNotEmpty() }

/** Browse puts clickable category chips right at the top of the sheet, so it reserves a dedicated grabber band above them. */
internal fun sheetReservesGrabberHeader(kind: SheetKind): Boolean = kind == SheetKind.Browse

/** Top clearance reserved above sheet content so the grabber touch target never overlaps top-row interactive chips. */
internal fun sheetContentTopInset(kind: SheetKind): Dp =
    if (sheetReservesGrabberHeader(kind)) SnSheet.grabberTouchHeight else 0.dp

/**
 * The heights a sheet rests at, in pixels, lowest first. A phase opens at [open]: the lowest, or, for
 * a phase with a map peek under it, the one above the peek.
 */
internal data class Detents(val kind: SheetKind, val heights: List<Float>, val medium: Float, val large: Float, val flingPx: Float, val open: Int = 0)

/** The detents of [kind] on a screen [full] pixels tall, with the iOS shell's `StationSheet` heights. */
internal fun detentsFor(
    kind: SheetKind,
    full: Float,
    statusBar: Float,
    gestureBar: Float,
    density: Density,
    minOpenHeightPx: Float = 0f,
    useMeasuredNavOpen: Boolean = false,
): Detents = with(density) {
    val medium = full * SnSheet.MEDIUM
    val large = full - statusBar - SnSheet.largeGap.toPx()
    // A fixed detent grows with the font scale (iOS `@ScaledMetric`) and stands on the gesture bar; it stops at medium.
    // By the scale itself: `sp` conversion is non-linear and leaves a size this large almost unscaled.
    fun fixed(height: Dp) = min(height.toPx() * fontScale + gestureBar, medium)
    // Collapsed active guidance starts at SnSheet.navigating (132 dp) and grows only as much as its
    // compact content (warnings, trip strip, >=48 dp actions) needs, capped at medium. In compact
    // navigation layouts (Flat/Tight), once the compact block is measured, drop the 132 dp * fontScale
    // floor so large text does not prematurely pin the collapsed sheet to the 53% cap.
    val navigating = when {
        minOpenHeightPx > 0f && useMeasuredNavOpen -> min(minOpenHeightPx + gestureBar, medium)
        minOpenHeightPx > 0f -> min(max(fixed(SnSheet.navigating), minOpenHeightPx + gestureBar), medium)
        else -> fixed(SnSheet.navigating)
    }
    // A peek leaves the map to use: the grabber, standing on the gesture bar. A screen too short for it drops it.
    val peek = min(SnSheet.peek.toPx() + gestureBar, medium)
    val heights = when (kind) {
        SheetKind.Browse -> listOf(fixed(SnSheet.browse), medium)
        SheetKind.Search -> listOf(large)
        SheetKind.Results, SheetKind.Preview -> listOf(peek, medium, large)
        SheetKind.Detail -> listOf(fixed(SnSheet.detail), medium, large)
        SheetKind.Navigating -> listOf(navigating, medium)
    }.distinct().sorted()
    val opensAt = if (kind == SheetKind.Results || kind == SheetKind.Preview) medium else heights.first()
    Detents(kind, heights, medium, large, SnMotion.flingVelocity.toPx(), heights.indexOf(opensAt))
}

/**
 * Where the station sheet is. It follows the finger between its detents and
 * springs to one on release; a new phase opens at its open detent.
 */
@Stable
class SheetState internal constructor(
    private val scope: CoroutineScope,
    /**
     * The phase a recreated activity's sheet was in, and its detent counted from where that phase opens:
     * it comes back there, even on a screen that drops the peek.
     */
    private val restored: Pair<SheetKind, Int>? = null,
) {
    /** The sheet's height on screen, in pixels. */
    var height by mutableFloatStateOf(0f)
        private set

    /**
     * False while the sheet follows a finger or springs. What frames the map into the room the sheet
     * leaves waits for it to rest, so it runs once a move, not once a frame.
     */
    var settled by mutableStateOf(true)
        private set

    private var detents: Detents? by mutableStateOf(null)
    private var index by mutableStateOf(0)
    /**
     * User/programmatic detent choice relative to the current phase's [Detents.open] (negative = peek,
     * 0 = open, positive = expanded). Kept across temporary detent merges so clearing a height cap
     * restores the prior intent instead of losing it to index clamping.
     */
    private var desiredOffset = 0
    /** True while a pointer drag or nested scroll owns [height], until release/cancel or another move takes over. */
    private var dragging = false
    private var job: Job? = null

    private val open: Int get() = detents?.open ?: 0

    /** The phase whose detents the sheet has: until it takes a new phase's, its height is the last phase's. */
    internal val kind: SheetKind? get() = detents?.kind

    /** The height of the detent this sheet is resting at or moving towards, in pixels, or null before detents are set. */
    internal val targetHeight: Float? get() = detents?.heights?.getOrNull(index)

    /** Resting above the detent its phase opens at. */
    val expanded: Boolean get() = index > open

    /** Resting on the map peek under the detent its phase opens at: the content is hidden and a tap restores it. */
    internal val peeked: Boolean get() = index < open

    internal val canExpand: Boolean get() = index < (detents?.heights?.lastIndex ?: 0)
    internal val canCollapse: Boolean get() = index > 0
    internal val resizable: Boolean get() = (detents?.heights?.size ?: 0) > 1

    /** How far past the medium detent the sheet is, 0 to 1: above it the sheet covers the map and the map dims. */
    internal val cover: Float
        get() {
            val d = detents ?: return 0f
            return if (d.large - d.medium < 1f) 0f else ((height - d.medium) / (d.large - d.medium)).coerceIn(0f, 1f)
        }

    internal val covering by derivedStateOf { cover > 0.01f }

    /** How much of the content shows, 0 at the peek to 1 at the open detent and above: it fades out as the sheet goes down to the peek. */
    internal val reveal: Float
        get() {
            val d = detents ?: return 1f
            if (d.open == 0) return 1f
            val peek = d.heights.first()
            return ((height - peek) / (d.heights[d.open] - peek)).coerceIn(0f, 1f)
        }

    internal fun setDetents(next: Detents) {
        val old = detents
        if (next == old) return
        if (old == null || old.kind != next.kind) {
            dragging = false
            desiredOffset = restored?.takeIf { old == null && it.first == next.kind }?.second ?: 0
            val nextIndex = (next.open + desiredOffset).coerceIn(next.heights.indices)
            if (old == null) {
                detents = next
                index = nextIndex
                snapTo(next.heights[nextIndex])
            } else {
                // Mark unsettled before switching detents so no reader sees the new kind with the old sheet height.
                settled = false
                detents = next
                index = nextIndex
                animateTo(next.heights[nextIndex], 0f)
            }
        } else {
            // The screen, an inset, the font scale, or compact content height changed under the same phase:
            // keep the desired detent counted from where the phase opens, even if detents merge temporarily.
            detents = next
            index = (next.open + desiredOffset).coerceIn(next.heights.indices)
            if (dragging) {
                // Keep the active drag live: clamp only if the held height now falls outside the new range,
                // and keep settled = false so map layout stays gated until release.
                height = height.coerceIn(next.heights.first(), next.heights.last())
                settled = false
            } else if (!settled && job?.isActive == true) {
                animateTo(next.heights[index], 0f)
            } else {
                snapTo(next.heights[index])
            }
        }
    }

    fun expand() = step(1)

    fun collapse() = step(-1)

    /** Back to the detent the phase opened at: down from above it on a back press, up from the peek on a tap. */
    internal fun lower() {
        val d = detents ?: return
        index = d.open
        desiredOffset = 0
        animateTo(d.heights[index], 0f)
    }

    /** To the next detent up, or from the highest back to where the phase opened: a tap on the grabber. */
    internal fun cycle() {
        val d = detents ?: return
        val heights = d.heights
        index = if (index >= heights.lastIndex) d.open else index + 1
        desiredOffset = index - d.open
        animateTo(heights[index], 0f)
    }

    private fun maxExpandedOffset(kind: SheetKind): Int = when (kind) {
        SheetKind.Search -> 0
        SheetKind.Browse, SheetKind.Results, SheetKind.Preview, SheetKind.Navigating -> 1
        SheetKind.Detail -> 2
    }

    private fun step(by: Int) {
        val d = detents ?: return
        val heights = d.heights
        val nextIndex = (index + by).coerceIn(heights.indices)
        index = nextIndex
        desiredOffset = when {
            heights.size > 1 -> nextIndex - d.open
            by > 0 -> max(desiredOffset, (nextIndex - d.open + by).coerceAtMost(maxExpandedOffset(d.kind)))
            by < 0 -> min(desiredOffset, nextIndex - d.open)
            else -> desiredOffset
        }
        animateTo(heights[index], 0f)
    }

    /** Moves the sheet with the finger; [delta] is the finger's travel, down positive. Returns what it used. */
    internal fun dragBy(delta: Float): Float {
        val heights = detents?.heights ?: return 0f
        val next = (height - delta).coerceIn(heights.first(), heights.last())
        val used = height - next
        if (used != 0f) {
            job?.cancel()
            dragging = true
            settled = false
            height = next
        }
        return used
    }

    /** Ends an active drag without fling velocity (e.g. pointer cancellation or sheet disposal). */
    internal fun cancelDrag() {
        if (dragging) settle(0f)
    }

    /** True when the sheet sits on a detent, which it then notes: a list can drag it all the way to one. */
    private fun resting(): Boolean {
        val d = detents ?: return true
        val heights = d.heights
        val at = heights.indexOfFirst { abs(it - height) < 0.5f }
        if (at >= 0) {
            dragging = false
            index = at
            if (heights.size > 1) desiredOffset = at - d.open
            settled = true
        }
        return at >= 0
    }

    /** A list inside the sheet was let go: if it left the sheet between detents, the sheet takes the fling. */
    private fun flung(velocity: Velocity): Velocity {
        if (job?.isActive == true || resting()) return Velocity.Zero
        settle(velocity.y)
        return velocity
    }

    /** The finger let go at [velocity] pixels a second, down positive: on to the next detent that way, or the nearest. */
    internal fun settle(velocity: Float) {
        dragging = false
        val d = detents ?: return
        val heights = d.heights
        val target = when {
            velocity < -d.flingPx -> heights.firstOrNull { it > height + 1f } ?: heights.last()
            velocity > d.flingPx -> heights.lastOrNull { it < height - 1f } ?: heights.first()
            else -> heights.minBy { abs(it - height) }
        }
        index = heights.indexOf(target)
        desiredOffset = when {
            heights.size > 1 -> index - d.open
            velocity < -d.flingPx -> max(desiredOffset, maxExpandedOffset(d.kind))
            velocity > d.flingPx -> min(desiredOffset, 0)
            else -> desiredOffset
        }
        animateTo(target, -velocity)
    }

    private fun snapTo(target: Float) {
        dragging = false
        job?.cancel()
        height = target
        settled = true
    }

    private fun animateTo(target: Float, velocity: Float) {
        dragging = false
        job?.cancel()
        settled = false
        // The scope carries the system's animator duration scale: with animations off this lands at once.
        job = scope.launch {
            animate(height, target, velocity, spring(SnMotion.SHEET_DAMPING, SnMotion.SHEET_STIFFNESS)) { value, _ -> height = value }
            // Not reached when a drag or another move cancels this one.
            height = target
            settled = true
        }
    }

    /**
     * A list inside the sheet scrolls only once the sheet is as tall as it gets, and pulling
     * down on a list that is at its top brings the sheet down: as a system sheet with detents does.
     */
    internal val nested = object : NestedScrollConnection {
        override fun onPreScroll(available: Offset, source: NestedScrollSource): Offset =
            if (source == NestedScrollSource.UserInput && available.y < 0) Offset(0f, dragBy(available.y)) else Offset.Zero

        override fun onPostScroll(consumed: Offset, available: Offset, source: NestedScrollSource): Offset =
            if (source == NestedScrollSource.UserInput && available.y > 0) Offset(0f, dragBy(available.y)) else Offset.Zero

        override suspend fun onPreFling(available: Velocity): Velocity = flung(available)

        override suspend fun onPostFling(consumed: Velocity, available: Velocity): Velocity = flung(available)
    }

    internal companion object {
        fun saver(scope: CoroutineScope): Saver<SheetState, Any> = listSaver(
            save = { state -> state.detents?.let { listOf(it.kind.name, state.desiredOffset) }.orEmpty() },
            restore = { saved -> SheetState(scope, saved.takeIf { it.size == 2 }?.let { SheetKind.valueOf(it[0] as String) to it[1] as Int }) },
        )
    }
}

@Composable
fun rememberSheetState(): SheetState {
    val scope = rememberCoroutineScope()
    return rememberSaveable(saver = SheetState.saver(scope)) { SheetState(scope) }
}

/**
 * The persistent bottom sheet, with the detents of the iOS shell's `StationSheet` for each phase.
 * It never dismisses. The map behind stays live up to the medium detent; above it the map dims and
 * taps stop at the dimming, as under a system sheet at its large detent.
 */
@Composable
fun StationSheet(
    kind: SheetKind,
    state: SheetState,
    lang: Lang,
    modifier: Modifier = Modifier,
    minOpenHeightPx: Float = 0f,
    useMeasuredNavOpen: Boolean = false,
    content: @Composable () -> Unit,
) {
    BoxWithConstraints(modifier.fillMaxSize()) {
        val density = LocalDensity.current
        val full = constraints.maxHeight.toFloat()
        val gestureBar = WindowInsets.navigationBars.getBottom(density)
        val statusBar = WindowInsets.statusBars.getTop(density)
        val detents = remember(kind, full, gestureBar, statusBar, density, minOpenHeightPx, useMeasuredNavOpen) {
            detentsFor(
                kind,
                full,
                statusBar.toFloat(),
                gestureBar.toFloat(),
                density,
                minOpenHeightPx = minOpenHeightPx,
                useMeasuredNavOpen = useMeasuredNavOpen,
            )
        }
        // Applied with the composition, before layout, so the first frame already has the sheet at its height.
        DisposableEffect(state, detents) {
            state.setDetents(detents)
            onDispose { }
        }
        DisposableEffect(state) {
            onDispose { state.cancelDrag() }
        }

        Box(
            Modifier
                .fillMaxSize()
                .drawBehind { drawRect(SnColor.scrim, alpha = state.cover) }
                .then(if (state.covering) Modifier.pointerInput(Unit) { detectTapGestures { } } else Modifier),
        )

        val shape = RoundedCornerShape(topStart = SnRadius.sheet, topEnd = SnRadius.sheet)
        val drag = rememberDraggableState { state.dragBy(it) }
        Box(
            Modifier
                .align(Alignment.BottomCenter)
                .fillMaxWidth()
                .layout { measurable, constraints ->
                    val height = state.height.roundToInt().coerceIn(0, constraints.maxHeight)
                    val placeable = measurable.measure(constraints.copy(minHeight = height, maxHeight = height))
                    layout(placeable.width, height) { placeable.place(0, 0) }
                }
                .softShadow(shape, SnShadow.sheet)
                .clip(shape)
                .background(SnColor.surface)
                .nestedScroll(state.nested)
                .draggable(drag, Orientation.Vertical, onDragStopped = { state.settle(it) })
                .semantics { isTraversalGroup = true },
        ) {
            if (sheetReservesGrabberHeader(kind)) {
                Column(Modifier.fillMaxSize()) {
                    Box(
                        Modifier
                            .fillMaxWidth()
                            .height(SnSheet.grabberTouchHeight),
                        contentAlignment = Alignment.Center,
                    ) {
                        Grabber(state, lang, centeredBar = true)
                    }
                    Box(
                        Modifier
                            .weight(1f)
                            .fillMaxWidth()
                            .graphicsLayer { alpha = state.reveal }
                            .then(if (state.peeked) Modifier.clearAndSetSemantics { } else Modifier)
                            .navigationBarsPadding(),
                    ) { content() }
                }
            } else {
                // Going down to the peek the content fades out rather than leaving controls cut off at the edge.
                Box(
                    Modifier
                        .fillMaxSize()
                        .graphicsLayer { alpha = state.reveal }
                        .then(if (state.peeked) Modifier.clearAndSetSemantics { } else Modifier)
                        .navigationBarsPadding(),
                ) { content() }
                if (state.peeked) {
                    // A tap anywhere on the peek brings the content back; a drag still moves the sheet.
                    // Pointer-only so accessibility exposes just the single localized Sheet grabber affordance.
                    Box(
                        Modifier
                            .fillMaxSize()
                            .pointerInput(state) { detectTapGestures { state.lower() } },
                    )
                }
                Grabber(state, lang, Modifier.align(Alignment.TopCenter))
            }
        }
    }
}

/** The sheet's drag indicator. TalkBack can expand and collapse the sheet from it; a tap goes to the next height. */
@Composable
private fun Grabber(state: SheetState, lang: Lang, modifier: Modifier = Modifier, centeredBar: Boolean = false) {
    val actions = if (state.resizable) {
        Modifier
            .clickable(role = Role.Button, onClickLabel = Str.sheetNextHeight.get(lang), indication = null, interactionSource = null) { state.cycle() }
            .semantics {
                // Drawn over the content, read before it.
                traversalIndex = -1f
                contentDescription = Str.sheetHandle.get(lang)
                if (state.canExpand) expand(Str.sheetExpand.get(lang)) { state.expand(); true }
                if (state.canCollapse) collapse(Str.sheetCollapse.get(lang)) { state.collapse(); true }
            }
    } else {
        Modifier
    }
    // A 48 dp touch target with the bar drawn at its top (overlaid) or centered inside a dedicated header band.
    Box(
        modifier.size(width = SnSheet.grabberTouchWidth, height = SnSheet.grabberTouchHeight).then(actions),
        contentAlignment = if (centeredBar) Alignment.Center else Alignment.TopCenter,
    ) {
        GrabberBar(if (centeredBar) Modifier else Modifier.padding(top = SnSheet.grabberTop))
    }
}

@Composable
fun GrabberBar(modifier: Modifier = Modifier) {
    Box(modifier.size(width = SnSheet.grabberWidth, height = SnSheet.grabberHeight).clip(CircleShape).background(SnColor.ink4))
}
