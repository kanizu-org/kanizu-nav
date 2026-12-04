import type { ButtonHTMLAttributes, ReactNode } from 'react';
import { Icon, type IconName } from '../../icons/Icon.tsx';
import { cn } from '../../lib/cn.ts';

type Native = ButtonHTMLAttributes<HTMLButtonElement>;

const ICON_PX = { l: 24, m: 20, s: 16 } as const;

/** The design system's pill button: Primary / Secondary / Tertiary / Danger × L 48 / M 40 / S 32. */
export function Button({
  variant = 'primary',
  size = 'm',
  icon,
  iconRight,
  children,
  className,
  ...rest
}: Native & { variant?: 'primary' | 'secondary' | 'tertiary' | 'danger'; size?: 'l' | 'm' | 's'; icon?: IconName; iconRight?: IconName }) {
  return (
    <button type="button" {...rest} className={cn('btn', `btn--${variant}`, `btn--${size}`, className)}>
      {icon && <Icon name={icon} size={ICON_PX[size]} />}
      <span className="btn__label">{children}</span>
      {iconRight && <Icon name={iconRight} size={ICON_PX[size]} />}
    </button>
  );
}

/** A bare 24 px icon with a 4 px hit pad (header and sheet actions). */
export function IconButton({ icon, label, size = 24, className, ...rest }: Native & { icon: IconName; label: string; size?: number }) {
  return (
    <button type="button" aria-label={label} title={label} {...rest} className={cn('iconbtn', className)}>
      <Icon name={icon} size={size} />
    </button>
  );
}

/** Round grey action (My Spot, share) — 40 px in a detail, 32 px in a list. */
export function CircleButton({
  icon,
  label,
  size = 40,
  tone,
  className,
  children,
  ...rest
}: Native & { icon?: IconName; label: string; size?: 32 | 40; tone?: 'myspot' }) {
  return (
    <button type="button" aria-label={label} title={label} {...rest} data-tone={tone} className={cn('circle', `circle--${size}`, className)}>
      {icon && <Icon name={icon} size={size === 40 ? 24 : 20} />}
      {children}
    </button>
  );
}

/** Filter / option chip: 32 px, 4 px corners; "on" turns brand-tinted and bold. */
export function Chip({ on, icon, check, children, className, ...rest }: Native & { on?: boolean; icon?: IconName; check?: boolean }) {
  return (
    <button type="button" aria-pressed={on} {...rest} data-on={on} className={cn('chip', className)}>
      {icon && <Icon name={icon} size={16} />}
      {on && check && <Icon name="check" size={16} />}
      <span className="chip__label">{children}</span>
    </button>
  );
}

export function Label({ variant = 'primary', children, className }: { variant?: 'primary' | 'secondary' | 'brand' | 'danger' | 'solid'; children: ReactNode; className?: string }) {
  return <span className={cn('label', `label--${variant}`, className)}>{children}</span>;
}

export function Toggle({ checked, onChange, label, disabled }: { checked: boolean; onChange(v: boolean): void; label: string; disabled?: boolean }) {
  return (
    <button type="button" role="switch" aria-checked={checked} aria-label={label} disabled={disabled} className="toggle" data-on={checked} onClick={() => onChange(!checked)}>
      <span className="toggle__knob" />
    </button>
  );
}

/** Text with one stretch of it emphasised (a search match). */
export function Highlight({ text, range }: { text: string; range: [number, number] | null }) {
  if (!range) return <>{text}</>;
  return (
    <>
      {text.slice(0, range[0])}
      <b className="hl">{text.slice(range[0], range[1])}</b>
      {text.slice(range[1])}
    </>
  );
}
