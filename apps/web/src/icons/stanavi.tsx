import type { CSSProperties } from 'react';

/**
 * Canonical Sta.Navi POI & floor-access pictograms bundled from `assets/icons/stanavi/`.
 * Loaded as asset URLs (`<img>`) so SVG `<filter>` / `<mask>` IDs never collide across pins.
 */
const svgModules = import.meta.glob<string>('../../../../assets/icons/stanavi/**/*.svg', {
  query: '?url',
  import: 'default',
  eager: true,
});

const URL_BY_STEM = new Map<string, string>();
for (const [path, url] of Object.entries(svgModules)) {
  const file = path.split('/').pop() ?? '';
  const stem = file
    .replace(/\.svg$/i, '')
    .replace(/^poi_default_/, '')
    .replace(/^map_floor_access_/, '');
  if (stem) URL_BY_STEM.set(stem, url);
}

function stemForCategory(category?: string | null): string {
  switch (category?.toLowerCase()) {
    case 'restroom':
    case 'toilet':
      return 'toilet';
    case 'locker':
    case 'coinlocker':
      return 'locker';
    case 'ticket_office':
    case 'reserved_seat':
    case 'ticketing':
      return 'ticket';
    case 'atm':
      return 'atm';
    case 'souvenir_bento':
    case 'convenience':
    case 'cafe':
    case 'takeout':
    case 'shop':
    case 'retail':
    case 'food':
    case 'restaurant':
      return 'shop';
    case 'elevator':
      return 'elevator';
    case 'escalator':
      return 'escalator';
    case 'stairs':
    case 'stair':
      return 'stair';
    case 'gate':
    case 'faregate':
    case 'exit':
    case 'entrance':
    case 'platform':
      return 'gate';
    case 'info':
    case 'information':
      return 'information';
    case 'firstaid':
    case 'first_aid':
    case 'clinic':
      return 'clinic';
    default:
      return 'other';
  }
}

export function resolveStaNaviIconUrl(iconId?: string | null, category?: string | null): string {
  if (iconId) {
    const trimmed = iconId
      .trim()
      .replace(/^poi_default_/, '')
      .replace(/^map_floor_access_/, '')
      .replace(/^stanavi_/, '');
    const hit = URL_BY_STEM.get(trimmed);
    if (hit) return hit;
  }
  return URL_BY_STEM.get(stemForCategory(category)) ?? URL_BY_STEM.get('other') ?? '';
}

export function StaNaviIcon({
  iconId,
  category,
  size = 24,
  className,
  style,
}: {
  iconId?: string | null;
  category?: string | null;
  size?: number;
  className?: string;
  style?: CSSProperties;
}) {
  const src = resolveStaNaviIconUrl(iconId, category);
  if (!src) return null;
  return (
    <img
      src={src}
      width={size}
      height={size}
      alt=""
      aria-hidden="true"
      draggable={false}
      className={className}
      style={{ width: size, height: size, flexShrink: 0, display: 'block', ...style }}
    />
  );
}
