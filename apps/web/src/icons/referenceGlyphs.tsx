import type { ReactNode } from 'react';
import type { PictoName, WayName } from './picto/glyphs.ts';

/**
 * Clean-room 24 px reference SVG glyph set (2 px / 1.8 px round-cap keylines,
 * 20 px live area), mapped 1:1 to every `PictoName` and `WayName` used by the app.
 * Every glyph inherits `currentColor` so tile tones and contrast tokens work identically
 * across both `evolved` and `reference` style presets.
 */

const S = {
  fill: 'none',
  stroke: 'currentColor',
  strokeWidth: 2,
  strokeLinecap: 'round',
  strokeLinejoin: 'round',
} as const;

const F = {
  fill: 'currentColor',
  stroke: 'none',
} as const;

const ESCALATOR_BASE = (
  <>
    <path {...S} strokeWidth={1.8} d="M3.5 18.5H8L16 8h4.5" />
    <circle {...F} cx="9" cy="6" r="1.8" />
    <path {...S} strokeWidth={1.8} d="M7.5 15.5 12 9.5" />
  </>
);

export const REFERENCE_PICTO: Record<PictoName, ReactNode> = {
  /* ── restrooms ── */
  toilet: (
    <>
      <circle {...F} cx="8" cy="5" r="1.9" />
      <path {...F} d="M5.5 8.2h5a1 1 0 0 1 1 1V14H10v6H6v-6H4.5V9.2a1 1 0 0 1 1-1z" />
      <circle {...F} cx="16.5" cy="5" r="1.9" />
      <path {...F} d="M15 8.2h3l2.5 7.3h-2.2V20h-3.6v-4.5h-2.2z" />
    </>
  ),
  'toilet-men': (
    <>
      <circle {...F} cx="12" cy="4.3" r="2.1" />
      <path {...F} d="M8.5 8h7a1.2 1.2 0 0 1 1.2 1.2V15h-1.9v6.5h-2.1V16h-1.4v5.5H9.2V15H7.3V9.2A1.2 1.2 0 0 1 8.5 8z" />
    </>
  ),
  'toilet-women': (
    <>
      <circle {...F} cx="12" cy="4.3" r="2.1" />
      <path {...F} d="M10.3 8h3.4l3.3 9h-2.8v4.5h-1.7V17h-1v4.5H9.8V17H7z" />
    </>
  ),
  'toilet-accessible': (
    <>
      <circle {...F} cx="10.5" cy="4.5" r="1.9" />
      <path {...S} strokeWidth={1.8} d="M10.5 8v6h5l2.5 4.5" />
      <path {...S} strokeWidth={1.8} d="M8.3 11.2A5 5 0 1 0 14.5 18" />
      <path {...S} strokeWidth={1.8} d="M11 10.5h4" />
    </>
  ),
  'toilet-diaper': (
    <>
      <circle {...F} cx="12" cy="5.5" r="2.5" />
      <path {...F} d="M7 10.5h10l-1.3 4.5 1.8 4-1.7.9L13.7 16h-3.4l-2.1 3.9-1.7-.9 1.8-4z" />
    </>
  ),
  'toilet-ostomate': (
    <>
      <circle {...F} cx="12" cy="4.3" r="2.1" />
      <path
        {...F}
        fillRule="evenodd"
        d="M8 8h8l-1.2 13.5H9.2z M11 12.2h2v2h2v2h-2v2h-2v-2H9v-2h2z"
      />
    </>
  ),

  /* ── lockers & luggage ── */
  locker: (
    <>
      <rect {...S} strokeWidth={1.8} x="6" y="7.5" width="12" height="12.5" rx="1.5" />
      <path {...S} strokeWidth={1.8} d="M9.5 7.5V5.5a2.5 2.5 0 0 1 5 0v2M9.5 11.5h5" />
      <circle {...F} cx="12" cy="15.5" r="1.4" />
    </>
  ),
  'luggage-counter': (
    <>
      <rect {...S} strokeWidth={1.8} x="6" y="7" width="12" height="9.5" rx="1.5" />
      <path {...S} strokeWidth={1.8} d="M9.5 7V5a2.5 2.5 0 0 1 5 0v2M9.5 7v9.5M14.5 7v9.5" />
      <path {...S} strokeWidth={1.8} d="M3.5 19.5h17" />
    </>
  ),

  /* ── connectors ── */
  elevator: (
    <>
      <rect {...S} strokeWidth={1.8} x="4.5" y="7.5" width="15" height="12.5" rx="1" />
      <path {...S} strokeWidth={1.8} d="M12 7.5V20" />
      <path {...F} d="M8.5 2.5l2.3 3H6.2zM15.5 5.5l-2.3-3h4.6z" />
    </>
  ),
  'escalator-up': (
    <>
      {ESCALATOR_BASE}
      <path {...S} strokeWidth={1.8} d="M18 19.5v-6m0 0-2.5 2.5M18 13.5l2.5 2.5" />
    </>
  ),
  'escalator-down': (
    <>
      {ESCALATOR_BASE}
      <path {...S} strokeWidth={1.8} d="M18 13.5v6m0 0-2.5-2.5M18 19.5l2.5-2.5" />
    </>
  ),
  stairs: <path {...S} d="M4 19h4v-4.5h4V10h4V5.5h4" />,
  ramp: (
    <>
      <path {...S} strokeWidth={1.8} d="M3.5 19.5h17v-9z" />
      <circle {...F} cx="8" cy="8" r="1.8" />
    </>
  ),
  'moving-walk': (
    <>
      <rect {...S} strokeWidth={1.8} x="3" y="16.5" width="18" height="3.5" rx="1.75" />
      <circle {...F} cx="9" cy="5.5" r="1.8" />
      <path {...S} strokeWidth={1.8} d="M9 9v5.5" />
      <path {...S} strokeWidth={1.8} d="M13.5 11.5h6.5m-2.5-2.5 2.5 2.5-2.5 2.5" />
    </>
  ),

  /* ── gates & exits ── */
  gate: (
    <>
      <path {...S} strokeWidth={1.8} d="M5 19V7.5A2.5 2.5 0 0 1 7.5 5h0A2.5 2.5 0 0 1 10 7.5V19M14 19V7.5A2.5 2.5 0 0 1 16.5 5h0A2.5 2.5 0 0 1 19 7.5V19" />
      <path {...S} strokeWidth={1.8} d="M10 12h4" />
    </>
  ),
  'gate-ic': (
    <>
      <rect {...S} strokeWidth={1.8} x="10.5" y="3.5" width="9.5" height="6" rx="1" />
      <path {...S} strokeWidth={1.8} d="M12.5 6.5h3" />
      <path {...S} strokeWidth={1.8} d="M4.5 20v-7a2 2 0 0 1 4 0v7M15.5 20v-7a2 2 0 0 1 4 0v7M8.5 15.5h7" />
    </>
  ),
  exit: <path {...S} strokeWidth={1.8} d="M13 4.5H6v15h7M10.5 12H20m0 0-3.5-3.5M20 12l-3.5 3.5" />,

  /* ── platforms ── */
  platform: (
    <>
      <rect {...S} strokeWidth={1.8} x="6" y="3.5" width="12" height="13.5" rx="2.5" />
      <path {...S} strokeWidth={1.8} d="M6 11h12M8.5 20.5l1.5-3.5M15.5 20.5 14 17" />
      <circle {...F} cx="9.3" cy="14" r="1" />
      <circle {...F} cx="14.7" cy="14" r="1" />
    </>
  ),
  'wheelchair-door': (
    <>
      <g transform="translate(-1.5 4.2) scale(0.76)">
        <circle {...F} cx="10.5" cy="4.5" r="2.1" />
        <path {...S} strokeWidth={2.2} d="M10.5 8v6h5l2.5 4.5" />
        <path {...S} strokeWidth={2.2} d="M8.3 11.2A5 5 0 1 0 14.5 18" />
        <path {...S} strokeWidth={2.2} d="M11 10.5h4" />
      </g>
      <path {...S} strokeWidth={1.8} d="M10 6.5h6.5m-2.5-2.5 2.5 2.5-2.5 2.5" />
      <path {...S} strokeWidth={1.8} d="M19.5 4v16" />
    </>
  ),

  /* ── facilities ── */
  info: (
    <>
      <circle {...F} cx="12" cy="6" r="1.9" />
      <path {...S} strokeWidth={2.4} d="M12 10.5v8.5" />
      <path {...S} strokeWidth={1.8} d="M9.5 10.5H12M9.5 19.5h5" />
    </>
  ),
  tickets: (
    <>
      <path {...S} strokeWidth={1.8} d="M3.5 7.5h17v3a1.5 1.5 0 0 0 0 3v3h-17v-3a1.5 1.5 0 0 0 0-3z" />
      <path {...S} strokeWidth={1.8} strokeDasharray="1.5 2.5" d="M14.5 8v8" />
    </>
  ),
  food: (
    <>
      <path {...S} d="M7.5 3.5v6a2 2 0 0 0 4 0v-6M9.5 3.5V20.5" />
      <path {...S} d="M16.5 20.5v-17c-2 1.5-3 4-3 7.5h3" />
    </>
  ),
  shop: (
    <>
      <path {...S} strokeWidth={1.8} d="M5.5 8h13l-.8 11.5H6.3z" />
      <path {...S} strokeWidth={1.8} d="M9 11V7a3 3 0 0 1 6 0v4" />
    </>
  ),
};

export const REFERENCE_WAY_MARK: Record<WayName, ReactNode> = {
  straight: <path {...S} d="M12 20V5m-5.5 5.5L12 5l5.5 5.5" />,
  left: <path {...S} d="M15.5 20V9.5a1 1 0 0 0-1-1H5.5m4-4L5.5 8.5l4 4" />,
  right: <path {...S} d="M8.5 20V9.5a1 1 0 0 1 1-1h9m-4-4 4 4-4 4" />,
  back: <path {...S} d="M16.5 20V9.5a4.5 4.5 0 0 0-9 0V19m-3.5-3.5L7.5 19l3.5-3.5" />,
  origin: (
    <>
      <circle {...S} cx="12" cy="12" r="7.5" />
      <circle {...F} cx="12" cy="12" r="3" />
    </>
  ),
  arrive: (
    <>
      <path {...S} strokeWidth={1.8} d="M12 20.5s6.5-5.7 6.5-10.5a6.5 6.5 0 1 0-13 0c0 4.8 6.5 10.5 6.5 10.5z" />
      <circle {...F} cx="12" cy="10" r="2.2" />
    </>
  ),
};
