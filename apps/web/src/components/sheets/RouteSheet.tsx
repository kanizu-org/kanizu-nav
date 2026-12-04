import { Accessibility, Footprints, PhoneCall, TriangleAlert, Umbrella, Zap } from 'lucide-react';
import { Fragment } from 'react';
import { toast } from 'sonner';
import { formatMetres, formatWalk } from '../../domain/format.ts';
import type { RouteProfile } from '../../domain/types.ts';
import { StepIcon } from '../../icons/index.tsx';
import { useT } from '../../i18n/index.ts';
import { PROFILE_LABEL, PROFILE_SHORT } from '../../i18n/strings.ts';
import { engineRef } from '../../scene/engineRef.ts';
import { floorOf, floorShort, useActiveRoute, useRouteSet, type ActiveRoute } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';
import { Button } from '../ui/Button.tsx';
import { FloorTag, Pill } from '../ui/Pill.tsx';
import { Segmented } from '../ui/Segmented.tsx';
import { RerouteNotice } from './RerouteNotice.tsx';
import { StepList } from './StepList.tsx';

const PROFILE_ICON: Record<RouteProfile, typeof Zap> = { fastest: Zap, stepfree: Accessibility, indoor: Umbrella };

/** Floors and the connectors between them, at a glance: 1F ─ EV-A ─ 2F. */
export function JourneyStrip({ active }: { active: ActiveRoute }) {
  const station = useApp((s) => s.station);
  const { summary } = active.route;
  const first = summary.levels[0];
  return (
    <div className="sn-journey">
      {first && <FloorTag>{floorShort(station, first)}</FloorTag>}
      {summary.connectors.map((c, i) => (
        <Fragment key={i}>
          <span className="sn-journey__dash" aria-hidden="true" />
          <span className="sn-journey__via sn-num">
            <StepIcon step={{ kind: c.kind as 'stairs' | 'escalator' | 'elevator' | 'ramp' }} size={15} />
            {c.kind === 'elevator' ? c.connectorId : ''}
          </span>
          <span className="sn-journey__dash" aria-hidden="true" />
          <FloorTag>{floorShort(station, c.to)}</FloorTag>
        </Fragment>
      ))}
    </div>
  );
}

export function RouteHeader() {
  const { t, locale } = useT();
  const set = useRouteSet();
  const active = useActiveRoute();
  const profile = useApp((s) => s.profile);
  const { setProfile, startNav, openSearch } = useApp.getState();

  if (!set)
    return (
      <div className="px-4 pb-4">
        <Button block onClick={() => openSearch('to')}>
          {t('chooseDestination')}
        </Button>
      </div>
    );

  const items = (['fastest', 'stepfree', 'indoor'] as RouteProfile[]).map((p) => {
    const Icon = PROFILE_ICON[p];
    const r = set.routes[p];
    return {
      value: p,
      tone: p,
      none: !r,
      ariaLabel: `${t(PROFILE_LABEL[p])}: ${r ? formatWalk(r.path.costM, locale) : t('noRouteShort')}`,
      label: (
        <>
          <Icon size={14} strokeWidth={2.4} aria-hidden />
          {t(PROFILE_SHORT[p])}
        </>
      ),
      detail: r ? formatWalk(r.path.costM, locale) : t('noRouteShort'),
    };
  });

  return (
    <div className="px-4 pb-3.5">
      <Segmented value={profile} onChange={setProfile} items={items} label={t('profile')} layoutId="route-profile-pill" />
      {active ? (
        <div className="flex items-end gap-3 mt-3.5">
          <div className="flex-1 min-w-0">
            <div className="flex items-baseline gap-2">
              <span className="sn-bigtime sn-num">{formatWalk(active.route.path.costM, locale)}</span>
              <span className="sn-sub sn-num">{formatMetres(active.route.path.lengthM)}</span>
            </div>
            <div className="mt-1.5">
              <JourneyStrip active={active} />
            </div>
          </div>
          <Button variant={active.tone === 'stepfree' ? 'stepfree' : active.tone === 'stairs' ? 'ink' : 'primary'} onClick={startNav} className="min-w-[112px]">
            {t('start')}
          </Button>
        </div>
      ) : (
        <div className="flex items-center gap-2 mt-3.5 min-h-12" style={{ color: 'var(--sn-color-danger)' }} role="alert">
          <TriangleAlert size={20} strokeWidth={2.4} aria-hidden />
          <span className="sn-row__title">{profile === 'stepfree' ? t('noRouteTitle') : t('noRouteGeneric')}</span>
        </div>
      )}
    </div>
  );
}

/**
 * The safety contract made visible: when no step-free path exists we say so, offer human
 * help first, and only show a stairs route if the traveller explicitly asks for it.
 */
function NoRouteCard() {
  const { t } = useT();
  const set = useRouteSet();
  const profile = useApp((s) => s.profile);
  const station = useApp((s) => s.station);
  const { setAllowStairsPreview, selectPoi } = useApp.getState();
  const staffed = station.pois.find((p) => p.category === 'gate' && !p.icOnly && p.levelId === station.defaultLevelId) ?? station.pois.find((p) => p.category === 'gate' && !p.icOnly);
  const stepfree = profile === 'stepfree';
  return (
    <div className="sn-card sn-card--danger sn-swap" role="alert">
      <div className="flex items-start gap-3">
        <span className="sn-noroute__icon" aria-hidden="true">
          <Accessibility size={22} strokeWidth={2.3} />
        </span>
        <div>
          <h2 className="sn-row__title m-0" style={{ fontSize: '1.0625rem', color: '#7c1d12' }}>
            {t('noRouteHelp')}
          </h2>
          {stepfree && (
            <p className="m-0 mt-1" style={{ font: 'var(--sn-text-callout)', fontWeight: 400, color: '#7c1d12' }}>
              {t('noRouteBody')}
            </p>
          )}
        </div>
      </div>
      <div className="grid gap-2 mt-3.5">
        <Button variant="ink" block onClick={() => toast(t('staffNotified'))}>
          <PhoneCall size={18} strokeWidth={2.3} aria-hidden />
          {t('askStaff')}
        </Button>
        <p className="sn-sub m-0 text-center" style={{ color: '#7c1d12' }}>
          {t('askStaffHint')}
        </p>
        {staffed && (
          <Button variant="outline" block onClick={() => selectPoi(staffed.id)}>
            {t('showStaffedGate')}
          </Button>
        )}
        {stepfree && set?.routes.fastest && (
          <button type="button" className="sn-link sn-link--warn mx-auto mt-1" onClick={() => setAllowStairsPreview(true)}>
            <Footprints size={15} strokeWidth={2.3} aria-hidden />
            {t('showStairsRoute')}
          </button>
        )}
      </div>
    </div>
  );
}

export function RouteFacts({ active }: { active: ActiveRoute }) {
  const { t } = useT();
  const set = useRouteSet();
  const profile = useApp((s) => s.profile);
  const { summary } = active.route;
  return (
    <div className="flex flex-wrap gap-1.5">
      {summary.stepFree && (
        <Pill tone="stepfree">
          <Accessibility size={13} strokeWidth={2.4} aria-hidden />
          {t('noStairs')}
        </Pill>
      )}
      {summary.gates > 0 && <Pill>{t('viaGate')}</Pill>}
      {summary.outdoorM > 1 ? (
        <Pill tone="warn" className="sn-num">
          {t('outdoorPart')} {formatMetres(summary.outdoorM)}
        </Pill>
      ) : (
        <Pill>
          <Umbrella size={13} strokeWidth={2.4} aria-hidden />
          {t('allIndoor')}
        </Pill>
      )}
      {((profile === 'indoor' && set?.indoorSameAsFastest) || (profile === 'stepfree' && set?.stepFreeSameAsFastest)) && <Pill tone="ghost">{t('sameAsFastest')}</Pill>}
    </div>
  );
}

export function RouteBody() {
  const { t } = useT();
  const set = useRouteSet();
  const active = useActiveRoute();
  const station = useApp((s) => s.station);
  const { setAllowStairsPreview, setActiveLevel } = useApp.getState();
  if (!set) return null;
  if (!active)
    return (
      <div className="px-4">
        <NoRouteCard />
      </div>
    );

  const preview = (i: number) => {
    const step = active.route.steps[i];
    const [a, b] = step.ptRange;
    const viewMode = useApp.getState().viewMode;
    setActiveLevel(step.levelId);
    const z = floorOf(station, step.levelId)?.zM ?? 0;
    const pts = active.route.points.slice(a, b + 1).map((p) => ({ x: p.x, y: p.y, z: viewMode === '3d' ? p.z : z }));
    if (pts.length > 1) engineRef.current?.frame3(pts, { minSpan: 42, margin: 72 });
    else if (pts[0]) engineRef.current?.flyTo({ x: pts[0].x, y: pts[0].y, zM: pts[0].z, span: 46 });
  };

  return (
    <div className="grid gap-3.5">
      <div className="px-4 grid gap-2.5">
        <RerouteNotice active={active} />
        {active.stairsPreview && (
          <div className="sn-notice sn-notice--warn" role="alert">
            <TriangleAlert size={20} strokeWidth={2.3} aria-hidden />
            <span>
              <b>{t('stairsWarning')}</b>
              <button type="button" className="sn-link block mt-1" onClick={() => setAllowStairsPreview(false)}>
                {t('backToStepFree')}
              </button>
            </span>
          </div>
        )}
        <RouteFacts active={active} />
      </div>
      <section>
        <h2 className="sn-sec__title px-4">{t('stepList')}</h2>
        <StepList steps={active.route.steps} current={-1} onStep={preview} />
      </section>
    </div>
  );
}
