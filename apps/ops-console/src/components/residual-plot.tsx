'use client';

import { useMemo, useState, type CSSProperties, type KeyboardEvent } from 'react';

import { signed } from '@/lib/format';
import type { AlignmentReport, PointReport } from '@/lib/types';

const W = 448;
const H = 330;
const PAD = 46;
/** Longest a residual vector is drawn; longer ones are clamped and say so. */
const MAX_VECTOR_PX = 96;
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

/**
 * Plan view of the control points in the package's ENU frame, north up.
 * Each arrow is that point's residual after alignment (aligned − canonical),
 * exaggerated so centimetres are visible at station scale.
 */
export function ResidualPlot({ report, hot, onHot, onToggle }: Props) {
  const [chosen, setChosen] = useState<number | null>(null);

  const view = useMemo(() => {
    const east = report.points.map((point) => point.target_enu[0]);
    const north = report.points.map((point) => point.target_enu[1]);
    const [minE, maxE, minN, maxN] = [Math.min(...east), Math.max(...east), Math.min(...north), Math.max(...north)];
    const [spanE, spanN] = [Math.max(maxE - minE, 10), Math.max(maxN - minN, 10)];
    const scale = Math.min((W - 2 * PAD) / spanE, (H - 2 * PAD) / spanN);
    const [midE, midN] = [(minE + maxE) / 2, (minN + maxN) / 2];
    const x = (e: number) => W / 2 + (e - midE) * scale;
    const y = (n: number) => H / 2 - (n - midN) * scale;
    const step = GRID_STEPS.find((candidate) => W / scale / candidate <= 7) ?? 1000;
    const lines = (lo: number, hi: number) => {
      const out: number[] = [];
      for (let value = Math.ceil(lo / step) * step; value <= hi; value += step) out.push(value);
      return out;
    };
    return { scale, x, y, step, eastLines: lines(midE - W / 2 / scale, midE + W / 2 / scale), northLines: lines(midN - H / 2 / scale, midN + H / 2 / scale) };
  }, [report.points]);

  // Default exaggeration: the largest residual in use draws at about 44 px.
  const auto = useMemo(() => {
    const largest = Math.max(0.01, ...report.points.filter((point) => point.enabled).map((point) => point.residual.norm_m));
    const ideal = 44 / (largest * view.scale);
    return EXAGGERATIONS.reduce((best, candidate) => (Math.abs(candidate - ideal) < Math.abs(best - ideal) ? candidate : best));
  }, [report.points, view.scale]);
  const exaggeration = chosen ?? auto;
  const pxPerResidualMetre = view.scale * exaggeration;

  const hotPoint = report.points.find((point) => point.id === hot) ?? null;
  const reference = [0.5, 0.25, 0.1, 0.05].find((metres) => metres * pxPerResidualMetre <= 96) ?? 0.02;

  const onKey = (event: KeyboardEvent, id: string) => {
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      onToggle(id);
    }
  };

  return (
    <>
      <div className="plot" onMouseLeave={() => onHot(null)}>
        <svg viewBox={`0 0 ${W} ${H}`} role="group" aria-label="Residual vectors of the control points, plan view, north up">
          {view.eastLines.map((value) => (
            <g key={`e${value}`}>
              <line className="plot__grid" x1={view.x(value)} x2={view.x(value)} y1={0} y2={H} />
              <text className="plot__axis" x={view.x(value) + 4} y={H - 6}>
                {value} m
              </text>
            </g>
          ))}
          {view.northLines.map((value) => (
            <g key={`n${value}`}>
              <line className="plot__grid" x1={0} x2={W} y1={view.y(value)} y2={view.y(value)} />
              <text className="plot__axis" x={6} y={view.y(value) - 4}>
                {value} m
              </text>
            </g>
          ))}

          <g transform={`translate(${W - 30} 30)`} aria-hidden="true">
            <path d="M0 -16 L6 6 L0 2 L-6 6 Z" fill="var(--sn-color-ink-2)" />
            <text className="plot__axis" x={0} y={20} textAnchor="middle">
              N
            </text>
          </g>

          <g transform={`translate(${W - 16 - reference * pxPerResidualMetre} ${H - 22})`} aria-hidden="true">
            <line x1={0} x2={reference * pxPerResidualMetre} y1={0} y2={0} stroke="var(--sn-color-ink-2)" strokeWidth={2} />
            <line x1={0} x2={0} y1={-4} y2={4} stroke="var(--sn-color-ink-2)" strokeWidth={2} />
            <line x1={reference * pxPerResidualMetre} x2={reference * pxPerResidualMetre} y1={-4} y2={4} stroke="var(--sn-color-ink-2)" strokeWidth={2} />
            <text className="plot__axis" x={reference * pxPerResidualMetre} y={-8} textAnchor="end">
              {reference} m residual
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
                aria-label={`${point.id}${point.label ? `, ${point.label}` : ''}: residual ${point.residual.norm_m.toFixed(3)} metres, ${point.enabled ? 'used in the solve' : 'excluded'}. Activate to ${point.enabled ? 'exclude' : 'include'}.`}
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
                <circle className="plot__core" cx={px} cy={py} r={5} />
                <text className="plot__label" x={px + (labelLeft ? -10 : 10)} y={py + 4} textAnchor={labelLeft ? 'end' : 'start'}>
                  {point.id}
                </text>
              </g>
            );
          })}
        </svg>
        {hotPoint && (
          <div className="plot__tip" style={tipStyle(view.x(hotPoint.target_enu[0]), view.y(hotPoint.target_enu[1]))}>
            <b>
              {hotPoint.id}
              {hotPoint.label ? ` · ${hotPoint.label}` : ''}
            </b>
            <span className="mono">
              |r| {hotPoint.residual.norm_m.toFixed(3)} m · ΔE {signed(hotPoint.residual.east_m)} · ΔN {signed(hotPoint.residual.north_m)}
              {!hotPoint.enabled && ' · excluded'}
            </span>
          </div>
        )}
      </div>
      <div className="plot__legend">
        <span>
          <i className="swatch" />
          used
        </span>
        <span>
          <i className="swatch swatch--over" />≥ {report.gate_m.toFixed(1)} m
        </span>
        <span>
          <i className="swatch swatch--off" />
          excluded
        </span>
        <label>
          vectors <span className="mono">×{exaggeration}</span>
          <input
            type="range"
            min={0}
            max={EXAGGERATIONS.length - 1}
            step={1}
            value={EXAGGERATIONS.indexOf(exaggeration)}
            onChange={(event) => setChosen(EXAGGERATIONS[Number(event.target.value)] ?? null)}
            aria-label="Residual vector exaggeration"
          />
        </label>
      </div>
    </>
  );
}

/** Keeps the tooltip inside the plot: beside the point near an edge, below it near the top. */
function tipStyle(px: number, py: number): CSSProperties {
  const across = px < W * 0.32 ? '-14px' : px > W * 0.68 ? 'calc(-100% + 14px)' : '-50%';
  const down = py < H * 0.3 ? '16px' : 'calc(-100% - 14px)';
  return { left: `${(px / W) * 100}%`, top: `${(py / H) * 100}%`, transform: `translate(${across}, ${down})` };
}

const TARGET = 124;
const TARGET_RANGE_M = 1.15;

/** Every residual from one origin, at true relative scale, against the gate ring. */
export function ResidualTarget({ report, hot, onHot }: { report: AlignmentReport; hot: string | null; onHot: (id: string | null) => void }) {
  const half = TARGET / 2;
  const scale = (half - 6) / TARGET_RANGE_M;
  const failing = !report.passes_gate;
  return (
    <svg
      className="bullseye"
      viewBox={`0 0 ${TARGET} ${TARGET}`}
      width={TARGET}
      height={TARGET}
      role="img"
      aria-label={`Residuals against the ${report.gate_m} metre gate: RMS ${report.rms_m.toFixed(3)} metres`}
      onMouseLeave={() => onHot(null)}
    >
      <line className="plot__grid" x1={half} x2={half} y1={4} y2={TARGET - 4} />
      <line className="plot__grid" x1={4} x2={TARGET - 4} y1={half} y2={half} />
      <circle className="bullseye__ring" cx={half} cy={half} r={0.5 * scale} />
      <circle className="bullseye__gate" cx={half} cy={half} r={report.gate_m * scale} />
      <circle className="bullseye__rms" data-fail={failing} cx={half} cy={half} r={Math.min(report.rms_m, TARGET_RANGE_M) * scale} />
      <text className="plot__axis" x={half + report.gate_m * scale * 0.72} y={half - report.gate_m * scale * 0.72 - 3}>
        {report.gate_m.toFixed(0)} m
      </text>
      {report.points.map((point) => {
        const clamp = point.residual.norm_m > TARGET_RANGE_M ? TARGET_RANGE_M / point.residual.norm_m : 1;
        return (
          <circle
            key={point.id}
            className="bullseye__dot"
            data-state={stateOf(point, report.gate_m)}
            data-hot={hot === point.id}
            cx={half + point.residual.east_m * clamp * scale}
            cy={half - point.residual.north_m * clamp * scale}
            r={hot === point.id ? 4.5 : 3}
            onMouseEnter={() => onHot(point.id)}
          >
            <title>{`${point.id}: ${point.residual.norm_m.toFixed(3)} m`}</title>
          </circle>
        );
      })}
    </svg>
  );
}
