package dev.kanizu.nav.map

import kotlin.math.roundToInt

/**
 * The `map.set_obstacles` payload for the controls floating over the map (the floor rail, the 2D/3D and
 * re-centre buttons): each `[left, top, right, bottom]` in pixels of the map view, sent in points with every
 * edge on a whole pixel, so a spring settling by fractions of one changes nothing. Empty ones are left out.
 */
/** Hard limit enforced by Rust `Obstacles::MAX`. */
const val MAX_OBSTACLES = 8

fun obstaclesJson(rectsPx: List<FloatArray>, density: Float): String =
    rectsPx
        .filter { it.size == 4 && it[2] > it[0] && it[3] > it[1] && it.all(Float::isFinite) }
        .take(MAX_OBSTACLES)
        .joinToString(",", "{\"rects\":[", "]}") { r ->
            val (x0, y0, x1, y1) = r.map { it.roundToInt() }
            "{\"x\":${x0 / density},\"y\":${y0 / density},\"w\":${(x1 - x0) / density},\"h\":${(y1 - y0) / density}}"
        }
