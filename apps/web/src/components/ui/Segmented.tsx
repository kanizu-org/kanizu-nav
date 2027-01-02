import { Toggle } from '@base-ui/react/toggle';
import { ToggleGroup } from '@base-ui/react/toggle-group';
import { motion, MotionConfig } from 'motion/react';
import { useId, type ReactNode } from 'react';

const SEG_SPRING = { type: 'spring' as const, stiffness: 520, damping: 36, mass: 0.7 };

export interface SegmentedItem<V extends string> {
  value: V;
  label: ReactNode;
  /** Second line — e.g. the travel time for a route profile. */
  detail?: ReactNode;
  tone?: string;
  none?: boolean;
  ariaLabel?: string;
}

/** Single-choice segmented control on Base UI's ToggleGroup with a Motion `layoutId` spring indicator. */
export function Segmented<V extends string>({
  value,
  onChange,
  items,
  label,
  layoutId,
}: {
  value: V;
  onChange(v: V): void;
  items: SegmentedItem<V>[];
  label: string;
  layoutId?: string;
}) {
  const autoId = useId();
  const pillId = layoutId ?? `seg-${autoId}`;
  return (
    <ToggleGroup
      className="sn-seg"
      aria-label={label}
      value={[value]}
      // A segmented control always has exactly one choice: ignore "un-press".
      onValueChange={(next) => next[0] && onChange(next[0])}
    >
      {items.map((it) => {
        const active = it.value === value;
        return (
          <Toggle key={it.value} value={it.value} className="sn-seg__item" data-tone={it.tone} data-none={it.none} aria-label={it.ariaLabel}>
            {active && (
              <MotionConfig reducedMotion="user">
                <motion.span layoutId={pillId} className="sn-seg__thumb" transition={SEG_SPRING} aria-hidden="true" />
              </MotionConfig>
            )}
            <span className="sn-seg__label">{it.label}</span>
            {it.detail != null && <span className="sn-seg__value sn-sign">{it.detail}</span>}
          </Toggle>
        );
      })}
    </ToggleGroup>
  );
}
