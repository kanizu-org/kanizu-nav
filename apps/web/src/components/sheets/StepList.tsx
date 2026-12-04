import { ChevronDown } from 'lucide-react';
import { Fragment } from 'react';
import { formatMetres } from '../../domain/format.ts';
import type { RouteStep, StepKind } from '../../domain/guidance.ts';
import { StepTile } from '../../icons/index.tsx';
import { useT } from '../../i18n/index.ts';
import type { StrKey } from '../../i18n/strings.ts';
import { floorOf, type RouteTone } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';
import { Button } from '../ui/Button.tsx';
import { FloorTag } from '../ui/Pill.tsx';

/** The six connectors a journey can use. The first three change floor; the last three never do. */
const LEGEND: { kind: StepKind; changesFloor: boolean; label: StrKey }[] = [
  { kind: 'elevator', changesFloor: true, label: 'connElevator' },
  { kind: 'escalator', changesFloor: true, label: 'connEscalator' },
  { kind: 'stairs', changesFloor: true, label: 'connStairs' },
  { kind: 'ramp', changesFloor: false, label: 'connRamp' },
  { kind: 'moving_walkway', changesFloor: false, label: 'connWalkway' },
  { kind: 'gate', changesFloor: false, label: 'connGate' },
];

/** What the boxes in the list mean — folded away by default, one tap to read. */
function ConnectorLegend() {
  const { t } = useT();
  return (
    <details className="sn-legend">
      <summary>
        {t('legend')}
        <ChevronDown size={15} strokeWidth={2.4} aria-hidden />
      </summary>
      <p className="sn-legend__key">
        <span>
          <i data-variant="filled" aria-hidden="true" />
          {t('legendFilled')}
        </span>
        <span>
          <i data-variant="outlined" aria-hidden="true" />
          {t('legendOutlined')}
        </span>
      </p>
      <ul className="sn-legend__list">
        {LEGEND.map((c) => (
          <li key={c.kind}>
            <StepTile step={{ kind: c.kind, toLevelId: c.changesFloor ? 'next' : undefined }} size={28} />
            {t(c.label)}
          </li>
        ))}
      </ul>
    </details>
  );
}

/**
 * Turn-by-turn list. A floor divider marks every change of level, so the list reads as
 * "what I do on 1F", "what I do on 2F" — the way people chunk a station journey.
 * A filled box is a step that changes floor; an outlined one stays on the floor.
 */
export function StepList({
  steps,
  current,
  onStep,
  onReroute,
  tone = 'route',
}: {
  steps: RouteStep[];
  /** Index of the live step (guidance), or -1 for a plain preview. */
  current: number;
  onStep(i: number): void;
  onReroute?(step: RouteStep): void;
  tone?: RouteTone;
}) {
  const { t } = useT();
  const station = useApp((s) => s.station);
  let shownLevel: string | null = null;
  return (
    <>
      <ol className="sn-steps" data-tone={tone}>
        {steps.map((step, i) => {
          // A connector step still belongs to the floor it leaves; the next step opens the new floor.
          const divider = step.levelId !== shownLevel;
          shownLevel = step.levelId;
          const floor = floorOf(station, step.levelId);
          const live = current >= 0;
          return (
            <Fragment key={i}>
              {divider && floor && (
                <li className="sn-floorbreak" aria-label={t(floor.name)}>
                  <FloorTag>{floor.shortName}</FloorTag>
                  <span className="sn-sub sn-clamp-1">{t(floor.name).replace(/^\S+\s+(·\s+)?/, '')}</span>
                </li>
              )}
              <li>
                <button
                  type="button"
                  className="sn-step"
                  data-current={live && i === current}
                  data-done={live && i < current}
                  aria-current={live && i === current ? 'step' : undefined}
                  onClick={() => onStep(i)}
                >
                  <StepTile step={step} size={36} />
                  <span className="min-w-0">
                    <span className="sn-step__title block">{t(step.title)}</span>
                    {(step.detail || step.icOnly) && (
                      <span className="sn-step__detail">
                        {step.icOnly && <span className="sn-step__flag">{t('icOnly')}</span>}
                        {step.detail && <span>{t(step.detail)}</span>}
                      </span>
                    )}
                  </span>
                  <span className="sn-step__dist sn-sign">{step.distanceM >= 1 && step.kind !== 'elevator' ? formatMetres(step.distanceM) : ''}</span>
                </button>
                {onReroute && step.kind === 'elevator' && step.connectorId && i >= current && (
                  <div className="pl-16 pr-4 pb-3">
                    <Button size="sm" variant="outline" onClick={() => onReroute(step)}>
                      {t('elevatorBlocked')}
                    </Button>
                  </div>
                )}
              </li>
            </Fragment>
          );
        })}
      </ol>
      <ConnectorLegend />
    </>
  );
}
