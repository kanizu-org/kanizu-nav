'use client';

import { Fragment, useState, type ReactNode } from 'react';

import { shortHash } from '@/lib/format';
import type { Tone } from '@/lib/types';

import { useLocale } from './locale';

/** Icons appear only inside buttons, where they say what the button does. */
const ICONS = {
  check: 'M20 6 9 17l-5-5',
  copy: 'M9 9h11v11H9zM5 15H4V4h11v1',
  publish: 'M12 16V4M7 9l5-5 5 5M4 20h16',
} as const;

export function Icon({ name, size = 14 }: { name: keyof typeof ICONS; size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="square" aria-hidden="true">
      <path d={ICONS[name]} />
    </svg>
  );
}

export type { Tone };

/** An 8px indicator lamp. Always next to a text label: the colour is never the only signal. */
export function Lamp({ tone }: { tone: Tone }) {
  return <span className={`lamp lamp--${tone}`} aria-hidden="true" />;
}

export function Status({ tone, children, className = '' }: { tone: Tone; children: ReactNode; className?: string }) {
  return (
    <span className={`status ${className}`} data-tone={tone}>
      <Lamp tone={tone} />
      <span>{children}</span>
    </span>
  );
}

/** Reserved for the two states that must lead a screen: failover, and a broken audit chain. */
export function Pill({ tone, children }: { tone: 'warn' | 'danger'; children: ReactNode }) {
  return <strong className={`pill pill--${tone}`}>{children}</strong>;
}

const CJK = /([　-鿿＀-￯]+)/;

/**
 * A measurement — metres, ppm, degrees, a count, a time — in Barlow 600 with
 * tabular figures. Japanese units inside it stay in the text face.
 */
export function Fig({ children, className = '' }: { children: string | number; className?: string }) {
  const parts = String(children).split(CJK);
  return (
    <span className={`fig ${className}`}>
      {parts.map((part, index) =>
        index % 2 === 1 ? (
          <span key={index} className="fig__unit">
            {part}
          </span>
        ) : (
          <Fragment key={index}>{part}</Fragment>
        ),
      )}
    </span>
  );
}

/** A SHA-256 or other hex id, shortened, with the full value in the tooltip and one click away. */
export function Hash({ value, ext = '', head = 8, tail = 4, copy = true }: { value: string; ext?: string; head?: number; tail?: number; copy?: boolean }) {
  const { t } = useLocale();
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
        {ext}
      </code>
      {copy && (
        <button type="button" className="hash__copy" onClick={onCopy} aria-label={copied ? t('common.copied') : t('common.copy', { value: full })}>
          <Icon name={copied ? 'check' : 'copy'} size={12} />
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

/** Placeholder lines while a region loads. */
export function Loading({ rows = 3 }: { rows?: number }) {
  return (
    <div className="loading" aria-busy="true">
      {Array.from({ length: rows }, (_, row) => (
        <i key={row} style={{ width: `${88 - row * 16}%` }} />
      ))}
    </div>
  );
}

/** The page's keyboard shortcuts, stated once at the foot of the screen. */
export function KeyLegend({ items }: { items: readonly { keys: readonly string[]; label: string }[] }) {
  const { t } = useLocale();
  return (
    <footer className="keys" aria-label={t('keys.title')}>
      {items.map((item) => (
        <span key={item.label}>
          {item.keys.map((key) => (
            <kbd key={key}>{key}</kbd>
          ))}
          {item.label}
        </span>
      ))}
    </footer>
  );
}
