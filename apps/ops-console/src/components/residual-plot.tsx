'use client';

import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';

import { signed } from '@/lib/format';
import type { AlignmentReport, PointReport } from '@/lib/types';

import { useLocale } from './locale';
import { Fig, Status } from './ui';

const PAD = 52;
/** Longest a residual vector is drawn; longer ones are clamped and drawn dashed. */
const MAX_VECTOR_PX = 120;
const GRID_STEPS = [1, 2, 5, 10, 20, 25, 50, 100, 200, 500];
const EXAGGERATIONS = [5, 10, 20, 30, 50, 75, 100, 150, 200, 300, 500];

type PointState = 'ok' | 'over' | 'off';

const stateOf = (point: PointReport, gate: number): PointState => (!point.enabled ? 'off' : point.residual.norm_m >= gate ? 'over' : 'ok');

interface Props {
  report: AlignmentReport;
  hot: string | null;
  onHot: (id: string | null) => void;
  onToggle: (id: string) => void;
}

/** The plot is drawn 1:1 in CSS pixels, so its labels keep the console's type sizes at any width. */
function useWidth(): [React.RefObject<HTMLDivElement | null>, number] {
  const ref = useRef<HTMLDivElement | null>(null);
  const [width, setWidth] = useState(0);
  useEffect(() => {
    const element = ref.current;
    if (!element) return;
    const observer = new ResizeObserver(([entry]) => entry && setWidth(Math.round(entry.contentRect.width)));
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  return [ref, width];
}

/**
 * Plan view of the control points in the package's ENU frame, north up.
 * Each arrow is that point's residual after alignment (aligned − canonical),
 * exaggerated so centimetres are visible at station scale. The readout bar
 * beneath it always shows one point in full.
 */
export function ResidualPlot({ report, hot, onHot, onToggle }: Props) {
  const { t } = useLocale();
  const [frame, W] = useWidth();
  const H = Math.round(Math.min(440, Math.max(280, W * 0.5)));
  const [chosen, setChosen] = useState<number | null>(null);
  const [lastHot, setLastHot] = useState<string | null>(null);
  useEffect(() => {
    if (hot) setLastHot(hot);
  }, [hot]);

  const view = useMemo(() => {
    const east = report.points.map((point) => point.target_enu[0]);
    const north = report.points.map((point) => point.target_enu[1]);
    const [minE, maxE, minN, maxN] = [Math.min(...east), Math.max(...east), Math.min(...north), Math.max(...north)];
    const [spanE, spanN] = [Math.max(maxE - minE, 10), Math.max(maxN - minN, 10)];
    const scale = Math.max(0.01, Math.min((W - 2 * PAD) / spanE, (H - 2 * PAD) / spanN));
    const [midE, midN] = [(minE + maxE) / 2, (minN + maxN) / 2];
    const x = (e: number) => W / 2 + (e - midE) * scale;
    const y = (n: number) => H / 2 - (n - midN) * scale;
    const step = GRID_STEPS.find((candidate) => W / scale / candidate <= 9) ?? 1000;
    const lines = (lo: number, hi: number) => {
      const out: number[] = [];
      for (let value = Math.ceil(lo / step) * step; value <= hi; value += step) out.push(value);
      return out;
    };
    return { scale, x, y, eastLines: lines(midE - W / 2 / scale, midE + W / 2 / scale), northLines: lines(midN - H / 2 / scale, midN + H / 2 / scale) };
  }, [report.points, W, H]);

  // Default exaggeration: the largest residual in use draws at about 56 px.
  const auto = useMemo(() => {
    const largest = Math.max(0.01, ...report.points.filter((point) => point.enabled).map((point) => point.residual.norm_m));
    const ideal = 56 / (largest * view.scale);
    return EXAGGERATIONS.reduce((best, candidate) => (Math.abs(candidate - ideal) < Math.abs(best - ideal) ? candidate : best));
  }, [report.points, view.scale]);
  const exaggeration = chosen ?? auto;
  const pxPerResidualMetre = view.scale * exaggeration;
  const reference = [1, 0.5, 0.25, 0.1, 0.05].find((value) => value * pxPerResidualMetre <= 110) ?? 0.02;
  const referenceLeft = W - 16 - reference * pxPerResidualMetre;

  // The readout never goes blank: the hovered point, else the last one, else the largest residual in use.
  const worst = useMemo(
    () =>
      report.points
        .filter((point) => point.enabled)
        .reduce<PointReport | null>((best, point) => (!best || point.residual.norm_m > best.residual.norm_m ? point : best), null),
    [report.points],
  );
  const shown = report.points.find((point) => point.id === (hot ?? lastHot)) ?? worst ?? report.points[0] ?? null;

  const onKey = (event: KeyboardEvent, id: string) => {
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      onToggle(id);
    }
  };

  return (
    <div className="plot">
      <div className="plot__box">
        <div className="plot__frame" ref={frame} onMouseLeave={() => onHot(null)}>
          {W > 0 && (
            <svg width={W} height={H} viewBox={`0 0 ${W} ${H}`} role="group" aria-label={t('plot.label')}>
              {view.eastLines.map((value) => (
                <g key={`e${value}`}>
                  <line className="plot__grid" x1={view.x(value)} x2={view.x(value)} y1={0} y2={H} />
                  {/* Labels keep clear of the north axis labels on the left and the scale reference on the right. */}
                  {view.x(value) > 56 && view.x(value) < referenceLeft - 48 && (
                    <text className="plot__axis" x={view.x(value) + 4} y={H - 8}>
                      {value} m
                    </text>
                  )}
                </g>
              ))}
              {view.northLines.map((value) => (
                <g key={`n${value}`}>
                  <line className="plot__grid" x1={0} x2={W} y1={view.y(value)} y2={view.y(value)} />
                  {view.y(value) > 20 && view.y(value) < H - 24 && (
                    <text className="plot__axis" x={8} y={view.y(value) - 5}>
                      {value} m
                    </text>
                  )}
                </g>
              ))}

              <g transform={`translate(${W - 24} 28)`} aria-hidden="true">
                <path className="plot__north" d="M0 -16 L6 6 L0 2 L-6 6 Z" />
                <text className="plot__axis" x={0} y={20} textAnchor="middle">
                  N
                </text>
              </g>

              <g transform={`translate(${referenceLeft} ${H - 16})`} aria-hidden="true">
                <path className="plot__rule" d={`M0 -4 V4 M0 0 H${reference * pxPerResidualMetre} M${reference * pxPerResidualMetre} -4 V4`} />
                <text className="plot__axis" x={reference * pxPerResidualMetre} y={-8} textAnchor="end">
                  {t('plot.reference', { metres: String(reference) })}
                </text>
              </g>

              {report.points.map((point) => {
                const state = stateOf(point, report.gate_m);
                const [px, py] = [view.x(point.target_enu[0]), view.y(point.target_enu[1])];
                const length = point.residual.norm_m * pxPerResidualMetre;
                const drawn = Math.min(length, MAX_VECTOR_PX);
                const [ux, uy] =
                  point.residual.norm_m > 0 ? [point.residual.east_m / point.residual.norm_m, -point.residual.north_m / point.residual.norm_m] : [0, 0];
                const [tipX, tipY] = [px + ux * drawn, py + uy * drawn];
                const head = Math.min(7, drawn * 0.6);
                const labelLeft = ux > 0.15 || (Math.abs(ux) <= 0.15 && px > W - 80);
                return (
                  <g
                    key={point.id}
                    className="plot__point"
                    data-state={state}
                    data-hot={hot === point.id}
                    data-point={point.id}
                    role="button"
                    tabIndex={0}
                    aria-pressed={point.enabled}
                    aria-label={t('plot.pointLabel', { id: point.id, label: point.label ?? '', metres: point.residual.norm_m.toFixed(3) })}
                    onMouseEnter={() => onHot(point.id)}
                    onFocus={() => onHot(point.id)}
                    onBlur={() => onHot(null)}
                    onClick={() => onToggle(point.id)}
                    onKeyDown={(event) => onKey(event, point.id)}
                  >
                    <circle cx={px} cy={py} r={18} fill="transparent" />
                    <line className="plot__vector" x1={px} y1={py} x2={tipX} y2={tipY} strokeDasharray={length > MAX_VECTOR_PX ? '5 4' : undefined} />
                    {head > 2 && (
                      <polygon
                        className="plot__head"
                        points={`${tipX + ux * head},${tipY + uy * head} ${tipX - uy * head * 0.6},${tipY + ux * head * 0.6} ${tipX + uy * head * 0.6},${tipY - ux * head * 0.6}`}
                      />
                    )}
                    <rect className="plot__core" x={px - 4.5} y={py - 4.5} width={9} height={9} />
                    <text className="plot__label" x={px + (labelLeft ? -10 : 10)} y={py + 4} textAnchor={labelLeft ? 'end' : 'start'}>
                      {point.id}
                    </text>
                  </g>
                );
              })}
            </svg>
          )}
        </div>

        <p className="plot__readout" aria-live="off" data-testid="readout">
          {shown ? (
            <>
              <code>{shown.id}</code>
              <span className="plot__readout-name">{shown.label ?? '—'}</span>
              <span>
                ΔE <Fig>{`${signed(shown.residual.east_m)} m`}</Fig>
              </span>
              <span>
                ΔN <Fig>{`${signed(shown.residual.north_m)} m`}</Fig>
              </span>
              <span>
                |r| <Fig>{`${shown.residual.norm_m.toFixed(3)} m`}</Fig>
              </span>
              <Status tone={stateOf(shown, report.gate_m) === 'ok' ? 'ok' : stateOf(shown, report.gate_m) === 'over' ? 'danger' : 'off'}>
                {!shown.enabled ? t('plot.excluded') : shown.residual.norm_m >= report.gate_m ? t('plot.overGate') : t('plot.used')}
              </Status>
            </>
          ) : (
            '—'
          )}
        </p>
      </div>

      <div className="plot__legend">
        <span>
          <i className="swatch" data-state="ok" />
          {t('plot.used')}
        </span>
        <span>
          <i className="swatch" data-state="over" />
          {t('plot.overGate')} (≥ <Fig>{`${report.gate_m.toFixed(1)} m`}</Fig>)
        </span>
        <span>
          <i className="swatch" data-state="off" />
          {t('plot.excluded')}
        </span>
        <label className="plot__zoom">
          {t('plot.vectors')} <Fig>{`×${exaggeration}`}</Fig>
          <input
            type="range"
            min={0}
            max={EXAGGERATIONS.length - 1}
            step={1}
            value={EXAGGERATIONS.indexOf(exaggeration)}
            onChange={(event) => setChosen(EXAGGERATIONS[Number(event.target.value)] ?? null)}
            aria-label={t('plot.vectorsLabel')}
            aria-valuetext={`×${exaggeration}`}
          />
        </label>
      </div>
    </div>
  );
}
