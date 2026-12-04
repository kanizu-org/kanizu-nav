import type { HTMLAttributes } from 'react';
import { cn } from '../../lib/cn.ts';
import type { CrowdLevel } from '../../domain/types.ts';

export type PillTone = 'neutral' | 'paid' | 'unpaid' | 'ok' | 'warn' | 'danger' | 'route' | 'stepfree' | 'ic' | 'ghost';

export function Pill({ tone = 'neutral', className, ...rest }: HTMLAttributes<HTMLSpanElement> & { tone?: PillTone }) {
  return <span className={cn('sn-pill', tone !== 'neutral' && `sn-pill--${tone}`, className)} {...rest} />;
}

/** The floor a thing is on — always the same dark tag, so it can be found at a glance. */
export function FloorTag({ children, className }: { children: string; className?: string }) {
  return <span className={cn('sn-floor-tag sn-num', className)}>{children}</span>;
}

/** Three bars; how many are filled says how busy. Always paired with a text label by the caller. */
export function CrowdMeter({ level }: { level: CrowdLevel }) {
  return (
    <span className="sn-crowd" aria-hidden="true">
      {[1, 2, 3].map((i) => (
        <i key={i} data-on={level >= i} />
      ))}
    </span>
  );
}

export const CROWD_TONE: Record<CrowdLevel, PillTone> = { 0: 'ok', 1: 'neutral', 2: 'warn', 3: 'danger' };
