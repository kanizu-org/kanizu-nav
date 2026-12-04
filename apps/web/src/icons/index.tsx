import type { ReactNode, SVGProps } from 'react';
import {
  Accessibility,
  ArrowUp,
  CircleDot,
  Coffee,
  CornerUpLeft,
  CornerUpRight,
  DoorOpen,
  Flag,
  Info,
  ShoppingBag,
  Star,
  TrainFront,
  Undo2,
} from 'lucide-react';
import type { RouteStep } from '../domain/guidance.ts';
import type { CategoryId } from '../domain/types.ts';

/**
 * Station pictograms drawn for this app (24-unit grid, solid figures in the
 * spirit of public-signage symbols). Everything else comes from Lucide.
 */
type IconProps = Omit<SVGProps<SVGSVGElement>, 'ref'> & { size?: number };

function Svg({ size = 20, children, ...rest }: IconProps & { children: ReactNode }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true" focusable="false" {...rest}>
      {children}
    </svg>
  );
}

export function RestroomIcon(p: IconProps) {
  return (
    <Svg {...p}>
      <g fill="currentColor">
        <circle cx="6.8" cy="4.6" r="2.1" />
        <path d="M4 8.6h5.6c.4 0 .7.3.7.7v6H9V21H4.6v-5.7H3.3v-6c0-.4.3-.7.7-.7Z" />
        <circle cx="17.2" cy="4.6" r="2.1" />
        <path d="M15.5 8.6h3.4c.3 0 .6.2.7.5l2.1 6.9h-2.2V21h-4.6v-5h-2.2l2.1-6.9c.1-.3.4-.5.7-.5Z" />
      </g>
      <path d="M12 3v18" stroke="currentColor" strokeWidth="1.2" strokeLinecap="round" opacity=".55" />
    </Svg>
  );
}

export function LockerIcon(p: IconProps) {
  return (
    <Svg {...p}>
      <rect x="4" y="3" width="16" height="18" rx="2.2" stroke="currentColor" strokeWidth="2" />
      <path d="M12 3v18M4 12h16" stroke="currentColor" strokeWidth="1.8" />
      <circle cx="9.4" cy="7.6" r="1.1" fill="currentColor" />
      <circle cx="17.4" cy="7.6" r="1.1" fill="currentColor" />
      <circle cx="9.4" cy="16.6" r="1.1" fill="currentColor" />
      <circle cx="17.4" cy="16.6" r="1.1" fill="currentColor" />
    </Svg>
  );
}

export function ElevatorIcon(p: IconProps) {
  return (
    <Svg {...p}>
      <rect x="4" y="3" width="16" height="18" rx="2.6" stroke="currentColor" strokeWidth="2" />
      <path d="M12 6.2 15.4 10.6H8.6L12 6.2ZM12 17.8 8.6 13.4h6.8L12 17.8Z" fill="currentColor" />
    </Svg>
  );
}

export function EscalatorIcon(p: IconProps) {
  return (
    <Svg {...p}>
      <path d="M3 18.5h4.6l8.6-10.4H21" stroke="currentColor" strokeWidth="3" strokeLinecap="round" strokeLinejoin="round" />
      <circle cx="8.6" cy="5" r="2" fill="currentColor" />
      <path d="M6.6 8.4h3.2c.5 0 .9.4.9.9v2.5l-4.4 5.3-.6-7.8c0-.5.4-.9.9-.9Z" fill="currentColor" />
    </Svg>
  );
}

export function StairsIcon(p: IconProps) {
  return (
    <Svg {...p}>
      <path d="M3 20h4.6v-4.6h4.5v-4.5h4.5V6.4H21" stroke="currentColor" strokeWidth="2.6" strokeLinecap="round" strokeLinejoin="round" />
    </Svg>
  );
}

export function GateIcon(p: IconProps) {
  return (
    <Svg {...p}>
      <path d="M3.5 21V9.2a2.4 2.4 0 0 1 4.8 0V21Z M15.7 21V9.2a2.4 2.4 0 0 1 4.8 0V21Z" fill="currentColor" />
      <path d="M8.3 13.4 11.6 12M15.7 13.4 12.4 12" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
    </Svg>
  );
}

export const CAT_COLOR: Record<CategoryId, string> = {
  restroom: 'var(--sn-color-cat-restroom)',
  locker: 'var(--sn-color-cat-locker)',
  elevator: 'var(--sn-color-cat-elevator)',
  gate: 'var(--sn-color-cat-gate)',
  food: 'var(--sn-color-cat-food)',
  shop: 'var(--sn-color-cat-shop)',
  platform: 'var(--sn-color-cat-platform)',
  exit: 'var(--sn-color-cat-exit)',
  info: 'var(--sn-color-cat-info)',
};

/** Exit yellow carries an ink glyph, as on wayfinding signs; every other fill carries white. */
export const catInk = (c: CategoryId) => (c === 'exit' ? 'var(--sn-color-ink)' : '#fff');

export function CategoryIcon({ category, size = 18 }: { category: CategoryId | 'saved'; size?: number }) {
  switch (category) {
    case 'restroom':
      return <RestroomIcon size={size} />;
    case 'locker':
      return <LockerIcon size={size} />;
    case 'elevator':
      return <ElevatorIcon size={size} />;
    case 'gate':
      return <GateIcon size={size} />;
    case 'food':
      return <Coffee size={size} strokeWidth={2.2} aria-hidden />;
    case 'shop':
      return <ShoppingBag size={size} strokeWidth={2.2} aria-hidden />;
    case 'platform':
      return <TrainFront size={size} strokeWidth={2.2} aria-hidden />;
    case 'exit':
      return <DoorOpen size={size} strokeWidth={2.2} aria-hidden />;
    case 'info':
      return <Info size={size} strokeWidth={2.4} aria-hidden />;
    case 'saved':
      return <Star size={size} strokeWidth={2.2} fill="currentColor" aria-hidden />;
  }
}

export function StepIcon({ step, size = 22 }: { step: Pick<RouteStep, 'kind' | 'turn'>; size?: number }) {
  switch (step.kind) {
    case 'start':
      return <CircleDot size={size} strokeWidth={2.4} aria-hidden />;
    case 'gate':
      return <GateIcon size={size} />;
    case 'stairs':
      return <StairsIcon size={size} />;
    case 'escalator':
      return <EscalatorIcon size={size} />;
    case 'elevator':
      return <ElevatorIcon size={size} />;
    case 'ramp':
      return <Accessibility size={size} strokeWidth={2.2} aria-hidden />;
    case 'arrive':
      return <Flag size={size} strokeWidth={2.4} aria-hidden />;
    case 'walk':
      if (step.turn === 'left') return <CornerUpLeft size={size} strokeWidth={2.6} aria-hidden />;
      if (step.turn === 'right') return <CornerUpRight size={size} strokeWidth={2.6} aria-hidden />;
      if (step.turn === 'back') return <Undo2 size={size} strokeWidth={2.6} aria-hidden />;
      return <ArrowUp size={size} strokeWidth={2.6} aria-hidden />;
  }
}
