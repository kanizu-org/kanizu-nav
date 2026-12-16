package dev.kanizu.nav.ui

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * Sta.Navi design tokens: the same names and values as the iOS shell's
 * `UI/Tokens.swift`, which takes them from `apps/web/src/styles/tokens.css`
 * ("sunlit paper"). Components take every colour, size and radius from here.
 */
object SnColor {
    val paper = Color(0xFFF4F4F0)
    val paperDeep = Color(0xFFE8E7E1)
    val surface = Color(0xFFFFFFFF)
    val surfaceSunken = Color(0xFFF3F3EF)
    /**
     * Floating chrome over the map. iOS uses the system's regular material; a SurfaceView
     * cannot be blurred, so this is that material's tint alone, opaque enough to hide what is under it.
     */
    val material = Color(0xF0F7F7F5)
    val fill = Color(0x1F767680)
    val fillPress = Color(0x38767680)
    /** Over the map while the station sheet covers it. */
    val scrim = Color(0x5215181C)
    /** Behind the menu sheet: the lighter dimming of a system sheet. */
    val dim = Color(0x2915181C)

    val ink = Color(0xFF15181C)
    val ink2 = Color(0xFF454B54)
    val ink3 = Color(0xFF68707A)
    val ink4 = Color(0xFFA4AAB2)
    val hairline = Color(0x1F15181C)
    val onAccent = Color(0xFFFFFFFF)

    val brand = Color(0xFF0F6D72)
    val brandPress = Color(0xFF0B565A)
    val brandInk = Color(0xFF0B565A)
    val brandSoft = Color(0xFFE0F1F2)
    val route = Color(0xFF1A73E8)
    val routeSoft = Color(0xFFE6F0FD)
    val dest = Color(0xFFE0452B)
    val stepfree = Color(0xFF17803F)
    val stepfreeSoft = Color(0xFFE2F3E8)
    val stepfreeInk = Color(0xFF126B34)
    val ok = Color(0xFF17803F)
    val warn = Color(0xFF8F4B00)
    val warnSoft = Color(0xFFFFF2D3)
    val danger = Color(0xFFC8321F)
    val dangerSoft = Color(0xFFFCE9E6)
    val dangerInk = Color(0xFF7C1D12)
    val star = Color(0xFFE2A400)
    val starSoft = Color(0xFFFFF5D6)
}

/**
 * `--sn-text-*`, at the sizes of the Dynamic Type styles the iOS shell names
 * (title2, title3, headline, subheadline, caption, caption2 at the default size).
 * All in sp, so every size follows the reader's font scale.
 */
object SnText {
    val display = TextStyle(fontWeight = FontWeight.Bold, fontSize = 22.sp, lineHeight = 28.sp)
    val title = TextStyle(fontWeight = FontWeight.Bold, fontSize = 20.sp, lineHeight = 25.sp)
    val headline = TextStyle(fontWeight = FontWeight.SemiBold, fontSize = 17.sp, lineHeight = 22.sp)
    val body = TextStyle(fontWeight = FontWeight.Normal, fontSize = 15.sp, lineHeight = 20.sp)
    val callout = TextStyle(fontWeight = FontWeight.Medium, fontSize = 15.sp, lineHeight = 20.sp)
    val caption = TextStyle(fontWeight = FontWeight.Medium, fontSize = 12.sp, lineHeight = 16.sp)
    val micro = TextStyle(fontWeight = FontWeight.Bold, fontSize = 11.sp, lineHeight = 13.sp)
    /** Signage data — floor codes, minutes, metres — set tight and tabular. */
    val sign = TextStyle(fontWeight = FontWeight.Bold, fontSize = 15.sp, lineHeight = 20.sp, fontFeatureSettings = "tnum")
    /** A row of the menu: the system list's body size. */
    val row = TextStyle(fontWeight = FontWeight.Normal, fontSize = 17.sp, lineHeight = 22.sp)
    /** A section header or footer of the menu. */
    val footnote = TextStyle(fontWeight = FontWeight.Normal, fontSize = 13.sp, lineHeight = 18.sp)
}

object SnSpace {
    val s1 = 4.dp
    val s2 = 8.dp
    val s3 = 12.dp
    val s4 = 16.dp
    val s5 = 20.dp
    val s6 = 24.dp
    val s8 = 32.dp
    val gutter = 16.dp
    /** The smallest a control is drawn. Its touch target is Android's 48 dp all the same: `minimumInteractiveComponentSize()` after the clickable. */
    val hit = 44.dp
}

/** The shadows of the iOS shell: colour, blur radius and drop, as SwiftUI's `shadow(color:radius:y:)` takes them. */
object SnShadow {
    /** Floating chrome over the map. */
    val material = Shadow(SnColor.ink.copy(alpha = 0.18f), 6.dp, 2.dp)
    /** The step under way. */
    val banner = Shadow(SnColor.ink.copy(alpha = 0.2f), 8.dp, 3.dp)
    /** The thumb of a segmented control or a switch. */
    val thumb = Shadow(SnColor.ink.copy(alpha = 0.12f), 2.dp, 1.dp)
    /** The knob of a switch or a slider. */
    val knob = Shadow(SnColor.ink.copy(alpha = 0.2f), 3.dp, 2.dp)
    /** A sheet's top edge. */
    val sheet = Shadow(SnColor.ink.copy(alpha = 0.14f), 12.dp, 0.dp)

    data class Shadow(val color: Color, val radius: Dp, val y: Dp)
}

/** Sheet heights: the detents of the iOS shell's `StationSheet`. The fixed ones grow with the font scale. */
object SnSheet {
    val browse = 188.dp
    val detail = 230.dp
    val navigating = 132.dp
    /** The map peek under Results and Preview: room for the full 48 dp grabber over the gesture bar. */
    val peek = 48.dp
    /** The system's medium detent, as a fraction of the screen's height. */
    const val MEDIUM = 0.53f
    /** What the large detent leaves under the status bar. */
    val largeGap = 10.dp
    val grabberWidth = 36.dp
    val grabberHeight = 5.dp
    val grabberTop = 5.dp
    val grabberTouchWidth = 64.dp
    val grabberTouchHeight = 48.dp
}

/** Motion: one spring for anything that follows the finger, as the system sheet's. */
object SnMotion {
    const val SHEET_DAMPING = 0.9f
    const val SHEET_STIFFNESS = 380f
    /** A release faster than this goes to the next detent in its direction. */
    val flingVelocity = 300.dp
    /** A pressed control, as the iOS button style dims it. */
    const val PRESSED_ALPHA = 0.75f
}

object SnRadius {
    val xs = 6.dp
    val sm = 10.dp
    val md = 14.dp
    val lg = 20.dp
    val sheet = 26.dp
    val rail = 18.dp
}
