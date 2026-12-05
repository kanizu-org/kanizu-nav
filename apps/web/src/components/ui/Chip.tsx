import type { ButtonHTMLAttributes, ReactNode } from 'react';
import { cn } from '../../lib/cn.ts';

export interface ChipProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  active?: boolean;
  icon?: ReactNode;
}

/** A flat choice on a sheet or sidebar: a soft fill, no stroke, no shadow. */
export function Chip({ active = false, icon, className, children, type = 'button', ...rest }: ChipProps) {
  return (
    <button type={type} aria-pressed={active} data-active={active} className={cn('sn-chip', className)} {...rest}>
      {icon}
      {children}
    </button>
  );
}
