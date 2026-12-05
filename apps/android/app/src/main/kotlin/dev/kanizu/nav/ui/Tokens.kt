package dev.kanizu.nav.ui

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp

/**
 * Sta.Navi design tokens, ported 1:1 from `apps/web/src/styles/tokens.css`
 * ("sunlit paper"): same names minus the `--sn-` prefix, same values.
 * Components take every colour, size and radius from here.
 */
object SnColor {
    val paper = Color(0xFFF4F4F0)
    val paperDeep = Color(0xFFE8E7E1)
    val surface = Color(0xFFFFFFFF)
    val surfaceSunken = Color(0xFFF3F3EF)
    /** Floating chrome over the map (the web blurs behind it; a SurfaceView cannot be blurred, so this is the fill alone). */
    val material = Color(0xCCFFFFFF)
    val fill = Color(0x1F767680)
    val fillPress = Color(0x38767680)
    val scrim = Color(0x5215181C)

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
}

/** `--sn-text-*`: three weights only — 400 reads, 500 labels, 700 leads. */
object SnText {
    val display = TextStyle(fontWeight = FontWeight.Bold, fontSize = 24.sp, lineHeight = 28.8.sp, letterSpacing = (-0.02).em)
    val title = TextStyle(fontWeight = FontWeight.Bold, fontSize = 20.sp, lineHeight = 26.sp, letterSpacing = (-0.012).em)
    val headline = TextStyle(fontWeight = FontWeight.Bold, fontSize = 17.sp, lineHeight = 23.sp)
    val body = TextStyle(fontWeight = FontWeight.Normal, fontSize = 15.sp, lineHeight = 22.5.sp)
    val callout = TextStyle(fontWeight = FontWeight.Medium, fontSize = 14.sp, lineHeight = 19.6.sp)
    val caption = TextStyle(fontWeight = FontWeight.Medium, fontSize = 12.5.sp, lineHeight = 16.9.sp)
    val micro = TextStyle(fontWeight = FontWeight.Bold, fontSize = 11.sp, lineHeight = 13.2.sp, letterSpacing = 0.03.em)
    /** Signage data — floor codes, minutes, metres — set tight and tabular (the web's Barlow role). */
    val sign = TextStyle(fontWeight = FontWeight.Bold, fontSize = 14.sp, fontFeatureSettings = "tnum")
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
    /** Minimum touch target. */
    val hit = 44.dp
}

object SnRadius {
    val xs = 6.dp
    val sm = 10.dp
    val md = 14.dp
    val lg = 20.dp
    val sheet = 26.dp
    val rail = 18.dp
}
