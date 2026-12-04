import type { ButtonHTMLAttributes, ReactNode } from 'react';
import { cn } from '../../lib/cn.ts';

export interface ChipProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  active?: boolean;
  /** `flat` chips sit on a sheet; the default floats over the map. */
  flat?: boolean;
  icon?: ReactNode;
  /** Fill for the leading icon dot (a category colour). */
  dotColor?: string;
  dotInk?: string;
}

export function Chip({ active = false, flat, icon, dotColor, dotInk, className, children, type = 'button', ...rest }: ChipProps) {
  return (
    <button type={type} aria-pressed={active} data-active={active} className={cn('sn-chip', flat && 'sn-chip--flat', className)} {...rest}>
      {icon &&
        (dotColor ? (
          <span className="sn-chip__dot" style={{ background: dotColor, color: dotInk }}>
            {icon}
          </span>
        ) : (
          icon
        ))}
      {children}
    </button>
  );
}
