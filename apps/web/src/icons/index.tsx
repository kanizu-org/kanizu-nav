import type { CSSProperties } from 'react';
import type { RouteStep } from '../domain/guidance.ts';
import type { CategoryId, Line, Poi } from '../domain/types.ts';
import { Picto, PictoTile, WayMark, type PictoName, type TileTone, type TileVariant, type WayName } from './picto/index.ts';

/**
 * Where a pictogram is chosen and how it is boxed.
 *
 * Facilities, route steps and map markers all draw from the app's own pictogram set
 * (`./picto`). Lucide is used only for interface chrome — close, search, chevrons, share.
 *
 * Colour carries meaning and nothing else:
 *   exit yellow + ink   the way out
 *   step-free green     barrier-free facilities and connectors
 *   a line colour       a platform, behind its track number
 *   ink                 everything else
 */

const CATEGORY_PICTO: Record<CategoryId, PictoName> = {
  restroom: 'toilet',
  locker: 'locker',
  elevator: 'elevator',
  gate: 'gate',
  food: 'food',
  shop: 'shop',
  platform: 'platform',
  exit: 'exit',
  info: 'info',
};

/** The order categories are offered in, everywhere they are listed. */
export const CATEGORY_ORDER: CategoryId[] = ['restroom', 'locker', 'elevator', 'gate', 'food', 'platform', 'exit', 'shop', 'info'];

export function CategoryIcon({ category, size = 18 }: { category: CategoryId; size?: number }) {
  return <Picto name={CATEGORY_PICTO[category]} size={size} />;
}

/** The most specific pictogram for one place. */
export function poiPicto(poi: Poi): PictoName {
  if (poi.category === 'restroom' && poi.restroom?.accessible && poi.restroom.ostomate) return 'toilet-accessible';
  if (poi.category === 'locker' && poi.counter) return 'luggage-counter';
  if (poi.category === 'gate' && poi.icOnly) return 'gate-ic';
  if (poi.category === 'info' && /ticket/i.test(poi.name.en)) return 'tickets';
  return CATEGORY_PICTO[poi.category];
}

export const trackNumber = (poi: Poi) => {
  if (poi.category !== 'platform') return null;
  const jaNorm = poi.name.ja.replace(/[０-９]/g, (c) => String.fromCharCode(c.charCodeAt(0) - 0xfee0));
  return /(\d+)番線/.exec(jaNorm)?.[1] ?? /(?:Track|Platform)\s*(\d+)/i.exec(poi.name.en)?.[1] ?? null;
};

/** Places people walk *to* for a service read as solid tiles; places they browse stay light. */
const SECONDARY: ReadonlySet<CategoryId> = new Set(['food', 'shop']);

export interface PoiTileStyle {
  tone: TileTone;
  variant: TileVariant;
  color?: string;
}

/**
 * `surface` picks the resting state: on the map a tile must hold against any floor tint,
 * in a list it is quiet furniture next to the name.
 */
export function poiTileStyle(poi: Poi, opts: { line?: Line | null; blocked?: boolean; surface: 'map' | 'list' }): PoiTileStyle {
  if (opts.blocked) return { tone: 'danger', variant: 'filled' };
  if (poi.category === 'platform') return { tone: 'line', variant: 'filled', color: opts.line?.color };
  if (poi.category === 'exit') return { tone: 'exit', variant: 'filled' };
  if (poi.category === 'elevator' || (poi.category === 'restroom' && poi.restroom?.accessible && poi.restroom.ostomate)) return { tone: 'stepfree', variant: 'filled' };
  if (opts.surface === 'list') return { tone: 'ink', variant: 'soft' };
  return { tone: 'ink', variant: SECONDARY.has(poi.category) ? 'outlined' : 'filled' };
}

/** A place, as its boxed pictogram — or its track number on the line colour. */
export function PoiTile({ poi, line, blocked, surface, size = 36, className }: { poi: Poi; line?: Line | null; blocked?: boolean; surface: 'map' | 'list'; size?: number; className?: string }) {
  const style = poiTileStyle(poi, { line, blocked, surface });
  const track = trackNumber(poi);
  return (
    <PictoTile size={size} tone={style.tone} variant={style.variant} color={style.color} className={className}>
      {track ? <span style={{ fontSize: size * (track.length > 1 ? 0.44 : 0.52) }}>{track}</span> : <Picto name={poiPicto(poi)} size={Math.round(size * 0.64)} />}
    </PictoTile>
  );
}

/* ───────────────────────────── route steps ───────────────────────────── */

type StepLike = Pick<RouteStep, 'kind' | 'turn' | 'direction' | 'toLevelId' | 'icOnly'>;

const TURN_MARK: Record<NonNullable<RouteStep['turn']>, WayName> = { straight: 'straight', left: 'left', right: 'right', back: 'back' };

/** The bare glyph for a step, in the current text colour. */
export function StepIcon({ step, size = 22, style }: { step: StepLike; size?: number; style?: CSSProperties }) {
  switch (step.kind) {
    case 'start':
      return <WayMark name="origin" size={size} style={style} />;
    case 'arrive':
      return <WayMark name="arrive" size={size} style={style} />;
    case 'walk':
      return <WayMark name={TURN_MARK[step.turn ?? 'straight']} size={size} style={style} />;
    case 'gate':
      return <Picto name={step.icOnly ? 'gate-ic' : 'gate'} size={size} style={style} />;
    case 'stairs':
      return <Picto name="stairs" size={size} style={style} />;
    case 'escalator':
      return <Picto name={step.direction === 'down' ? 'escalator-down' : 'escalator-up'} size={size} style={style} />;
    case 'elevator':
      return <Picto name="elevator" size={size} style={style} />;
    case 'ramp':
      return <Picto name="ramp" size={size} style={style} />;
    case 'moving_walkway':
      return <Picto name="moving-walk" size={size} style={style} />;
  }
}

/**
 * The container says whether the step changes floor: filled when it does, outlined when
 * the traveller stays on the same level. Green marks the barrier-free connectors.
 */
export function stepTileStyle(step: StepLike): { tone: TileTone; variant: TileVariant } {
  if (step.kind === 'arrive') return { tone: 'dest', variant: 'filled' };
  if (step.kind === 'start') return { tone: 'route', variant: 'outlined' };
  const tone: TileTone = step.kind === 'elevator' || step.kind === 'ramp' ? 'stepfree' : 'ink';
  return { tone, variant: step.toLevelId ? 'filled' : 'outlined' };
}

export function StepTile({ step, size = 40, className }: { step: StepLike; size?: number; className?: string }) {
  const { tone, variant } = stepTileStyle(step);
  return (
    <PictoTile size={size} tone={tone} variant={variant} className={className}>
      <StepIcon step={step} size={Math.round(size * 0.62)} />
    </PictoTile>
  );
}

export { Picto, PictoTile, WayMark, type PictoName, type TileTone, type TileVariant };
