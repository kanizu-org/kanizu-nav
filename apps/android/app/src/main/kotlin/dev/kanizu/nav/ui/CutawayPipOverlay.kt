package dev.kanizu.nav.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PipResponse
import dev.kanizu.nav.core.TransitionState
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.state.ResolvedTransitionMetadata
import dev.kanizu.nav.state.TransitionStopStrings
import dev.kanizu.nav.state.resolveCabExitSide as resolveConnectorCabExitSide
import kotlinx.serialization.json.Json
import kotlin.math.abs
import kotlin.math.roundToInt

private const val PIP_CORNER_RADIUS_PT = 14f
private val PIP_COLLAPSED_W = 148.dp
private val PIP_COLLAPSED_H = 112.dp
private val PIP_EXPANDED_W = 260.dp
private val PIP_EXPANDED_H = 200.dp
private val PIP_PILL_H = 36.dp

private val pipJson = Json { ignoreUnknownKeys = true }

enum class PipMode {
    Collapsed,
    Expanded,
    Minimized,
}

/**
 * Resolves the relative exit door side ("front" | "rear" | "left" | "right") from
 * `DoorHint` or authored `(boardDoorDeg, exitDoorDeg)` compass bearings.
 */
internal fun resolveCabExitSide(
    doorExit: String?,
    boardDoorDeg: Float?,
    exitDoorDeg: Float?,
): String? = resolveConnectorCabExitSide(
    doorExit = doorExit,
    boardDoorDeg = boardDoorDeg,
    exitDoorDeg = exitDoorDeg,
)

/**
 * Formats the JSON payload for `map.set_pip`.
 */
internal fun pipCallPayload(
    enabled: Boolean,
    rectPt: FloatArray? = null,
    cornerRadiusPt: Float = PIP_CORNER_RADIUS_PT,
    expanded: Boolean = false,
    transitionIndex: Int? = null,
): String {
    if (!enabled || rectPt == null || rectPt.size != 4) {
        return "{\"enabled\":false}"
    }
    val x0 = (rectPt[0] * 10f).roundToInt() / 10f
    val y0 = (rectPt[1] * 10f).roundToInt() / 10f
    val x1 = (rectPt[2] * 10f).roundToInt() / 10f
    val y1 = (rectPt[3] * 10f).roundToInt() / 10f
    val tr = transitionIndex?.let { ",\"transition_index\":$it" } ?: ""
    return "{\"enabled\":true,\"rect_pt\":[$x0,$y0,$x1,$y1],\"corner_radius_pt\":$cornerRadiusPt,\"expanded\":$expanded$tr}"
}

private fun connectorGlyphName(kind: String, direction: String): String {
    val suffix = if (direction == "down") "down" else "up"
    return when (kind) {
        "elevator" -> "elevator_$suffix"
        "escalator" -> "escalator_$suffix"
        "stairs" -> "stairs_$suffix"
        "ramp" -> "ramp_$suffix"
        else -> "stairs_$suffix"
    }
}

/**
 * Bottom-leading chrome overlay matching the GPU live 3D cutaway PiP rect (`PR-F19`).
 *
 * - Collapsed: `148 × 112 dp`
 * - Expanded (tap to toggle): `260 × 200 dp`
 * - Minimized (swipe-to-minimize or close button): `36 dp` tall compact pill (disables GPU pass)
 * - Reports its bounds as an obstacle to `map.set_obstacles` and its rect to `map.set_pip`.
 * - Draws an opaque fallback card while required 3D floors decode (`pipReady == false`).
 * - Shows a compact elevator cab stop strip + vector door diagram for elevator transitions.
 */
@Composable
fun CutawayPipOverlay(
    transition: TransitionState?,
    pipReady: Boolean,
    lang: Lang,
    onObstacle: (String, FloatArray?) -> Unit,
    onSetPip: (String) -> String?,
    modifier: Modifier = Modifier,
    allowExpand: Boolean = true,
    resolvedTransition: ResolvedTransitionMetadata? = null,
) {
    val density = LocalDensity.current.density
    var mode by remember { mutableStateOf(PipMode.Collapsed) }
    var lastTransitionKey by remember { mutableStateOf<String?>(null) }
    var pipResponse by remember { mutableStateOf<PipResponse?>(null) }
    var lastRectPt by remember { mutableStateOf<FloatArray?>(null) }
    var dragAccumX by remember { mutableFloatStateOf(0f) }
    var dragAccumY by remember { mutableFloatStateOf(0f) }

    val transitionKey = transition?.let { "${it.transitionIndex}:${it.from.levelId}:${it.to.levelId}" }
    LaunchedEffect(transitionKey) {
        if (transitionKey != lastTransitionKey) {
            lastTransitionKey = transitionKey
            if (transitionKey != null && mode == PipMode.Minimized) {
                mode = PipMode.Collapsed
            }
            if (transitionKey == null) {
                mode = PipMode.Collapsed
                pipResponse = null
                lastRectPt = null
                onObstacle("pip", null)
                onSetPip(pipCallPayload(enabled = false))
            }
        }
    }

    LaunchedEffect(allowExpand) {
        if (!allowExpand && mode == PipMode.Expanded) {
            mode = PipMode.Collapsed
        }
    }

    LaunchedEffect(mode, transitionKey) {
        if (transition == null || mode == PipMode.Minimized) {
            onSetPip(pipCallPayload(enabled = false))
        } else {
            val rect = lastRectPt
            if (rect != null) {
                val payload = pipCallPayload(
                    enabled = true,
                    rectPt = rect,
                    cornerRadiusPt = PIP_CORNER_RADIUS_PT,
                    expanded = mode == PipMode.Expanded,
                    transitionIndex = transition.transitionIndex,
                )
                onSetPip(payload)?.let { reply ->
                    runCatching { pipJson.decodeFromString<PipResponse>(reply) }
                        .onSuccess { pipResponse = it }
                }
            }
        }
    }

    DisposableEffect(Unit) {
        onDispose {
            onObstacle("pip", null)
            onSetPip(pipCallPayload(enabled = false))
        }
    }

    if (transition == null) return

    val arrow = if (transition.direction == "down") "↓" else "↑"
    val glyph = connectorGlyphName(transition.kind, transition.direction)
    val routeLabel = "${transition.from.shortName} → ${transition.to.shortName}"
    val isElevator = transition.kind == "elevator"

    if (mode == PipMode.Minimized) {
        Box(
            modifier = modifier
                .height(PIP_PILL_H)
                .onGloballyPositioned { coords ->
                    val p = coords.positionInRoot()
                    onObstacle("pip", floatArrayOf(p.x, p.y, p.x + coords.size.width, p.y + coords.size.height))
                }
                .clip(CircleShape)
                .background(SnColor.material)
                .border(1.dp, SnColor.hairline, CircleShape)
                .clickable { mode = PipMode.Collapsed }
                .padding(horizontal = SnSpace.s3)
                .testTag("pip.minimized")
                .semantics { contentDescription = "$routeLabel $arrow" },
            contentAlignment = Alignment.Center,
        ) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                SnIcon(SnIcons.navGlyph(glyph), SnColor.route, size = 16.sp)
                Text(routeLabel, style = SnText.caption, color = SnColor.ink, maxLines = 1)
                Text(arrow, style = SnText.caption, color = SnColor.route)
            }
        }
        return
    }

    val expanded = mode == PipMode.Expanded
    val widthDp = if (expanded) PIP_EXPANDED_W else PIP_COLLAPSED_W
    val heightDp = if (expanded) PIP_EXPANDED_H else PIP_COLLAPSED_H
    val shape = RoundedCornerShape(PIP_CORNER_RADIUS_PT.dp)

    Box(
        modifier = modifier
            .size(width = widthDp, height = heightDp)
            .onGloballyPositioned { coords ->
                val p = coords.positionInRoot()
                val rectPx = floatArrayOf(p.x, p.y, p.x + coords.size.width, p.y + coords.size.height)
                onObstacle("pip", rectPx)
                val rectPt = floatArrayOf(
                    rectPx[0] / density,
                    rectPx[1] / density,
                    rectPx[2] / density,
                    rectPx[3] / density,
                )
                lastRectPt = rectPt
                val payload = pipCallPayload(
                    enabled = true,
                    rectPt = rectPt,
                    cornerRadiusPt = PIP_CORNER_RADIUS_PT,
                    expanded = expanded,
                    transitionIndex = transition.transitionIndex,
                )
                onSetPip(payload)?.let { reply ->
                    runCatching { pipJson.decodeFromString<PipResponse>(reply) }
                        .onSuccess { pipResponse = it }
                }
            }
            .clip(shape)
            .background(if (pipReady) Color.Transparent else SnColor.material)
            .border(1.dp, if (pipReady) Color.White.copy(alpha = 0.25f) else SnColor.hairline, shape)
            .pointerInput(transitionKey, mode) {
                detectDragGestures(
                    onDragStart = {
                        dragAccumX = 0f
                        dragAccumY = 0f
                    },
                    onDragEnd = {
                        if (dragAccumX < -36f * density || dragAccumY > 36f * density) {
                            mode = PipMode.Minimized
                        }
                    },
                ) { change, dragAmount ->
                    change.consume()
                    dragAccumX += dragAmount.x
                    dragAccumY += dragAmount.y
                }
            }
            .clickable {
                mode = if (expanded) {
                    PipMode.Collapsed
                } else if (allowExpand) {
                    PipMode.Expanded
                } else {
                    PipMode.Collapsed
                }
            }
            .testTag("pip.frame"),
    ) {
        if (!pipReady) {
            // Stage 0/1 fallback card while required 3D storeys decode: never a blank box.
            Column(
                modifier = Modifier.fillMaxSize().padding(SnSpace.s2),
                verticalArrangement = Arrangement.Center,
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                SnIcon(SnIcons.navGlyph(glyph), SnColor.route, size = if (expanded) 30.sp else 24.sp)
                Spacer(Modifier.height(4.dp))
                Text(
                    "$routeLabel $arrow",
                    style = if (expanded) SnText.callout else SnText.caption,
                    color = SnColor.ink,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }

        // Top bar: floor transition badge + minimize button.
        Row(
            modifier = Modifier
                .align(Alignment.TopStart)
                .fillMaxWidth()
                .padding(horizontal = 6.dp, vertical = 5.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Row(
                modifier = Modifier
                    .clip(CircleShape)
                    .background(SnColor.ink.copy(alpha = 0.72f))
                    .padding(horizontal = 7.dp, vertical = 2.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                SnIcon(SnIcons.navGlyph(glyph), Color.White, size = 12.sp)
                Text(
                    "$routeLabel $arrow",
                    style = SnText.micro,
                    color = Color.White,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }

            Box(
                modifier = Modifier
                    .size(22.dp)
                    .clip(CircleShape)
                    .background(SnColor.ink.copy(alpha = 0.65f))
                    .clickable { mode = PipMode.Minimized }
                    .semantics { contentDescription = Str.close.get(lang) }
                    .testTag("pip.minimize"),
                contentAlignment = Alignment.Center,
            ) {
                SnIcon(SnIcons.close, Color.White, size = 12.sp)
            }
        }

        // Elevator cab stop strip & board/exit door diagram along bottom edge.
        if (isElevator) {
            ElevatorPipFooter(
                transition = transition,
                resolvedTransition = resolvedTransition,
                pipResponse = pipResponse,
                expanded = expanded,
                lang = lang,
                modifier = Modifier.align(Alignment.BottomStart).fillMaxWidth(),
            )
        }
    }
}

@Composable
private fun ElevatorPipFooter(
    transition: TransitionState,
    resolvedTransition: ResolvedTransitionMetadata?,
    pipResponse: PipResponse?,
    expanded: Boolean,
    lang: Lang,
    modifier: Modifier = Modifier,
) {
    val stops = remember(pipResponse, resolvedTransition, transition) {
        val fromPip = pipResponse?.stops.orEmpty()
        when {
            fromPip.isNotEmpty() -> fromPip.map { Triple(it.shortName, it.levelId, it.isStop) }
            resolvedTransition != null && resolvedTransition.stops.isNotEmpty() ->
                resolvedTransition.stops.map { Triple(it.shortName, it.levelId, it.isStop) }
            else -> transition.stops.map { Triple(it, it, true) }
        }
    }
    val exitSide = resolveCabExitSide(
        doorExit = transition.door?.exit,
        boardDoorDeg = pipResponse?.boardDoorDeg ?: resolvedTransition?.boardDoorDeg,
        exitDoorDeg = pipResponse?.exitDoorDeg ?: resolvedTransition?.exitDoorDeg,
    )
    val doorLabel = when (exitSide) {
        "front" -> Str.doorFront.get(lang)
        "rear" -> Str.doorRear.get(lang)
        "left" -> Str.doorLeft.get(lang)
        "right" -> Str.doorRight.get(lang)
        else -> null
    }

    Row(
        modifier = modifier
            .background(SnColor.ink.copy(alpha = 0.74f))
            .padding(horizontal = 6.dp, vertical = 4.dp)
            .testTag("pip.elevator.strip"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Row(
            modifier = Modifier.weight(1f),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(3.dp),
        ) {
            val maxVisible = if (expanded) 6 else 4
            for ((shortName, levelId, isStop) in stops.take(maxVisible)) {
                val isBoard = levelId == transition.from.levelId || shortName == transition.from.shortName
                val isExit = levelId == transition.to.levelId || shortName == transition.to.shortName
                val isObserved = levelId == transition.observedStop?.levelId || shortName == transition.observedStop?.shortName
                val bg = when {
                    isExit -> SnColor.route
                    isObserved -> SnColor.warn
                    isBoard -> Color.White.copy(alpha = 0.28f)
                    else -> Color.Transparent
                }
                val fg = when {
                    isExit || isObserved -> Color.White
                    isStop -> Color.White.copy(alpha = 0.90f)
                    else -> Color.White.copy(alpha = 0.45f)
                }
                Text(
                    text = shortName,
                    style = SnText.micro,
                    color = fg,
                    maxLines = 1,
                    modifier = Modifier
                        .clip(RoundedCornerShape(4.dp))
                        .background(bg)
                        .then(
                            if (!isStop) {
                                Modifier.semantics {
                                    contentDescription = TransitionStopStrings.passThroughChip(shortName).get(lang)
                                }
                            } else {
                                Modifier
                            },
                        )
                        .padding(horizontal = 3.dp, vertical = 1.dp),
                )
            }
        }

        if (exitSide != null) {
            Spacer(Modifier.width(4.dp))
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
                modifier = Modifier.semantics { if (doorLabel != null) contentDescription = doorLabel },
            ) {
                CabDoorDiagram(exitSide = exitSide, modifier = Modifier.size(18.dp))
                if (expanded && doorLabel != null) {
                    Text(
                        text = doorLabel,
                        style = SnText.micro,
                        color = Color.White,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

/**
 * Minimal vector cab diagram showing boarding door (bottom, neutral) and exit door
 * (highlighted in route blue: front = same side, rear = opposite side, left/right = side).
 */
@Composable
private fun CabDoorDiagram(exitSide: String, modifier: Modifier = Modifier) {
    Canvas(modifier = modifier) {
        val pad = size.minDimension * 0.14f
        val boxW = size.width - pad * 2f
        val boxH = size.height - pad * 2f
        drawRoundRect(
            color = Color.White.copy(alpha = 0.72f),
            topLeft = Offset(pad, pad),
            size = Size(boxW, boxH),
            cornerRadius = CornerRadius(3f, 3f),
            style = Stroke(width = 1.6f),
        )
        val stroke = 2.6f
        val doorSpanW = boxW * 0.56f
        val doorSpanH = boxH * 0.56f
        val cx = size.width / 2f
        val cy = size.height / 2f
        // Entry door reference bar on bottom edge (front/boarding wall).
        drawLine(
            color = Color.White.copy(alpha = 0.55f),
            start = Offset(cx - doorSpanW / 2f, size.height - pad),
            end = Offset(cx + doorSpanW / 2f, size.height - pad),
            strokeWidth = stroke,
        )
        // Exit door highlighted in bright cyan/blue.
        val exitColor = Color(0xFF5B9BFF)
        when (exitSide) {
            "front" -> drawLine(
                color = exitColor,
                start = Offset(cx - doorSpanW / 2f, size.height - pad),
                end = Offset(cx + doorSpanW / 2f, size.height - pad),
                strokeWidth = stroke + 0.6f,
            )
            "rear" -> drawLine(
                color = exitColor,
                start = Offset(cx - doorSpanW / 2f, pad),
                end = Offset(cx + doorSpanW / 2f, pad),
                strokeWidth = stroke + 0.6f,
            )
            "left" -> drawLine(
                color = exitColor,
                start = Offset(pad, cy - doorSpanH / 2f),
                end = Offset(pad, cy + doorSpanH / 2f),
                strokeWidth = stroke + 0.6f,
            )
            "right" -> drawLine(
                color = exitColor,
                start = Offset(size.width - pad, cy - doorSpanH / 2f),
                end = Offset(size.width - pad, cy + doorSpanH / 2f),
                strokeWidth = stroke + 0.6f,
            )
        }
    }
}
