import type { CSSProperties, ReactNode } from 'react';
import { cn } from '../../lib/cn.ts';
import { PICTO, WAY_MARK, type PictoName, type WayName } from './glyphs.ts';

interface GlyphProps {
  size?: number;
  className?: string;
  style?: CSSProperties;
}

function Glyph({ d, size = 20, className, style }: GlyphProps & { d: string }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true" focusable="false" className={className} style={style}>
      <path d={d} />
    </svg>
  );
}

/** One pictogram from the set, in the current text colour. */
export function Picto({ name, ...rest }: GlyphProps & { name: PictoName }) {
  return <Glyph d={PICTO[name]} {...rest} />;
}

/** A way-finding arrow or route end mark. */
export function WayMark({ name, ...rest }: GlyphProps & { name: WayName }) {
  return <Glyph d={WAY_MARK[name]} {...rest} />;
}

/**
 * How a pictogram is boxed. Colour is reserved for meaning:
 *   ink       standard facility — ink square, paper glyph
 *   exit      way out — signage yellow, ink glyph
 *   stepfree  barrier-free — green, paper glyph
 *   line      a platform, in its line colour (pass `color`)
 *   route     the journey itself
 *   danger    out of service
 */
export type TileTone = 'ink' | 'exit' | 'stepfree' | 'line' | 'route' | 'danger' | 'dest';

/**
 * filled    changes floor, or is a primary facility
 * outlined  stays on this floor
 * soft      quiet list furniture: neutral ground, ink glyph
 */
export type TileVariant = 'filled' | 'outlined' | 'soft';

/** The rounded-square container every boxed pictogram shares: corner radius is 4 units of the 24-unit grid. */
export function PictoTile({
  size = 36,
  tone = 'ink',
  variant = 'filled',
  color,
  className,
  children,
}: {
  size?: number;
  tone?: TileTone;
  variant?: TileVariant;
  /** Line colour for `tone="line"`. */
  color?: string;
  className?: string;
  children: ReactNode;
}) {
  return (
    <span
      className={cn('sn-tile', className)}
      data-tone={tone}
      data-variant={variant}
      style={{ width: size, height: size, borderRadius: size / 6, ...(color ? ({ '--sn-tile': color } as CSSProperties) : null) }}
      aria-hidden="true"
    >
      {children}
    </span>
  );
}
