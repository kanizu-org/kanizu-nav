import type { ButtonHTMLAttributes, Ref } from 'react';
import { cn } from '../../lib/cn.ts';

export interface IconButtonProps extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'aria-label'> {
  /** Icon-only controls always carry an accessible name. */
  label: string;
  /** `float` sits over the map and carries the shared floating material. */
  variant?: 'plain' | 'soft' | 'float';
  ref?: Ref<HTMLButtonElement>;
}

export function IconButton({ label, variant = 'plain', className, type = 'button', ...rest }: IconButtonProps) {
  return (
    <button
      type={type}
      aria-label={label}
      title={label}
      className={cn('sn-icon-btn', variant === 'soft' && 'sn-icon-btn--soft', variant === 'float' && 'sn-icon-btn--float sn-material', className)}
      {...rest}
    />
  );
}
