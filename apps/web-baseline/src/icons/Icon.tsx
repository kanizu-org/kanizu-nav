import type { CSSProperties, ReactNode } from 'react';

/**
 * Sta.Navi icon set — original inline SVG drawn on the design system's 24 px grid
 * (2 px keylines, 20 px live area). Every glyph inherits `currentColor`, so the
 * colour coding lives in the tokens, not in the artwork.
 */

const S = { fill: 'none', stroke: 'currentColor', strokeWidth: 2, strokeLinecap: 'round', strokeLinejoin: 'round' } as const;
const F = { fill: 'currentColor', stroke: 'none' } as const;

const GLYPHS = {
  /* ── navigation & actions ── */
  arrow_back: <path {...S} d="M15 5l-7 7 7 7" />,
  arrow_forward: <path {...S} d="M9 5l7 7-7 7" />,
  arrow_down: <path {...S} d="M6 9.5l6 6 6-6" />,
  arrow_up: <path {...S} d="M6 14.5l6-6 6 6" />,
  arrow_right: <path {...S} d="M4 12h15m-5-6 6 6-6 6" />,
  arrow_insert: <path {...S} d="M18 18 7 7m0 8V7h8" />,
  drop_up: <path {...F} d="M7 14.5l5-5.5 5 5.5z" />,
  drop_down: <path {...F} d="M7 9.5l5 5.5 5-5.5z" />,
  open_in_new: (
    <>
      <path {...S} d="M19 13v5a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1h5" />
      <path {...S} d="M14 5h5v5m0-5-8 8" />
    </>
  ),
  search: (
    <>
      <circle {...S} cx="10.5" cy="10.5" r="6" />
      <path {...S} d="M15 15l5 5" />
    </>
  ),
  plus: <path {...S} d="M12 5v14M5 12h14" />,
  minus: <path {...S} d="M5 12h14" />,
  close: <path {...S} d="M6 6l12 12M18 6 6 18" />,
  check: <path {...S} d="M5 12.5l4.5 4.5L19 7.5" />,
  setting: (
    <>
      <path
        {...S}
        strokeWidth={1.8}
        d="M10.3 3.5h3.4l.6 2.5 1.7 1 2.5-.8 1.7 3-1.9 1.7v2l1.9 1.7-1.7 3-2.5-.8-1.7 1-.6 2.5h-3.4l-.6-2.5-1.7-1-2.5.8-1.7-3 1.9-1.7v-2L3.8 9.2l1.7-3 2.5.8 1.7-1z"
      />
      <circle {...S} strokeWidth={1.8} cx="12" cy="12" r="3" />
    </>
  ),
  info: (
    <>
      <circle {...S} strokeWidth={1.8} cx="12" cy="12" r="8.5" />
      <path {...S} d="M12 11v5.5" />
      <circle {...F} cx="12" cy="7.8" r="1.2" />
    </>
  ),
  warning: (
    <>
      <path {...S} strokeWidth={1.8} d="M12 4 21 19.5H3z" />
      <path {...S} d="M12 10v4.5" />
      <circle {...F} cx="12" cy="17" r="1.1" />
    </>
  ),
  swap: <path {...S} strokeWidth={1.8} d="M8 19V5m0 0L4.5 8.5M8 5l3.5 3.5M16 5v14m0 0-3.5-3.5M16 19l3.5-3.5" />,
  category: (
    <>
      <circle {...F} cx="5.5" cy="6.5" r="1.5" />
      <circle {...F} cx="5.5" cy="12" r="1.5" />
      <circle {...F} cx="5.5" cy="17.5" r="1.5" />
      <path {...S} d="M10 6.5h10M10 12h10M10 17.5h10" />
    </>
  ),
  share: (
    <>
      <path {...S} strokeWidth={1.8} d="M8 9.5H6.5a1 1 0 0 0-1 1V19a1 1 0 0 0 1 1h11a1 1 0 0 0 1-1v-8.5a1 1 0 0 0-1-1H16" />
      <path {...S} strokeWidth={1.8} d="M12 14.5V3.5m0 0L8.5 7M12 3.5 15.5 7" />
    </>
  ),
  route: (
    <>
      <path {...S} strokeWidth={1.8} d="M7 8v8.5a2.5 2.5 0 0 0 5 0v-9a2.5 2.5 0 0 1 5 0V16" />
      <path {...S} strokeWidth={1.8} d="M4.5 10.5 7 8l2.5 2.5M14.5 13.5 17 16l2.5-2.5" />
    </>
  ),
  myspot: <path {...S} strokeWidth={1.8} d="M12 3.8l2.5 5.1 5.6.8-4 4 1 5.5-5.1-2.7-5.1 2.7 1-5.5-4-4 5.6-.8z" />,
  myspot_fill: <path {...F} d="M12 2.8l2.8 5.7 6.3.9-4.5 4.5 1.1 6.3-5.7-3-5.7 3 1.1-6.3-4.5-4.5 6.3-.9z" />,
  navi: <path {...S} strokeWidth={1.8} d="M20 4 4.5 10.5l6.5 2.5 2.5 6.5z" />,
  navi_fill: <path {...F} d="M21 3 3 10.5l7.5 3 3 7.5z" />,
  edit: <path {...S} strokeWidth={1.8} d="M4.5 19.5l1-4L16 5l3 3L8.5 18.5zM14 7l3 3" />,
  language: (
    <>
      <circle {...S} strokeWidth={1.6} cx="12" cy="12" r="8.5" />
      <path {...S} strokeWidth={1.6} d="M3.5 12h17M12 3.5c-5 5-5 12 0 17m0-17c5 5 5 12 0 17" />
    </>
  ),
  thumb_up: (
    <>
      <path {...S} strokeWidth={1.8} d="M8 10.5l3.5-6.5c1.6 0 2.6 1.3 2.3 2.9l-.5 2.6h4.4a1.8 1.8 0 0 1 1.8 2.2l-1.3 6a2 2 0 0 1-2 1.6H8z" />
      <path {...S} strokeWidth={1.8} d="M4 10.5h4v8.8H4z" />
    </>
  ),
  thumb_up_fill: (
    <>
      <path {...F} d="M9 10.3l3-6.3c1.9 0 3.1 1.5 2.8 3.4l-.4 2.1h3.8a2.3 2.3 0 0 1 2.3 2.8l-1.3 6A2.5 2.5 0 0 1 16.7 20.3H9z" />
      <path {...F} d="M3.5 10.3h4v10h-4z" />
    </>
  ),

  /* ── floor access & route ── */
  stairs: <path {...S} d="M4 19h4v-4.5h4V10h4V5.5h4" />,
  escalator: (
    <>
      <path {...S} strokeWidth={1.8} d="M3.5 18.5H8L16 8h4.5" />
      <circle {...F} cx="9" cy="6" r="1.8" />
      <path {...S} strokeWidth={1.8} d="M7.5 15.5 12 9.5" />
    </>
  ),
  elevator: (
    <>
      <rect {...S} strokeWidth={1.8} x="4.5" y="7.5" width="15" height="12.5" rx="1" />
      <path {...S} strokeWidth={1.8} d="M12 7.5V20" />
      <path {...F} d="M8.5 2.5l2.3 3H6.2zM15.5 5.5l-2.3-3h4.6z" />
    </>
  ),
  elevator_up: (
    <>
      <rect {...S} strokeWidth={1.8} x="4.5" y="7.5" width="15" height="12.5" rx="1" />
      <path {...S} strokeWidth={1.8} d="M12 7.5V20" />
      <path {...F} d="M12 1.8l3.2 3.7H8.8z" />
    </>
  ),
  elevator_down: (
    <>
      <rect {...S} strokeWidth={1.8} x="4.5" y="7.5" width="15" height="12.5" rx="1" />
      <path {...S} strokeWidth={1.8} d="M12 7.5V20" />
      <path {...F} d="M12 5.5 8.8 1.8h6.4z" />
    </>
  ),
  slope: (
    <>
      <path {...S} strokeWidth={1.8} d="M3.5 19.5h17v-9z" />
      <circle {...F} cx="8" cy="8" r="1.8" />
    </>
  ),
  walk: (
    <>
      <circle {...F} cx="13" cy="4.3" r="2" />
      <path {...S} strokeWidth={1.8} d="M9 21l2.3-6.5L9.8 12l1-4.5 3.2 1 1.5 3 3 1M11 8 7.5 9.5l-1 3.5M13.5 13.5l2 3 .5 4.5" />
    </>
  ),
  roof: (
    <>
      <path {...S} strokeWidth={1.8} d="M4 8.5 12 4l8 4.5" />
      <circle {...F} cx="12" cy="10.5" r="1.7" />
      <path {...S} strokeWidth={1.8} d="M9.5 21l1.5-4-.5-3.5h3L13 17l1.5 4" />
    </>
  ),
  gate: (
    <>
      <path {...S} strokeWidth={1.8} d="M5 19V7.5A2.5 2.5 0 0 1 7.5 5h0A2.5 2.5 0 0 1 10 7.5V19M14 19V7.5A2.5 2.5 0 0 1 16.5 5h0A2.5 2.5 0 0 1 19 7.5V19" />
      <path {...S} strokeWidth={1.8} d="M10 12h4" />
    </>
  ),

  /* ── people & amenities ── */
  wheel_chair: (
    <>
      <circle {...F} cx="10.5" cy="4.5" r="1.9" />
      <path {...S} strokeWidth={1.8} d="M10.5 8v6h5l2.5 4.5" />
      <path {...S} strokeWidth={1.8} d="M8.3 11.2A5 5 0 1 0 14.5 18" />
      <path {...S} strokeWidth={1.8} d="M11 10.5h4" />
    </>
  ),
  man: (
    <>
      <circle {...F} cx="12" cy="4.3" r="2.1" />
      <path {...F} d="M8.5 8h7a1.2 1.2 0 0 1 1.2 1.2V15h-1.9v6.5h-2.1V16h-1.4v5.5H9.2V15H7.3V9.2A1.2 1.2 0 0 1 8.5 8z" />
    </>
  ),
  woman: (
    <>
      <circle {...F} cx="12" cy="4.3" r="2.1" />
      <path {...F} d="M10.3 8h3.4l3.3 9h-2.8v4.5h-1.7V17h-1v4.5H9.8V17H7z" />
    </>
  ),
  baby: (
    <>
      <circle {...F} cx="12" cy="5.5" r="2.5" />
      <path {...F} d="M7 10.5h10l-1.3 4.5 1.8 4-1.7.9L13.7 16h-3.4l-2.1 3.9-1.7-.9 1.8-4z" />
    </>
  ),
  ostomate: (
    <>
      <circle {...F} cx="12" cy="4.3" r="2.1" />
      <path {...F} d="M8 8h8l-1.2 13.5H9.2z" />
      <path fill="#fff" d="M11 12.2h2v2h2v2h-2v2h-2v-2H9v-2h2z" />
    </>
  ),

  /* ── category pictograms (drawn to sit white-on-colour inside a 24 px pin) ── */
  cat_restaurant: (
    <>
      <path {...S} d="M7.5 3.5v6a2 2 0 0 0 4 0v-6M9.5 3.5V20.5" />
      <path {...S} d="M16.5 20.5v-17c-2 1.5-3 4-3 7.5h3" />
    </>
  ),
  cat_cafe: (
    <>
      <path {...F} d="M4.5 8.5h12v5a5 5 0 0 1-5 5h-2a5 5 0 0 1-5-5z" />
      <path {...S} strokeWidth={1.8} d="M16.5 10h1.5a2 2 0 0 1 0 4h-1.5" />
    </>
  ),
  cat_bar: <path {...S} strokeWidth={1.8} d="M5 5h14l-7 8zM12 13v6.5M8.5 19.5h7" />,
  cat_takeout: (
    <>
      <path {...F} d="M5 9h14l-1.3 10.5a1 1 0 0 1-1 .9H7.3a1 1 0 0 1-1-.9z" />
      <path {...S} strokeWidth={1.8} d="M8.5 9V7a3.5 3.5 0 0 1 7 0v2" />
    </>
  ),
  cat_shop: (
    <>
      <path {...S} strokeWidth={1.8} d="M5.5 8h13l-.8 11.5H6.3z" />
      <path {...S} strokeWidth={1.8} d="M9 11V7a3 3 0 0 1 6 0v4" />
    </>
  ),
  cat_gift: (
    <>
      <rect {...S} strokeWidth={1.8} x="4.5" y="9" width="15" height="10.5" rx="1" />
      <path {...S} strokeWidth={1.8} d="M12 9v10.5M4.5 13h15M12 9c-2-4-6-3-5-1 .5 1 3 1 5 1zm0 0c2-4 6-3 5-1-.5 1-3 1-5 1z" />
    </>
  ),
  cat_convenience: (
    <>
      <path {...S} strokeWidth={1.8} d="M4.5 10.5V19.5h15V10.5" />
      <path {...F} d="M3.5 5h17l1 5.5h-19z" />
      <path {...S} strokeWidth={1.8} d="M10 19.5v-5h4v5" />
    </>
  ),
  cat_drugstore: (
    <>
      <rect {...S} strokeWidth={1.8} x="4.5" y="4.5" width="15" height="15" rx="2" />
      <path {...S} d="M12 8.5v7M8.5 12h7" />
    </>
  ),
  cat_fashion: <path {...S} strokeWidth={1.8} d="M9 4.5 4 7.5l2 3.5 2-1v9.5h8V10l2 1 2-3.5-5-3c-.5 1.5-1.5 2.5-3 2.5s-2.5-1-3-2.5z" />,
  cat_book: (
    <>
      <path {...S} strokeWidth={1.8} d="M12 6.5c-2-1.5-4.5-2-7.5-1.5v13c3-.5 5.5 0 7.5 1.5 2-1.5 4.5-2 7.5-1.5V5c-3-.5-5.5 0-7.5 1.5z" />
      <path {...S} strokeWidth={1.8} d="M12 6.5v13" />
    </>
  ),
  cat_clinic: (
    <>
      <circle {...S} strokeWidth={1.8} cx="12" cy="12" r="8" />
      <path {...S} d="M12 8v8M8 12h8" />
    </>
  ),
  cat_beauty: (
    <>
      <circle {...S} strokeWidth={1.8} cx="7" cy="17" r="2.5" />
      <circle {...S} strokeWidth={1.8} cx="17" cy="17" r="2.5" />
      <path {...S} strokeWidth={1.8} d="M8.5 15 17 4M15.5 15 7 4" />
    </>
  ),
  cat_toilet: (
    <>
      <circle {...F} cx="8" cy="5" r="1.9" />
      <path {...F} d="M5.5 8.2h5a1 1 0 0 1 1 1V14H10v6H6v-6H4.5V9.2a1 1 0 0 1 1-1z" />
      <circle {...F} cx="16.5" cy="5" r="1.9" />
      <path {...F} d="M15 8.2h3l2.5 7.3h-2.2V20h-3.6v-4.5h-2.2z" />
    </>
  ),
  cat_baby: (
    <>
      <circle {...F} cx="12" cy="6" r="2.8" />
      <path {...F} d="M6.5 11h11l-1.5 4.5 2 3.6-1.8 1L13.8 16h-3.6l-2.4 4.1-1.8-1 2-3.6z" />
    </>
  ),
  cat_locker: (
    <>
      <rect {...S} strokeWidth={1.8} x="6" y="7.5" width="12" height="12.5" rx="1.5" />
      <path {...S} strokeWidth={1.8} d="M9.5 7.5V5.5a2.5 2.5 0 0 1 5 0v2M9.5 11.5h5" />
      <circle {...F} cx="12" cy="15.5" r="1.4" />
    </>
  ),
  cat_battery: (
    <>
      <rect {...S} strokeWidth={1.8} x="7" y="6" width="10" height="14.5" rx="1.5" />
      <path {...S} d="M10.5 3.5h3" />
      <path {...F} d="M12.8 9l-3 4.3h2l-.6 3.7 3-4.3h-2z" />
    </>
  ),
  cat_waiting: (
    <>
      <path {...S} strokeWidth={1.8} d="M6 5v9h9M6 14l-1.5 6M15 14l3.5 6M10 14v6" />
      <path {...S} strokeWidth={1.8} d="M15 14v-3.5a2 2 0 0 1 4 0V14" />
    </>
  ),
  cat_work: (
    <>
      <rect {...S} strokeWidth={1.8} x="4" y="5.5" width="16" height="10.5" rx="1" />
      <path {...S} strokeWidth={1.8} d="M2.5 19.5h19" />
    </>
  ),
  cat_atm: (
    <>
      <circle {...S} strokeWidth={1.8} cx="12" cy="12" r="8" />
      <path {...S} strokeWidth={1.8} d="M8.5 7.5l3.5 5 3.5-5M12 12.5v4.5M9 13h6M9 15.5h6" />
    </>
  ),
  cat_information: (
    <>
      <circle {...F} cx="12" cy="6" r="1.9" />
      <path {...S} strokeWidth={2.4} d="M12 10.5v8.5" />
      <path {...S} strokeWidth={1.8} d="M9.5 10.5H12M9.5 19.5h5" />
    </>
  ),
  cat_lost: (
    <>
      <path {...S} strokeWidth={1.8} d="M7 8.5h10l1.5 11h-13z" />
      <path {...S} strokeWidth={1.8} d="M9.5 8.5v-2a2.5 2.5 0 0 1 5 0v2" />
      <path {...S} strokeWidth={1.8} d="M11 12.5a1.5 1.5 0 1 1 1.7 1.5v1" />
      <circle {...F} cx="12.7" cy="17.2" r=".9" />
    </>
  ),
  cat_police: <path {...S} strokeWidth={1.8} d="M12 3.5 5 6.5v5c0 4.5 3 7.5 7 9 4-1.5 7-4.5 7-9v-5z" />,
  cat_aed: (
    <>
      <path {...S} strokeWidth={1.8} d="M12 20S4 15 4 9.5A4.3 4.3 0 0 1 12 7a4.3 4.3 0 0 1 8 2.5C20 15 12 20 12 20z" />
      <path {...F} d="M12.8 8.5 9.5 13h2.2l-.7 3.5 3.5-4.7h-2.2z" />
    </>
  ),
  cat_smoking: (
    <>
      <path {...S} d="M3.5 16.5h13" />
      <path {...S} strokeWidth={1.8} d="M19 15.5v2M21 15.5v2M16.5 12.5c0-2.5 2.5-2 2.5-4.5 0-1.5-1-2.5-2.5-2.5" />
    </>
  ),
  cat_wifi: (
    <>
      <path {...S} strokeWidth={1.8} d="M3.5 9.5c5-4.5 12-4.5 17 0M6.5 13c3.3-3 7.7-3 11 0M9.5 16.2c1.6-1.3 3.4-1.3 5 0" />
      <circle {...F} cx="12" cy="19" r="1.2" />
    </>
  ),
  cat_hazard: (
    <>
      <path {...S} strokeWidth={1.8} d="M12 4 21 19.5H3z" />
      <path {...S} d="M12 10v4.5" />
      <circle {...F} cx="12" cy="17" r="1.1" />
    </>
  ),
  cat_gate: (
    <>
      <path {...F} d="M4 6.5h5v11H4zM15 6.5h5v11h-5z" />
      <path {...S} strokeWidth={1.8} d="M9 12h6" />
    </>
  ),
  cat_ticket: (
    <>
      <path {...S} strokeWidth={1.8} d="M3.5 7.5h17v3a1.5 1.5 0 0 0 0 3v3h-17v-3a1.5 1.5 0 0 0 0-3z" />
      <path {...S} strokeWidth={1.8} strokeDasharray="1.5 2.5" d="M14.5 8v8" />
    </>
  ),
  cat_fare: (
    <>
      <rect {...S} strokeWidth={1.8} x="5" y="4" width="14" height="16" rx="1.5" />
      <path {...S} strokeWidth={1.8} d="M8.5 8h7M8.5 12h3M14.5 15v2" />
    </>
  ),
  cat_train: (
    <>
      <rect {...S} strokeWidth={1.8} x="6" y="3.5" width="12" height="13.5" rx="2.5" />
      <path {...S} strokeWidth={1.8} d="M6 11h12M8.5 20.5l1.5-3.5M15.5 20.5 14 17" />
      <circle {...F} cx="9.3" cy="14" r="1" />
      <circle {...F} cx="14.7" cy="14" r="1" />
    </>
  ),
  cat_bus: (
    <>
      <rect {...S} strokeWidth={1.8} x="5" y="4" width="14" height="13.5" rx="2" />
      <path {...S} strokeWidth={1.8} d="M5 11.5h14M7.5 17.5v2.5M16.5 17.5v2.5" />
      <circle {...F} cx="8.5" cy="14.5" r="1" />
      <circle {...F} cx="15.5" cy="14.5" r="1" />
    </>
  ),
  cat_taxi: (
    <>
      <path {...S} strokeWidth={1.8} d="M4.5 17.5v-4.5l2-5h11l2 5v4.5zM4.5 13h15M9.5 8V5.5h5V8M6.5 17.5v2M17.5 17.5v2" />
    </>
  ),
  cat_parking: (
    <>
      <rect {...S} strokeWidth={1.8} x="4.5" y="4.5" width="15" height="15" rx="2" />
      <path {...S} d="M10 16.5v-9h3a2.7 2.7 0 0 1 0 5.4h-3" />
    </>
  ),
  cat_landmark: (
    <>
      <path {...S} strokeWidth={1.8} d="M4 19.5h16M6 19.5v-8M10 19.5v-8M14 19.5v-8M18 19.5v-8M3.5 9 12 4l8.5 5z" />
    </>
  ),
  cat_other: (
    <>
      <circle {...F} cx="6" cy="12" r="1.9" />
      <circle {...F} cx="12" cy="12" r="1.9" />
      <circle {...F} cx="18" cy="12" r="1.9" />
    </>
  ),
  cat_exit: <path {...S} strokeWidth={1.8} d="M13 4.5H6v15h7M10.5 12H20m0 0-3.5-3.5M20 12l-3.5 3.5" />,
} satisfies Record<string, ReactNode>;

export type IconName = keyof typeof GLYPHS;

export function Icon({ name, size = 24, className, style, title }: { name: IconName; size?: number; className?: string; style?: CSSProperties; title?: string }) {
  return (
    <svg
      className={className}
      style={style}
      width={size}
      height={size}
      viewBox="0 0 24 24"
      role={title ? 'img' : undefined}
      aria-label={title}
      aria-hidden={title ? undefined : true}
      focusable="false"
    >
      {GLYPHS[name]}
    </svg>
  );
}

/** North-up compass: a red needle under an "N", drawn at the control's own 24 px size. */
export function CompassGlyph({ size = 24 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path fill="var(--p-vermilion-1000)" d="M5.8 4.8V.6h1.1l2 2.7V.6h1v4.2H8.8L6.8 2.1v2.7z" transform="translate(4.2 0)" />
      <path fill="var(--p-vermilion-1000)" d="M12 8 17.5 20.5 12 17.3 6.5 20.5z" />
    </svg>
  );
}

/** "3D" / "2D" lettering for the map-mode control. */
export function ModeGlyph({ mode }: { mode: '2D' | '3D' }) {
  return (
    <svg width={24} height={24} viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <text x="12" y="16.5" textAnchor="middle" fontFamily="var(--font-number)" fontWeight="700" fontSize="12.5" fill="var(--icon-primary)">
        {mode}
      </text>
    </svg>
  );
}

/** Locker availability mark: ○ plenty · △ few left · × full · ? no live count. */
export function LockerMark({ state, size = 14 }: { state: 'ok' | 'few' | 'full' | 'unknown'; size?: number }) {
  const common = { fill: 'none', strokeWidth: 2.2, strokeLinecap: 'round' as const, strokeLinejoin: 'round' as const };
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      {state === 'ok' && <circle {...common} stroke="var(--p-mono-700)" cx="12" cy="12" r="7.5" />}
      {state === 'few' && <path {...common} stroke="var(--icon-caution)" d="M12 4.5 20.5 19h-17z" />}
      {state === 'full' && <path {...common} stroke="var(--icon-danger)" d="M5.5 5.5l13 13M18.5 5.5l-13 13" />}
      {state === 'unknown' && <path {...common} stroke="var(--icon-secondary)" d="M6 12h12" />}
    </svg>
  );
}

/** Crowd level: three figures filled left to right. Teal one · amber two · red three. */
export function CrowdGlyph({ level }: { level: 0 | 1 | 2 }) {
  const color = level === 0 ? 'var(--status-available)' : level === 1 ? 'var(--status-crowded)' : 'var(--status-full)';
  const person = (x: number, on: boolean) => (
    <g key={x} fill={on ? color : 'var(--icon-tertiary)'}>
      <circle cx={x + 3} cy="2.6" r="2.1" />
      <path d={`M${x + 0.5} 6h5a.9.9 0 0 1 .9.9V11H${x + 5}v5H${x + 1}v-5H${x - 0.4}V6.9A.9.9 0 0 1 ${x + 0.5} 6z`} />
    </g>
  );
  return (
    <svg width={20} height={16} viewBox="0 0 20 16" aria-hidden="true" focusable="false">
      {person(0.5, true)}
      {person(7, level >= 1)}
      {person(13.5, level >= 2)}
    </svg>
  );
}

/** Speech-bubble pointer for floor-transition callouts. */
export function BubbleTail({ side }: { side: 'left' | 'right' }) {
  return (
    <svg width={10} height={12} viewBox="0 0 10 12" aria-hidden="true" focusable="false" style={side === 'left' ? { transform: 'scaleX(-1)' } : undefined}>
      <path fill="var(--fill-surface)" d="M0 0c2 3.5 5 5.5 10 6-5 .5-8 2.5-10 6z" />
    </svg>
  );
}
