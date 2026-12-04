import { Switch as BaseSwitch } from '@base-ui/react/switch';
import { cn } from '../../lib/cn.ts';

export function Switch({
  checked,
  onChange,
  label,
  tone = 'danger',
}: {
  checked: boolean;
  onChange(v: boolean): void;
  label: string;
  /** What "on" means: `danger` for "out of service", `ok` for ordinary settings. */
  tone?: 'danger' | 'ok';
}) {
  return (
    <BaseSwitch.Root checked={checked} onCheckedChange={(v) => onChange(v)} aria-label={label} className={cn('sn-switch sn-hit', tone === 'ok' && 'sn-switch--ok')}>
      <BaseSwitch.Thumb className="sn-switch__thumb" />
    </BaseSwitch.Root>
  );
}
