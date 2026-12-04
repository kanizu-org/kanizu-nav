/**
 * Self-hosted type, loaded off the critical path.
 *
 *   M PLUS 2  400 / 500 / 700 — all interface text
 *   Barlow    600 / 700       — signage data: floor codes, track numbers, minutes, metres, yen
 *
 * Every face declares `font-display: swap`, so text paints at once in the system face and
 * re-flows once into the real one. The Japanese face is ~120 unicode-range slices per
 * weight; the declarations alone are large, which is why this module is imported
 * dynamically and lands in its own stylesheet instead of the render-blocking one.
 */
import '@fontsource/m-plus-2/400.css';
import '@fontsource/m-plus-2/500.css';
import '@fontsource/m-plus-2/700.css';
import '@fontsource/barlow/latin-600.css';
import '@fontsource/barlow/latin-700.css';
