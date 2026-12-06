import { Map as MapIcon, Navigation, SlidersHorizontal, TriangleAlert } from 'lucide-react';
import { useSyncExternalStore } from 'react';
import { toast } from 'sonner';
import { formatMetres } from '../../domain/format.ts';
import type { GuidedRoute, RouteStep } from '../../domain/guidance.ts';
import { useT } from '../../i18n/index.ts';
import { ROUTE_COLOR, useActiveRoute } from '../../state/derived.ts';
import {
  cancelPendingOffRoute,
  emitNavProgress,
  navState,
  remainingAtProgress,
  subscribeNavProgress,
} from '../../state/nav.ts';
import { useApp } from '../../state/store.ts';
import { Button } from '../ui/Button.tsx';
import { RerouteNotice } from './RerouteNotice.tsx';
import { StepList } from './StepList.tsx';

function useLiveNavProgress(): number {
  return useSyncExternalStore(
    subscribeNavProgress,
    () => navState.progress,
    () => 0,
  );
}

function jumpToStep(route: GuidedRoute, stepIdx: number) {
  cancelPendingOffRoute();
  const clamped = Math.max(1, Math.min(stepIdx, route.steps.length - 1));
  navState.easeTarget = route.cumulative[route.steps[clamped].ptRange[0]] ?? 0;
  useApp.setState({ stepIndex: clamped, playing: false, follow: true, navOverview: false });
  emitNavProgress();
}

export function NavHeader() {
  const { t, locale } = useT();
  const active = useActiveRoute();
  const stepIndex = useApp((s) => s.stepIndex);
  const follow = useApp((s) => s.follow);
  const headingUp = useApp((s) => s.headingUp);
  const navOverview = useApp((s) => s.navOverview);
  const { setNavOverview, endNav, clearRoute } = useApp.getState();
  const liveProgress = useLiveNavProgress();

  if (!active) return null;
  const { steps, cumulative } = active.route;
  const last = steps.length - 1;
  const i = Math.min(stepIndex, last);
  const total = Math.max(0.1, cumulative[cumulative.length - 1] ?? 1);
  const progress = Math.min(total, Math.max(0, liveProgress));
  const { remainingM, remainingS, arrived: progressArrived } = remainingAtProgress(active.route, progress);
  const arrived = i === last || progressArrived;
  const pct = arrived ? 100 : Math.min(100, Math.max(0, (progress / total) * 100));
  const minutes = remainingS < 60 ? 0 : Math.max(1, Math.round(remainingS / 60));
  const eta = new Date(Date.now() + remainingS * 1000);
  const etaText = `${eta.getHours()}:${String(eta.getMinutes()).padStart(2, '0')}`;

  const remainingLabel = arrived
    ? t('arrivedShort')
    : minutes === 0
      ? t('lessThanMin')
      : locale === 'ja'
        ? `${t('remaining')} ${minutes}分`
        : `${minutes} min`;

  const followingHeadingUp = follow && headingUp && !navOverview;

  return (
    <div className="px-4 pb-3.5">
      <div className="flex items-baseline gap-2.5">
        <span className="sn-bigtime sn-sign" style={{ color: arrived ? 'var(--sn-color-ok)' : undefined }}>
          {remainingLabel}
        </span>
        {!arrived && (
          <span className="sn-sub sn-sign">
            {formatMetres(remainingM)} · {locale === 'ja' ? `${etaText} 着` : `arrive ${etaText}`}
          </span>
        )}
      </div>

      <div
        className="sn-nav-progress mt-2.5"
        role="progressbar"
        aria-label={t('routeProgress')}
        aria-valuemin={0}
        aria-valuemax={Math.round(total)}
        aria-valuenow={Math.round(arrived ? total : progress)}
      >
        <div
          className="sn-nav-progress__fill"
          style={{
            width: `${pct.toFixed(2)}%`,
            background: ROUTE_COLOR[active.tone].css,
          }}
        />
      </div>

      <div className="flex items-center gap-2.5 mt-3" data-sheet-ignore>
        {arrived ? (
          <Button variant="primary" className="flex-1" onClick={clearRoute}>
            {t('done')}
          </Button>
        ) : (
          <Button
            variant={followingHeadingUp ? 'soft' : 'tinted'}
            className="flex-1"
            onClick={() => setNavOverview(followingHeadingUp)}
          >
            {followingHeadingUp ? (
              <>
                <MapIcon size={17} strokeWidth={2.2} aria-hidden />
                {t('overview')}
              </>
            ) : (
              <>
                <Navigation size={17} strokeWidth={2.2} aria-hidden />
                {t('headingUp')}
              </>
            )}
          </Button>
        )}
        <Button variant="danger" className="min-w-[88px]" onClick={endNav}>
          {t('end')}
        </Button>
      </div>
    </div>
  );
}

export function NavBody() {
  const { t, locale } = useT();
  const active = useActiveRoute();
  const stepIndex = useApp((s) => s.stepIndex);
  const { rerouteAround, setAllowStairsPreview } = useApp.getState();

  if (!active) return null;

  const reroute = (step: RouteStep) => {
    const prevElevators = active.route.summary.connectors
      .filter((c) => c.kind === 'elevator' && c.connectorId)
      .map((c) => c.connectorId!);
    rerouteAround(step.connectorId!, step.fromNodeId, prevElevators);
    toast(locale === 'ja' ? `${step.connectorId} を避けて再検索しました` : `Rerouting around ${step.connectorId}`);
  };

  return (
    <div className="grid gap-2">
      <div className="px-4 grid gap-2 empty:hidden">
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
      </div>

      <section>
        <h2 className="sn-sec__title px-4 mt-1">{t('stepList')}</h2>
        <StepList
          steps={active.route.steps}
          current={stepIndex}
          onStep={(i) => jumpToStep(active.route, Math.max(1, i))}
          onReroute={reroute}
          tone={active.tone}
        />
      </section>

      <div className="px-4 pt-1 pb-2">
        <Button variant="soft" size="sm" block onClick={() => useApp.getState().setMenuOpen(true)}>
          <SlidersHorizontal size={15} strokeWidth={2.2} aria-hidden />
          {t('demoControls')}
        </Button>
      </div>
    </div>
  );
}
