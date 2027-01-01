import { formatStr, useT } from '../../i18n/index.ts';
import { useJourney } from '../../state/journey.ts';
import { useStationPair } from '../../state/world.ts';
import { knzRuntime } from '../../wasm/runtime.ts';

/** The strip projects the same displayed point as the map, never the traveller. */
export function LineStrip() {
  const { t, lang } = useT();
  const { from, to } = useStationPair();
  const train = useJourney((s) => s.trains.find((row) => row.highlight));
  const world = knzRuntime.world;
  const a = from && world?.info(from),
    b = to && world?.info(to);
  if (!a || !b) return null;
  const [x, y] = a.center_e7;
  const dx = b.center_e7[0] - x,
    dy = b.center_e7[1] - y;
  const u = train && ((train.lon_e7 - x) * dx + (train.lat_e7 - y) * dy) / (dx * dx + dy * dy);
  const next = formatStr('journeyNext', lang, { name: t(b.name) });
  return (
    <figure className="m-0">
      <svg className="w-full h-9" viewBox="0 0 300 36" aria-hidden="true">
        <path d="M16 18H284" stroke="currentColor" strokeWidth="5" />
        {[16, 284].map((cx) => (
          <circle key={cx} cx={cx} cy="18" r="8" fill="white" stroke="currentColor" strokeWidth="4" />
        ))}
        {u !== undefined && (
          <path
            transform={`translate(${16 + 268 * Math.max(0, Math.min(1, u))} 18)`}
            d="M-9 -11L12 0L-9 11Z"
            fill="#1673d8"
            stroke="white"
            strokeWidth="2"
          />
        )}
      </svg>
      <figcaption className="flex justify-between gap-2 text-sm">
        <span>{t(a.name)}</span>
        <strong>{next}</strong>
      </figcaption>
    </figure>
  );
}
