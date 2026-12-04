import type { HTMLAttributes } from 'react';
import type { CrowdLevel } from '../../domain/types.ts';
import { cn } from '../../lib/cn.ts';

export type PillTone = 'neutral' | 'paid' | 'unpaid' | 'ok' | 'warn' | 'danger' | 'route' | 'stepfree' | 'ic' | 'ghost';

export function Pill({ tone = 'neutral', className, ...rest }: HTMLAttributes<HTMLSpanElement> & { tone?: PillTone }) {
  return <span className={cn('sn-pill', tone !== 'neutral' && `sn-pill--${tone}`, className)} {...rest} />;
}

/** The floor a thing is on — always the same dark tag, so it can be found at a glance. */
export function FloorTag({ children, className }: { children: string; className?: string }) {
  return <span className={cn('sn-floor-tag', className)}>{children}</span>;
}

/* One standing figure on a 9 × 14 grid: head and shoulders, drawn solid like the pictograms. */
const FIGURE = 'M4.5 0a2.3 2.3 0 1 1 0 4.6a2.3 2.3 0 0 1 0-4.6ZM2.6 5.7h3.8a2.2 2.2 0 0 1 2.2 2.2V14H.4V7.9a2.2 2.2 0 0 1 2.2-2.2Z';

/**
 * Crowding in three states. The figures fill up as it gets busier and the words always
 * say which state it is — the meaning never rests on the picture or on colour alone.
 */
export function CrowdIndicator({ level, label, className }: { level: CrowdLevel; label: string; className?: string }) {
  return (
    <span className={cn('sn-crowd', className)} data-level={level}>
      <svg width="31" height="14" viewBox="0 0 31 14" fill="currentColor" aria-hidden="true" focusable="false">
        {[0, 1, 2].map((i) => (
          <path key={i} d={FIGURE} transform={`translate(${i * 11} 0)`} opacity={level >= i ? 1 : 0.24} />
        ))}
      </svg>
      {label}
    </span>
  );
}
