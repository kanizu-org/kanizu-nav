import { formatWalk } from '../../domain/format.ts';
import type { RouteStep } from '../../domain/guidance.ts';
import type { L10n, Station } from '../../domain/types.ts';
import { Icon, type IconName } from '../../icons/Icon.tsx';
import { useT } from '../../i18n/index.ts';
import { floorShort, guideRows, useHasPosition, usePlannedRoute, useRouteNeeds, type GuideRow } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';
import { Button, Chip, CircleButton, IconButton, Label } from '../ui/kit.tsx';
import { useShare } from './SpotCard.tsx';

const CONNECTOR_ICON: Partial<Record<RouteStep['kind'], IconName>> = {
  stairs: 'stairs',
  escalator: 'escalator',
  elevator: 'elevator',
  ramp: 'slope',
  moving_walkway: 'walk',
};

/** `EV-A` → `A`: the letter the lift carries on its door. */
export const connectorLetter = (id?: string) => (id ? (/-([A-Z0-9]+)$/.exec(id)?.[1] ?? id) : '');

/** One row of the floor-divided list, in the design's own wording. */
export function stepText(step: RouteStep, station: Station): { title: L10n; caption?: L10n; tag?: L10n } {
  const to = step.toLevelId ? floorShort(station, step.toLevelId) : '';
  const up = step.direction !== 'down';
  switch (step.kind) {
    case 'gate':
      return {
        title: { ja: '改札を通過', en: 'Pass the ticket gate' },
        caption: step.name,
        tag: step.icOnly ? { ja: 'IC専用', en: 'IC only' } : undefined,
      };
    case 'stairs':
      return { title: up ? { ja: '階段を上がる', en: 'Go up the stairs' } : { ja: '階段を降りる', en: 'Go down the stairs' }, caption: step.name };
    case 'escalator':
      return {
        title: up ? { ja: `${to}まで上がる`, en: `Go up to ${to}` } : { ja: `${to}まで降りる`, en: `Go down to ${to}` },
        caption: { ja: 'エスカレーター', en: 'Escalator' },
      };
    case 'elevator': {
      const letter = connectorLetter(step.connectorId);
      return {
        title: up ? { ja: `${to}まで上がる`, en: `Go up to ${to}` } : { ja: `${to}まで降りる`, en: `Go down to ${to}` },
        caption: { ja: 'エレベーター', en: 'Elevator' },
        tag: letter ? { ja: letter, en: letter } : undefined,
      };
    }
    case 'ramp':
      return { title: { ja: 'スロープを進む', en: 'Take the ramp' }, caption: step.name };
    case 'moving_walkway':
      return { title: { ja: '動く歩道を進む', en: 'Ride the moving walkway' }, caption: step.name };
    default:
      return { title: step.title };
  }
}

function StepRow({ row, next, total, originHere }: { row: Extract<GuideRow, { type: 'step' }>; next?: GuideRow; total: number; originHere: boolean }) {
  const { t } = useT();
  const station = useApp((s) => s.station);
  const focused = useApp((s) => s.stepIndex === row.index);
  const { step } = row;
  const text = stepText(step, station);
  // Metres walked once this row is done; the first row counts the walk up to the next one.
  const metres = step.kind === 'arrive' ? total : step.kind === 'start' ? (next?.type === 'step' ? next.atM : step.cumulativeM) : step.cumulativeM;
  const icon = CONNECTOR_ICON[step.kind];
  return (
    <li>
      <button type="button" className="step" data-kind={step.kind} data-on={focused} onClick={() => useApp.getState().setStep(focused ? null : row.index)}>
        <span className="step__icon">
          {step.kind === 'start' && (originHere ? <Icon name="navi_fill" /> : <span className="ring" />)}
          {step.kind === 'arrive' && <GoalPin />}
          {icon && <Icon name={icon} />}
        </span>
        <span className="step__text">
          <span className="step__main">
            <span className="step__title">{t(text.title)}</span>
            {(text.caption || text.tag) && (
              <span className="step__caption">
                {text.caption && <span>{t(text.caption)}</span>}
                {text.tag && <Label>{t(text.tag)}</Label>}
              </span>
            )}
          </span>
          <span className="step__dist num">{Math.round(metres)}m</span>
        </span>
      </button>
    </li>
  );
}

export function GoalPin({ size = 24 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path fill="var(--icon-map-secondary)" d="M12 2.2a7.8 7.8 0 0 0-7.8 7.8c0 5.4 6.5 11.2 7.2 11.8a.9.9 0 0 0 1.2 0c.7-.6 7.2-6.4 7.2-11.8A7.8 7.8 0 0 0 12 2.2z" />
      <circle cx="12" cy="10" r="3.4" fill="#fff" />
    </svg>
  );
}

export function RouteHeader() {
  const { t, locale } = useT();
  const station = useApp((s) => s.station);
  const stepFree = useApp((s) => s.stepFree);
  const indoor = useApp((s) => s.indoor);
  const planned = usePlannedRoute();
  const hasPosition = useHasPosition();
  const share = useShare();
  const { setStepFree, setIndoor, closeRoute } = useApp.getState();
  const route = planned?.route ?? null;
  const first = route?.steps[0].levelId;
  const last = route?.steps[route.steps.length - 1].levelId;

  return (
    <div className="routehead">
      <div className="routehead__row">
        <div className="routehead__summary">
          {route ? (
            <>
              <span className="routehead__floors num">
                {floorShort(station, first!)}
                {last !== first && (
                  <>
                    <Icon name="arrow_right" size={20} />
                    {floorShort(station, last!)}
                  </>
                )}
              </span>
              {hasPosition && (
                <span className="routehead__time">
                  <Icon name="walk" size={20} />
                  <span className="num">{formatWalk(route.path.costM, locale)}</span>
                </span>
              )}
            </>
          ) : (
            <span className="routehead__floors">{t(planned ? 'noRoute' : 'routeTitle')}</span>
          )}
        </div>
        <CircleButton size={32} icon="share" label={t('share')} disabled={!route} onClick={() => void share(planned ? `${planned.originName[locale]} → ${planned.toName[locale]}` : '')} />
        <IconButton icon="close" label={t('close')} onClick={closeRoute} />
      </div>
      {route && route.summary.gates > 0 && (
        <div>
          <Label variant="danger">{t('passesGate')}</Label>
        </div>
      )}
      <div className="routehead__toggles" data-sheet-ignore>
        <Chip on={stepFree} icon="wheel_chair" onClick={() => setStepFree(!stepFree)}>
          {t('stepFree')}
        </Chip>
        <Chip on={indoor} icon="roof" onClick={() => setIndoor(!indoor)}>
          {t('indoorFirst')}
        </Chip>
      </div>
    </div>
  );
}

/** The three ways to say where a journey starts when the device cannot. */
export function OriginChips({ which = 'from' }: { which?: 'from' | 'to' }) {
  const { t } = useT();
  const hasPosition = useHasPosition();
  const { setEndpoint, startMapPick, focusSearch, openDialog } = useApp.getState();
  return (
    <div className="originchips" data-sheet-ignore>
      <Button variant="secondary" size="s" icon="navi_fill" className="btn--here" onClick={() => (hasPosition ? setEndpoint(which, 'here') : openDialog({ kind: 'no-gps' }))}>
        {t('here')}
      </Button>
      <Button variant="secondary" size="s" onClick={() => startMapPick(which)}>
        {t('pickOnMap')}
      </Button>
      <Button variant="secondary" size="s" icon="myspot_fill" className="btn--myspot" onClick={() => focusSearch(which)}>
        {t('mySpots')}
      </Button>
    </div>
  );
}

export function RouteBody() {
  const { t } = useT();
  const station = useApp((s) => s.station);
  const routeFrom = useApp((s) => s.routeFrom);
  const mapPick = useApp((s) => s.mapPick);
  const planned = usePlannedRoute();
  const needs = useRouteNeeds();
  const { setStepFree, toggleBlocked } = useApp.getState();

  if (mapPick) {
    return (
      <div className="routebody">
        <p className="alert">
          <Icon name="info" size={20} />
          <span>{t(mapPick === 'from' ? 'tapMapOrigin' : 'tapMapDest')}</span>
        </p>
      </div>
    );
  }
  if (needs.origin || needs.destination) {
    return (
      <div className="routebody">
        <p className="alert">
          <Icon name="info" size={20} />
          <span>{t(needs.origin ? 'needOrigin' : 'needDest')}</span>
        </p>
        <OriginChips which={needs.origin ? 'from' : 'to'} />
      </div>
    );
  }
  if (!planned) return null;
  const { route } = planned;

  if (!route) {
    return (
      <div className="routebody">
        {planned.needsAssistance ? (
          <div className="alert alert--danger alert--block" role="alert">
            <Icon name="warning" />
            <div>
              <p className="alert__title">{t('assistTitle')}</p>
              <p>{t('assistBody')}</p>
              <div className="alert__actions">
                <Button variant="secondary" size="s" onClick={() => setStepFree(false)}>
                  {t('assistStairs')}
                </Button>
              </div>
            </div>
          </div>
        ) : (
          <p className="alert alert--danger">
            <Icon name="warning" size={20} />
            <span>{t('noRouteBody')}</span>
          </p>
        )}
      </div>
    );
  }

  const rows = guideRows(route);
  const total = route.cumulative[route.cumulative.length - 1] ?? 0;
  return (
    <div className="routebody">
      {planned.detour && (
        <p className="alert alert--caution" role="status">
          <Icon name="warning" size={20} />
          <span>
            {t('detourA')}
            {planned.detour.blockedId}
            {t('detourB')}
            {planned.detour.via ? `${planned.detour.via}${t('detourC')}` : t('detourD')}
            <button type="button" className="alert__link" onClick={() => toggleBlocked(planned.detour!.blockedId)}>
              {t('detourUndo')}
            </button>
          </span>
        </p>
      )}
      <ol className="steps">
        {rows.map((row, i) =>
          row.type === 'floor' ? (
            // The first divider only repeats the summary above it, so the list opens on the origin row.
            i === 0 ? null : (
              <li key={`f${i}`} className="floordiv" aria-label={floorShort(station, row.levelId)}>
                <span className="floordiv__pill num">{floorShort(station, row.levelId)}</span>
                <span className="floordiv__line" />
              </li>
            )
          ) : (
            <StepRow key={`s${row.index}`} row={row} next={rows.slice(i + 1).find((r) => r.type === 'step')} total={total} originHere={routeFrom === 'here'} />
          ),
        )}
      </ol>
    </div>
  );
}
