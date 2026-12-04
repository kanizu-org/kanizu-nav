import { Fragment } from 'react';
import { formatMetres } from '../../domain/format.ts';
import type { RouteStep } from '../../domain/guidance.ts';
import { StepIcon } from '../../icons/index.tsx';
import { useT } from '../../i18n/index.ts';
import { floorOf, type RouteTone } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';
import { Button } from '../ui/Button.tsx';
import { FloorTag, Pill } from '../ui/Pill.tsx';

/**
 * Turn-by-turn list. A floor divider marks every change of level, so the list reads as
 * "what I do on 1F", "what I do on 2F" — the way people chunk a station journey.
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
                <span className="sn-step__icon">
                  <StepIcon step={step} size={21} />
                </span>
                <span className="min-w-0">
                  <span className="sn-step__title block">{t(step.title)}</span>
                  {(step.detail || step.icOnly || step.outdoor) && (
                    <span className="sn-step__detail">
                      {step.icOnly && <Pill tone="ic">{t('icOnly')}</Pill>}
                      {step.detail && <span>{t(step.detail)}</span>}
                    </span>
                  )}
                </span>
                <span className="sn-step__dist sn-num">{step.distanceM >= 1 && step.kind !== 'elevator' ? formatMetres(step.distanceM) : ''}</span>
              </button>
              {onReroute && step.kind === 'elevator' && step.connectorId && i >= current && (
                <div className="pl-[68px] pr-4 pb-3">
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
  );
}
