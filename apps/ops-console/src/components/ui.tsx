'use client';

import { useState, type ReactNode } from 'react';

import { shortHash } from '@/lib/format';

const ICONS = {
  check: 'M20 6 9 17l-5-5',
  x: 'M18 6 6 18M6 6l12 12',
  alert: 'M12 9v4M12 17h.01M10.3 3.9 1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0Z',
  shield: 'M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10ZM9 12l2 2 4-4',
  shieldOff: 'M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10ZM9.5 9.5l5 5M14.5 9.5l-5 5',
  copy: 'M9 9h11v11H9zM5 15H4V4h11v1',
  publish: 'M12 16V4M7 9l5-5 5 5M4 20h16',
  arrowRight: 'M5 12h14M13 6l6 6-6 6',
  chevronLeft: 'M15 18l-6-6 6-6',
  elevator: 'M5 3h14v18H5zM9 10l3-3 3 3M9 14l3 3 3-3',
  escalator: 'M3 19h5l8-11h5M17 14v5h4',
  stairs: 'M4 20h4v-4h4v-4h4V8h4',
  fare_gate: 'M5 4v16M19 4v16M5 12h5M14 12h5',
  clock: 'M12 7v5l3 2M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0Z',
  list: 'M8 6h13M8 12h13M8 18h13M3 6h.01M3 12h.01M3 18h.01',
  signal: 'M4 19v-3M9 19v-7M14 19V8M19 19V4',
  target: 'M12 2v4M12 18v4M2 12h4M18 12h4M12 16a4 4 0 1 0 0-8 4 4 0 0 0 0 8Z',
  flip: 'M7 20V4M7 4 3 8M7 4l4 4M17 4v16M17 20l-4-4M17 20l4-4',
  package: 'M21 8 12 3 3 8v8l9 5 9-5V8ZM3 8l9 5 9-5M12 13v8',
  chain: 'M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1',
  code: 'M8 5 3 12l5 7M16 5l5 7-5 7',
  user: 'M20 21a8 8 0 0 0-16 0M12 11a4 4 0 1 0 0-8 4 4 0 0 0 0 8Z',
  layers: 'M12 3 2 8l10 5 10-5-10-5ZM2 13l10 5 10-5M2 18l10 5 10-5',
  pin: 'M12 22s7-6.2 7-12a7 7 0 1 0-14 0c0 5.8 7 12 7 12ZM12 12.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5Z',
  refresh: 'M21 12a9 9 0 1 1-2.6-6.4M21 4v5h-5',
  logout: 'M9 21H5V3h4M16 17l5-5-5-5M21 12H9',
} as const;

export type IconName = keyof typeof ICONS;

export function Icon({ name, size = 16 }: { name: IconName; size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={2}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d={ICONS[name]} />
    </svg>
  );
}

export type Tone = 'ok' | 'warn' | 'danger' | 'info' | 'neutral';

export function Badge({ tone = 'neutral', solid = false, large = false, children }: { tone?: Tone; solid?: boolean; large?: boolean; children: ReactNode }) {
  const kind = tone === 'neutral' ? '' : solid ? ` badge--solid-${tone}` : ` badge--${tone}`;
  return <span className={`badge${kind}${large ? ' badge--lg' : ''}`}>{children}</span>;
}

export function Dot({ tone }: { tone: Tone }) {
  return <span className={`dot${tone === 'neutral' || tone === 'info' ? '' : ` dot--${tone}`}`} aria-hidden="true" />;
}

/** A SHA-256 (or other hex id) in monospace, shortened, with the full value one click away. */
export function Hash({ value, ext = '', head = 10, tail = 6, copy = true }: { value: string; ext?: string; head?: number; tail?: number; copy?: boolean }) {
  const [copied, setCopied] = useState(false);
  const full = `${value}${ext}`;
  const onCopy = () => {
    void navigator.clipboard?.writeText(full).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1200);
    });
  };
  return (
    <span className="hash" title={full}>
      <code>
        {shortHash(value, head, tail)}
        {ext && <span className="ext">{ext}</span>}
      </code>
      {copy && (
        <button type="button" className="hash__copy" onClick={onCopy} aria-label={copied ? 'Copied' : `Copy ${full}`}>
          <Icon name={copied ? 'check' : 'copy'} size={13} />
        </button>
      )}
    </span>
  );
}

export function Segmented<T extends string>({
  value,
  options,
  onChange,
  label,
  disabled,
}: {
  value: T;
  options: readonly { value: T; label: string }[];
  onChange: (value: T) => void;
  label: string;
  disabled?: boolean;
}) {
  return (
    <div className="segmented" role="group" aria-label={label}>
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          aria-pressed={option.value === value}
          disabled={disabled}
          onClick={() => option.value !== value && onChange(option.value)}
        >
          {option.label}
        </button>
      ))}
    </div>
  );
}

export function Skeleton({ height, width = '100%' }: { height: number; width?: number | string }) {
  return <div className="skeleton" style={{ height, width }} aria-hidden="true" />;
}

export function CardSkeleton({ rows = 3 }: { rows?: number }) {
  return (
    <div className="card__body stack" aria-busy="true">
      {Array.from({ length: rows }, (_, row) => (
        <Skeleton key={row} height={18} width={`${90 - row * 14}%`} />
      ))}
    </div>
  );
}
