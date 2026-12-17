import type { CSSProperties } from 'react';

/**
 * Sta.Navi pictograms bundled from `assets/icons/stanavi/`.
 * Loaded as asset URLs (`<img>`) so SVG `<filter>` / `<mask>` IDs never collide across pins.
 */
const svgModules = import.meta.glob<string>('../../../../assets/icons/stanavi/**/*.svg', {
  query: '?url',
  import: 'default',
  eager: true,
});

function iconStem(raw: string): string {
  return raw.trim().toLowerCase()
    .replace(/^.*\//, '')
    .replace(/\.svg$/, '')
    .replace(/^marker_/, '')
    .replace(/^(poi_default|map_facility|map_floor_access|stanavi)_/, '');
}

const URL_BY_STEM = new Map<string, string>();
for (const [path, url] of Object.entries(svgModules)) {
  const stem = iconStem(path);
  // Facility squares take precedence over POI pins regardless of glob order.
  if (path.includes('/facility/') || !URL_BY_STEM.has(stem)) URL_BY_STEM.set(stem, url);
}

function stemForCategory(category: string): string {
  switch (category) {
    case 'restroom':
      return 'toilet';
    case 'coinlocker':
      return 'locker';
    case 'ticket_office':
    case 'reserved_seat':
    case 'ticketing':
      return 'ticket';
    case 'souvenir_bento':
    case 'convenience':
    case 'cafe':
    case 'takeout':
    case 'retail':
    case 'food':
    case 'restaurant':
      return 'shop';
    case 'stairs':
      return 'stair';
    case 'faregate':
    case 'exit':
    case 'entrance':
    case 'platform':
      return 'gate';
    case 'info':
      return 'information';
    case 'firstaid':
    case 'first_aid':
      return 'clinic';
    default:
      return category;
  }
}

export function resolveStaNaviIconUrl(iconId?: string | null, category?: string | null): string {
  return URL_BY_STEM.get(iconStem(iconId ?? ''))
    ?? URL_BY_STEM.get(stemForCategory(iconStem(category ?? '')))
    ?? URL_BY_STEM.get('other') ?? '';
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
