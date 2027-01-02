import { LocateFixed, MapPin, PhoneCall, QrCode, Star, TriangleAlert } from 'lucide-react';
import { Fragment, useMemo, useState } from 'react';
import { toast } from 'sonner';
import { formatMetres, formatWalk } from '../../domain/format.ts';
import type { RouteProfile } from '../../domain/types.ts';
import { Picto, StepIcon } from '../../icons/index.tsx';
import { useT } from '../../i18n/index.ts';
import { PROFILE_LABEL, PROFILE_SHORT } from '../../i18n/strings.ts';
import { prefetchOnIntent } from '../../lib/lazyPart.tsx';
import { encodeQr, qrToSvgPath } from '../../lib/qr.ts';
import { floorOf, floorShort, useActiveRoute, useRouteNeeds, useRouteSet, type ActiveRoute } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';
import { knzRuntime } from '../../wasm/runtime.ts';
import { Button } from '../ui/Button.tsx';
import { Chip } from '../ui/Chip.tsx';
import { FloorTag } from '../ui/Pill.tsx';
import { Segmented } from '../ui/Segmented.tsx';
import { navSheet } from '../lazy.tsx';
import { RerouteNotice } from './RerouteNotice.tsx';
import { StepList } from './StepList.tsx';

/**
 * Floors and the connectors between them, at a glance: 1F — EV-A — M2F — EV-B — 2F.
 * One line that never wraps: a long chain scrolls sideways, so the last floor cannot
 * be left alone on a second row.
 */
export function JourneyStrip({ active }: { active: ActiveRoute }) {
  const { t } = useT();
  const station = useApp((s) => s.station);
  const { summary } = active.route;
  const first = summary.levels[0];
  const ordinal = (id: string) => floorOf(station, id)?.ordinal ?? 0;
  const spoken = [first ? floorShort(station, first) : '', ...summary.connectors.flatMap((c) => [c.connectorId ?? c.kind, floorShort(station, c.to)])].filter(Boolean).join(' → ');
  return (
    <div className="sn-journey" role="img" aria-label={`${t('route')}: ${spoken}`} data-sheet-ignore>
      {first && <FloorTag>{floorShort(station, first)}</FloorTag>}
      {summary.connectors.map((c, i) => (
        <Fragment key={i}>
          <span className="sn-journey__dash" aria-hidden="true" />
          <span className="sn-journey__via sn-sign" data-stepfree={c.kind === 'elevator' || c.kind === 'ramp'}>
            <StepIcon step={{ kind: c.kind, toLevelId: c.to, direction: ordinal(c.to) < ordinal(c.from) ? 'down' : 'up' }} size={16} />
            {c.connectorId}
          </span>
          <span className="sn-journey__dash" aria-hidden="true" />
          <FloorTag>{floorShort(station, c.to)}</FloorTag>
        </Fragment>
      ))}
    </div>
  );
}

/**
 * With no position fix there is no "from here". Rather than guess, the planner asks where
 * the journey starts and offers the three ways to say so.
 */
function OriginPrompt() {
  const { t } = useT();
  const { openFixModal, startMapPick, openSearch } = useApp.getState();
  return (
    <div className="sn-originask sn-swap">
      <p className="sn-notice sn-notice--warn m-0" role="status">
        <TriangleAlert size={20} strokeWidth={2.3} aria-hidden />
        <span>{t('originPrompt')}</span>
      </p>
      <div className="sn-originask__chips" role="group" aria-label={t('chooseOrigin')}>
        <Chip
          icon={<LocateFixed size={16} strokeWidth={2.3} aria-hidden />}
          onClick={openFixModal}
        >
          {t('pickWhereIAm')}
        </Chip>
        <Chip icon={<MapPin size={16} strokeWidth={2.3} aria-hidden />} onClick={() => startMapPick('from')}>
          {t('originMap')}
        </Chip>
        <Chip icon={<Star size={16} strokeWidth={2.3} aria-hidden />} onClick={() => openSearch('from')}>
          {t('originSaved')}
        </Chip>
      </div>
    </div>
  );
}

export function RouteHeader() {
  const { t, lang } = useT();
  const set = useRouteSet();
  const active = useActiveRoute();
  const needs = useRouteNeeds();
  const profile = useApp((s) => s.profile);
  const { setProfile, startNav, openSearch } = useApp.getState();

  if (!set)
    return (
      <div className="px-4 pb-4 grid gap-3">
        {needs.origin && <OriginPrompt />}
        {needs.destination && (
          <Button block variant={needs.origin ? 'soft' : 'primary'} onClick={() => openSearch('to')}>
            {t('chooseDestination')}
          </Button>
        )}
      </div>
    );

  const items = (['fastest', 'stepfree', 'indoor'] as RouteProfile[]).map((p) => {
    const r = set.routes[p];
    return {
      value: p,
      tone: p,
      none: !r,
      ariaLabel: `${t(PROFILE_LABEL[p])}: ${r ? formatWalk(r.path.costM, lang) : t('noRouteShort')}`,
      label: t(PROFILE_SHORT[p]),
      detail: r ? formatWalk(r.path.costM, lang) : t('noRouteShort'),
    };
  });

  return (
    <div className="px-4 pb-3.5">
      <Segmented value={profile} onChange={setProfile} items={items} label={t('profile')} layoutId="route-profile-pill" />
      {active ? (
        <div className="mt-3.5">
          <div className="flex items-center gap-3">
            <div className="flex-1 min-w-0 flex items-baseline gap-2">
              <span className="sn-bigtime sn-sign">{formatWalk(active.route.path.costM, lang)}</span>
              <span className="sn-sub sn-sign">{formatMetres(active.route.path.lengthM)}</span>
            </div>
            {/* one brand colour for the primary action, whatever the profile */}
            <Button onClick={startNav} className="min-w-[112px]" {...prefetchOnIntent(navSheet)}>
              {t('start')}
            </Button>
          </div>
          <div className="mt-2.5">
            <JourneyStrip active={active} />
          </div>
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
  const staffed =
    (set?.staffPoiIds.length ? station.pois.find((p) => set.staffPoiIds.includes(p.id)) : null) ??
    station.pois.find((p) => p.category === 'gate' && !p.icOnly && p.levelId === station.defaultLevelId) ??
    station.pois.find((p) => p.category === 'gate' && !p.icOnly) ??
    station.pois.find((p) => p.category === 'info');
  const stepfree = profile === 'stepfree';
  return (
    <div className="sn-card sn-card--danger sn-swap" role="alert">
      <div className="flex items-start gap-3">
        <span className="sn-noroute__icon" aria-hidden="true">
          <Picto name="toilet-accessible" size={24} />
        </span>
        <div>
          <h2 className="sn-noroute__title">
            {t('noRouteHelp')}
          </h2>
          {stepfree && (
            <p className="sn-noroute__body">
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
        <p className="sn-noroute__hint">
          {t('askStaffHint')}
        </p>
        {staffed && (
          <Button variant="soft" block onClick={() => selectPoi(staffed.id)}>
            {t('showStaffedGate')}
          </Button>
        )}
        {stepfree && set?.routes.fastest && (
          <button type="button" className="sn-link sn-link--warn mx-auto mt-1" onClick={() => setAllowStairsPreview(true)}>
            <Picto name="stairs" size={15} />
            {t('showStairsRoute')}
          </button>
        )}
      </div>
    </div>
  );
}

/** The journey's character in one quiet line: no stairs · passes a gate · fully under cover. */
export function RouteFacts({ active }: { active: ActiveRoute }) {
  const { t } = useT();
  const set = useRouteSet();
  const profile = useApp((s) => s.profile);
  const { summary } = active.route;
  return (
    <p className="sn-meta">
      {summary.stepFree && (
        <span className="sn-meta__item" data-tone="stepfree">
          <Picto name="toilet-accessible" size={14} />
          {t('noStairs')}
        </span>
      )}
      {summary.gates > 0 && <span className="sn-meta__item">{t('viaGate')}</span>}
      {summary.outdoorM > 1 ? (
        <span className="sn-meta__item" data-tone="warn">
          {t('outdoorPart')} <span className="sn-sign">{formatMetres(summary.outdoorM)}</span>
        </span>
      ) : (
        <span className="sn-meta__item">{t('allIndoor')}</span>
      )}
      {((profile === 'indoor' && set?.indoorSameAsFastest) || (profile === 'stepfree' && set?.stepFreeSameAsFastest)) && <span className="sn-meta__item" data-tone="muted">{t('sameAsFastest')}</span>}
    </p>
  );
}

function RouteQrHandoff() {
  const { t } = useT();
  const [open, setOpen] = useState(false);
  const routeFrom = useApp((s) => s.routeFrom);
  const routeTo = useApp((s) => s.routeTo);
  const profile = useApp((s) => s.profile);
  const hereNodeId = useApp((s) => s.hereNodeId);
  const fromMapPin = useApp((s) => s.fromMapPin);
  const activeBundleSlug = useApp((s) => s.activeBundleSlug);

  const handoff = useMemo(() => {
    if (!open) return null;
    const base =
      typeof location !== 'undefined' && location.host
        ? `https://${location.host}${location.pathname}`
        : 'https://nav.example.invalid/';
    const qp = new URLSearchParams();
    if (routeFrom && routeFrom !== 'here' && routeFrom !== 'map') {
      qp.set('poi', routeFrom);
    } else if (routeFrom === 'map' && fromMapPin?.nodeId != null) {
      qp.set('node', String(fromMapPin.nodeId));
    } else if (hereNodeId) {
      qp.set('node', String(hereNodeId));
    }
    if (routeTo && routeTo !== 'here' && routeTo !== 'map') {
      qp.set('to', routeTo);
    }
    if (profile) {
      qp.set('profile', profile);
    }
    if (activeBundleSlug) {
      qp.set('bundle', activeBundleSlug);
    }
    if (!qp.has('poi') && !qp.has('node')) return null;
    const url = `${base}?${qp.toString()}`;
    try {
      const matrix = encodeQr(url);
      if (!matrix) return null;
      const quiet = 2;
      return {
        url,
        size: matrix.size + quiet * 2,
        path: qrToSvgPath(matrix, quiet),
      };
    } catch {
      return null;
    }
  }, [open, routeFrom, routeTo, profile, hereNodeId, fromMapPin, activeBundleSlug]);

  return (
    <div className="sn-qr-handoff" data-testid="route-qr-handoff">
      <Button
        size="sm"
        variant={open ? 'tinted' : 'soft'}
        aria-expanded={open}
        data-testid="route-qr-toggle"
        onClick={() => setOpen((v) => !v)}
      >
        <QrCode size={15} strokeWidth={2.2} aria-hidden />
        <span>{t('sendToPhoneQr')}</span>
      </Button>
      {open && handoff && (
        <div className="sn-qr-card" role="region" aria-label={t('sendToPhoneQr')} data-testid="route-qr-popover">
          <svg
            className="sn-qr-card__svg"
            viewBox={`0 0 ${handoff.size} ${handoff.size}`}
            width={156}
            height={156}
            shapeRendering="crispEdges"
            role="img"
            aria-label={t('sendToPhoneQr')}
          >
            <rect width={handoff.size} height={handoff.size} fill="#ffffff" />
            <path d={handoff.path} fill="#111318" />
          </svg>
          <p className="sn-qr-card__hint m-0">{t('sendToPhoneQrHint')}</p>
        </div>
      )}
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
    const zOf = (id: string) => floorOf(station, id)?.zM ?? 0;
    let level = step.levelId;
    if (viewMode === '3d' && step.toLevelId && zOf(step.toLevelId) > zOf(level)) level = step.toLevelId;
    setActiveLevel(level);
    const pts = active.route.points.slice(a, b + 1);
    if (pts.length > 0) {
      const xs = pts.map((p) => p.x);
      const ys = pts.map((p) => p.y);
      const cx = (Math.min(...xs) + Math.max(...xs)) / 2;
      const cy = (Math.min(...ys) + Math.max(...ys)) / 2;
      const span = Math.max(46, Math.max(Math.max(...xs) - Math.min(...xs), Math.max(...ys) - Math.min(...ys)) * 1.5);
      knzRuntime.flyTo({ east: cx, north: cy, span_m: span });
    }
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
        <RouteQrHandoff />
      </div>
      <section>
        <h2 className="sn-sec__title px-4">{t('stepList')}</h2>
        <StepList steps={active.route.steps} current={-1} onStep={preview} />
      </section>
    </div>
  );
}
