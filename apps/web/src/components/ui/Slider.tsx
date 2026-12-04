import { Slider as BaseSlider } from '@base-ui/react/slider';

export function Slider({
  value,
  onChange,
  min,
  max,
  step,
  label,
  format,
}: {
  value: number;
  onChange(v: number): void;
  min: number;
  max: number;
  step: number;
  label: string;
  format?(v: number): string;
}) {
  return (
    <BaseSlider.Root value={value} min={min} max={max} step={step} onValueChange={(v) => onChange(v as number)} aria-label={label}>
      <BaseSlider.Control className="sn-slider">
        <BaseSlider.Track className="sn-slider__track">
          <BaseSlider.Indicator className="sn-slider__indicator" />
          <BaseSlider.Thumb className="sn-slider__thumb" aria-label={label} getAriaValueText={format ? (_f, v) => format(v) : undefined} />
        </BaseSlider.Track>
      </BaseSlider.Control>
    </BaseSlider.Root>
  );
}
