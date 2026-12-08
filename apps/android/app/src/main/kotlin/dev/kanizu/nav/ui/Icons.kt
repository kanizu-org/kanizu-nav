package dev.kanizu.nav.ui

import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.PathBuilder
import androidx.compose.ui.graphics.vector.path
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * The shell's few icons, drawn here on a 24-unit grid with round caps and joins.
 * Each takes the shape and weight of the SF Symbol the iOS shell uses in the same
 * place; no icon font or icon library is bundled.
 */
object SnIcons {
    /** `line.3.horizontal`: the menu. */
    val menu: ImageVector by lazy {
        stroked("menu", SEMIBOLD) {
            moveTo(3.5f, 6.5f); horizontalLineTo(20.5f)
            moveTo(3.5f, 12f); horizontalLineTo(20.5f)
            moveTo(3.5f, 17.5f); horizontalLineTo(20.5f)
        }
    }

    /** `magnifyingglass`, at the weight of the text it sits beside. */
    val search: ImageVector by lazy {
        stroked("search", REGULAR) {
            moveTo(17.2f, 10.4f)
            arcToRelative(6.8f, 6.8f, 0f, true, true, -13.6f, 0f)
            arcToRelative(6.8f, 6.8f, 0f, true, true, 13.6f, 0f)
            moveTo(15.4f, 15.4f); lineTo(20.6f, 20.6f)
        }
    }

    /** `xmark`: close. */
    val close: ImageVector by lazy {
        stroked("close", SEMIBOLD) {
            moveTo(5.8f, 5.8f); lineTo(18.2f, 18.2f)
            moveTo(18.2f, 5.8f); lineTo(5.8f, 18.2f)
        }
    }

    /** `checkmark`: the station data in use. */
    val check: ImageVector by lazy {
        stroked("check", SEMIBOLD) {
            moveTo(4.5f, 12.8f); lineTo(9.6f, 18f); lineTo(19.5f, 6f)
        }
    }

    /** `map`: a folded map, for the whole-route overview. */
    val map: ImageVector by lazy {
        stroked("map", MEDIUM) {
            moveTo(3f, 6.6f); lineTo(9f, 4.2f); lineTo(15f, 6.6f); lineTo(21f, 4.2f)
            verticalLineTo(17.4f); lineTo(15f, 19.8f); lineTo(9f, 17.4f); lineTo(3f, 19.8f); close()
            moveTo(9f, 4.2f); verticalLineTo(17.4f)
            moveTo(15f, 6.6f); verticalLineTo(19.8f)
        }
    }

    /** `location.north.line.fill`: heading-up, and back to where the traveller is. */
    val headingUp: ImageVector by lazy {
        ImageVector.Builder("headingUp", 24.dp, 24.dp, 24f, 24f).apply {
            path(fill = SolidColor(Color.Black), stroke = SolidColor(Color.Black), strokeLineWidth = 1.4f, strokeLineJoin = StrokeJoin.Round, pathFillType = PathFillType.NonZero) {
                moveTo(12f, 8f); lineTo(18.2f, 20.6f); lineTo(12f, 17.6f); lineTo(5.8f, 20.6f); close()
            }
            path(stroke = SolidColor(Color.Black), strokeLineWidth = SEMIBOLD, strokeLineCap = StrokeCap.Round) {
                moveTo(7.2f, 3.6f); horizontalLineTo(16.8f)
            }
        }.build()
    }

    /** North compass needle arrow rotated to current camera bearing. */
    val compassNeedle: ImageVector by lazy {
        ImageVector.Builder("compassNeedle", 24.dp, 24.dp, 24f, 24f).apply {
            path(fill = SolidColor(Color.Black), stroke = SolidColor(Color.Black), strokeLineWidth = 1.4f, strokeLineJoin = StrokeJoin.Round, pathFillType = PathFillType.NonZero) {
                moveTo(12f, 3.5f); lineTo(17.5f, 19.5f); lineTo(12f, 16f); lineTo(6.5f, 19.5f); close()
            }
        }.build()
    }

    /** `arrow.up.arrow.down`: swap origin and destination. */
    val swap: ImageVector by lazy {
        stroked("swap", MEDIUM) {
            moveTo(8f, 18.5f); verticalLineTo(5.5f)
            moveTo(4.8f, 8.7f); lineTo(8f, 5.5f); lineTo(11.2f, 8.7f)
            moveTo(16f, 5.5f); verticalLineTo(18.5f)
            moveTo(12.8f, 15.3f); lineTo(16f, 18.5f); lineTo(19.2f, 15.3f)
        }
    }

    /** `chevron.right`: disclosure indicator for tappable rows. */
    val chevronRight: ImageVector by lazy {
        stroked("chevronRight", MEDIUM) {
            moveTo(9.5f, 6f); lineTo(15.5f, 12f); lineTo(9.5f, 18f)
        }
    }

    /** `chevron.up` / `chevron.down`: the compact floor rail's steppers. */
    val chevronUp: ImageVector by lazy {
        stroked("chevronUp", SEMIBOLD) {
            moveTo(6f, 14.5f); lineTo(12f, 8.5f); lineTo(18f, 14.5f)
        }
    }
    val chevronDown: ImageVector by lazy {
        stroked("chevronDown", SEMIBOLD) {
            moveTo(6f, 9.5f); lineTo(12f, 15.5f); lineTo(18f, 9.5f)
        }
    }

    /** `square.grid.2x2`: every floor at once. */
    val floorGrid: ImageVector by lazy {
        stroked("floorGrid", MEDIUM) {
            for ((x, y) in listOf(4.5f to 4.5f, 13.5f to 4.5f, 4.5f to 13.5f, 13.5f to 13.5f)) {
                moveTo(x, y); lineTo(x + 6f, y); lineTo(x + 6f, y + 6f); lineTo(x, y + 6f); close()
            }
        }
    }

    /** `square.3.layers.3d`: Single floor / All floors in 3D. */
    val layers: ImageVector by lazy {
        stroked("layers", MEDIUM) {
            moveTo(12f, 3.5f); lineTo(21f, 8f); lineTo(12f, 12.5f); lineTo(3f, 8f); close()
            moveTo(3f, 12f); lineTo(12f, 16.5f); lineTo(21f, 12f)
            moveTo(3f, 16f); lineTo(12f, 20.5f); lineTo(21f, 16f)
        }
    }

    /** `location.fill`: current location shortcut. */
    val location: ImageVector by lazy {
        ImageVector.Builder("location", 24.dp, 24.dp, 24f, 24f).apply {
            path(fill = SolidColor(Color.Black), stroke = SolidColor(Color.Black), strokeLineWidth = 1.4f, strokeLineJoin = StrokeJoin.Round, pathFillType = PathFillType.NonZero) {
                moveTo(20.2f, 3.8f); lineTo(12.8f, 20.6f); lineTo(10.8f, 13.2f); lineTo(3.4f, 11.2f); close()
            }
        }.build()
    }

    /** `mappin.and.ellipse`: pick a spot directly on the map. */
    val mapPin: ImageVector by lazy {
        stroked("mapPin", MEDIUM) {
            moveTo(16f, 8f)
            arcToRelative(4f, 4f, 0f, true, true, -8f, 0f)
            arcToRelative(4f, 4f, 0f, true, true, 8f, 0f)
            moveTo(12f, 12f); verticalLineTo(18.5f)
            moveTo(6.5f, 18.5f)
            arcToRelative(5.5f, 2.2f, 0f, true, false, 11f, 0f)
        }
    }

    val arrowUp: ImageVector by lazy {
        stroked("arrowUp", SEMIBOLD) {
            moveTo(12f, 19.5f); verticalLineTo(4.5f)
            moveTo(6.5f, 10f); lineTo(12f, 4.5f); lineTo(17.5f, 10f)
        }
    }

    val arrowDown: ImageVector by lazy {
        stroked("arrowDown", SEMIBOLD) {
            moveTo(12f, 4.5f); verticalLineTo(19.5f)
            moveTo(6.5f, 14f); lineTo(12f, 19.5f); lineTo(17.5f, 14f)
        }
    }

    val turnLeft: ImageVector by lazy {
        stroked("turnLeft", SEMIBOLD) {
            moveTo(17f, 19.5f); verticalLineTo(10.5f); horizontalLineTo(5.5f)
            moveTo(10f, 6f); lineTo(5.5f, 10.5f); lineTo(10f, 15f)
        }
    }

    val turnRight: ImageVector by lazy {
        stroked("turnRight", SEMIBOLD) {
            moveTo(7f, 19.5f); verticalLineTo(10.5f); horizontalLineTo(18.5f)
            moveTo(14f, 6f); lineTo(18.5f, 10.5f); lineTo(14f, 15f)
        }
    }

    val slightLeft: ImageVector by lazy {
        stroked("slightLeft", SEMIBOLD) {
            moveTo(15f, 19.5f); verticalLineTo(13f); lineTo(7.5f, 5.5f)
            moveTo(7.5f, 11.5f); verticalLineTo(5.5f); horizontalLineTo(13.5f)
        }
    }

    val slightRight: ImageVector by lazy {
        stroked("slightRight", SEMIBOLD) {
            moveTo(9f, 19.5f); verticalLineTo(13f); lineTo(16.5f, 5.5f)
            moveTo(10.5f, 5.5f); horizontalLineTo(16.5f); verticalLineTo(11.5f)
        }
    }

    val uTurn: ImageVector by lazy {
        stroked("uTurn", SEMIBOLD) {
            moveTo(17f, 19.5f); verticalLineTo(10f)
            arcToRelative(5f, 5f, 0f, false, false, -10f, 0f)
            verticalLineTo(17.5f)
            moveTo(3.5f, 14f); lineTo(7f, 17.5f); lineTo(10.5f, 14f)
        }
    }

    val gate: ImageVector by lazy {
        stroked("gate", MEDIUM) {
            moveTo(5f, 4.5f); verticalLineTo(19.5f)
            moveTo(19f, 4.5f); verticalLineTo(19.5f)
            moveTo(5f, 12f); horizontalLineTo(10f)
            moveTo(14f, 12f); horizontalLineTo(19f)
        }
    }

    val arrive: ImageVector by lazy {
        stroked("arrive", MEDIUM) {
            moveTo(6f, 20f); verticalLineTo(4.5f)
            moveTo(6f, 5f); horizontalLineTo(18f); lineTo(15.2f, 9.5f); lineTo(18f, 14f); horizontalLineTo(6f)
        }
    }

    val warning: ImageVector by lazy {
        stroked("warning", MEDIUM) {
            moveTo(12f, 4f); lineTo(20.5f, 19f); horizontalLineTo(3.5f); close()
            moveTo(12f, 10f); verticalLineTo(14f)
            moveTo(12f, 16.8f); verticalLineTo(17f)
        }
    }

    val sliders: ImageVector by lazy {
        stroked("sliders", MEDIUM) {
            moveTo(4f, 7f); horizontalLineTo(20f)
            moveTo(4f, 12f); horizontalLineTo(20f)
            moveTo(4f, 17f); horizontalLineTo(20f)
            moveTo(9f, 5f); verticalLineTo(9f)
            moveTo(15f, 10f); verticalLineTo(14f)
            moveTo(11f, 15f); verticalLineTo(19f)
        }
    }

    val chevronLeft: ImageVector by lazy {
        stroked("chevronLeft", MEDIUM) {
            moveTo(14.5f, 6f); lineTo(8.5f, 12f); lineTo(14.5f, 18f)
        }
    }

    val pause: ImageVector by lazy {
        stroked("pause", SEMIBOLD) {
            moveTo(8.5f, 6f); verticalLineTo(18f)
            moveTo(15.5f, 6f); verticalLineTo(18f)
        }
    }

    val play: ImageVector by lazy {
        ImageVector.Builder("play", 24.dp, 24.dp, 24f, 24f).apply {
            path(fill = SolidColor(Color.Black), stroke = SolidColor(Color.Black), strokeLineWidth = 1.4f, strokeLineJoin = StrokeJoin.Round, pathFillType = PathFillType.NonZero) {
                moveTo(7.5f, 5.5f); lineTo(18.5f, 12f); lineTo(7.5f, 18.5f); close()
            }
        }.build()
    }

    /** `stop.fill`: stop field trace recording. */
    val stop: ImageVector by lazy {
        ImageVector.Builder("stop", 24.dp, 24.dp, 24f, 24f).apply {
            path(fill = SolidColor(Color.Black), stroke = SolidColor(Color.Black), strokeLineWidth = 1.4f, strokeLineJoin = StrokeJoin.Round, pathFillType = PathFillType.NonZero) {
                moveTo(6.5f, 6.5f); horizontalLineTo(17.5f); verticalLineTo(17.5f); horizontalLineTo(6.5f); close()
            }
        }.build()
    }

    /** `star`: unsaved place. */
    val star: ImageVector by lazy {
        stroked("star", MEDIUM) {
            moveTo(12f, 3.2f)
            lineTo(14.7f, 8.7f); lineTo(20.8f, 9.6f)
            lineTo(16.4f, 13.8f); lineTo(17.4f, 19.8f)
            lineTo(12f, 17f); lineTo(6.6f, 19.8f)
            lineTo(7.6f, 13.8f); lineTo(3.2f, 9.6f)
            lineTo(9.3f, 8.7f); close()
        }
    }

    /** `star.fill`: saved place (My Spots). */
    val starFilled: ImageVector by lazy {
        ImageVector.Builder("starFilled", 24.dp, 24.dp, 24f, 24f).apply {
            path(fill = SolidColor(Color.Black), stroke = SolidColor(Color.Black), strokeLineWidth = 1.4f, strokeLineJoin = StrokeJoin.Round, pathFillType = PathFillType.NonZero) {
                moveTo(12f, 3.2f)
                lineTo(14.7f, 8.7f); lineTo(20.8f, 9.6f)
                lineTo(16.4f, 13.8f); lineTo(17.4f, 19.8f)
                lineTo(12f, 17f); lineTo(6.6f, 19.8f)
                lineTo(7.6f, 13.8f); lineTo(3.2f, 9.6f)
                lineTo(9.3f, 8.7f); close()
            }
        }.build()
    }

    /** `pencil`: rename a saved spot. */
    val pencil: ImageVector by lazy {
        stroked("pencil", MEDIUM) {
            moveTo(16.5f, 4.5f); lineTo(19.5f, 7.5f); lineTo(8.5f, 18.5f); lineTo(4.5f, 19.5f); lineTo(5.5f, 15.5f); close()
        }
    }

    /** `trash`: remove a saved spot. */
    val trash: ImageVector by lazy {
        stroked("trash", MEDIUM) {
            moveTo(4.5f, 6.5f); horizontalLineTo(19.5f)
            moveTo(9.5f, 6.5f); verticalLineTo(4.5f); horizontalLineTo(14.5f); verticalLineTo(6.5f)
            moveTo(6.5f, 6.5f); lineTo(7.5f, 19.5f); horizontalLineTo(16.5f); lineTo(17.5f, 6.5f)
            moveTo(10f, 10.5f); verticalLineTo(16f)
            moveTo(14f, 10.5f); verticalLineTo(16f)
        }
    }

    fun navGlyph(glyph: String): ImageVector = when (glyph) {
        "turn_left" -> turnLeft
        "turn_right" -> turnRight
        "slight_left" -> slightLeft
        "slight_right" -> slightRight
        "u_turn" -> uTurn
        "elevator_down", "escalator_down", "stairs_down", "ramp_down" -> arrowDown
        "gate" -> gate
        "arrive" -> arrive
        "warning" -> warning
        else -> arrowUp
    }

    private const val REGULAR = 1.7f
    private const val MEDIUM = 1.9f
    private const val SEMIBOLD = 2.2f

    private fun stroked(name: String, width: Float, shape: PathBuilder.() -> Unit): ImageVector =
        ImageVector.Builder(name, 24.dp, 24.dp, 24f, 24f).apply {
            path(stroke = SolidColor(Color.Black), strokeLineWidth = width, strokeLineCap = StrokeCap.Round, strokeLineJoin = StrokeJoin.Round, pathBuilder = shape)
        }.build()
}

/**
 * An icon sized like a glyph: [size] is in sp, so it grows with the font scale as an SF Symbol does with Dynamic Type.
 * Decorative unless [label] is given: the control it sits in carries the name.
 */
@Composable
fun SnIcon(icon: ImageVector, tint: Color, modifier: Modifier = Modifier, size: TextUnit = 22.sp, label: String? = null) {
    Icon(icon, contentDescription = label, tint = tint, modifier = modifier.size(with(LocalDensity.current) { size.toDp() }))
}
