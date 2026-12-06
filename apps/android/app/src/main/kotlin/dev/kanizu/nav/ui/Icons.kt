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
