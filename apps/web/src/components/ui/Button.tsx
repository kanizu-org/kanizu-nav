import { cva, type VariantProps } from 'class-variance-authority';
import type { ButtonHTMLAttributes } from 'react';
import { cn } from '../../lib/cn.ts';

const button = cva('sn-btn', {
  variants: {
    variant: {
      primary: 'sn-btn--primary',
      stepfree: 'sn-btn--stepfree',
      ink: 'sn-btn--ink',
      soft: 'sn-btn--soft',
      outline: 'sn-btn--outline',
      danger: 'sn-btn--danger',
    },
    size: { md: '', sm: 'sn-btn--sm' },
    block: { true: 'sn-btn--block', false: '' },
  },
  defaultVariants: { variant: 'primary', size: 'md', block: false },
});

export type ButtonProps = ButtonHTMLAttributes<HTMLButtonElement> & VariantProps<typeof button>;

export function Button({ className, variant, size, block, type = 'button', ...rest }: ButtonProps) {
  return <button type={type} className={cn(button({ variant, size, block }), className)} {...rest} />;
}
