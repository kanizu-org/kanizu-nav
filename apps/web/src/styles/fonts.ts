/**
 * Self-hosted type, loaded off the critical path.
 *
 *   Evolved preset:
 *     M PLUS 2       400 / 500 / 700 — interface text. On Apple devices app.css swaps this for the
 *                                      system stack, so these slices
 *                                      are never requested there.
 *     Barlow         600 / 700       — signage data: floor codes, track numbers, minutes, metres, yen
 *
 *   Reference preset (`[data-style='reference']`):
 *     Noto Sans JP   400 / 500 / 700 — interface text
 *     Roboto         400 / 500 / 700 — signage data & numerals
 *
 * Every face declares `font-display: swap`, so text paints at once in the system face and
 * re-flows once into the real one. Each Japanese face ships as unicode-range slices, so the
 * browser fetches only the slices actually used by the active preset.
 */
import '@fontsource/m-plus-2/400.css';
import '@fontsource/m-plus-2/500.css';
import '@fontsource/m-plus-2/700.css';
import '@fontsource/barlow/latin-600.css';
import '@fontsource/barlow/latin-700.css';
import '@fontsource/noto-sans-jp/400.css';
import '@fontsource/noto-sans-jp/500.css';
import '@fontsource/noto-sans-jp/700.css';
import '@fontsource/roboto/400.css';
import '@fontsource/roboto/500.css';
import '@fontsource/roboto/700.css';
