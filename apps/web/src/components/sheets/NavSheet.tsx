import { ChevronLeft, ChevronRight, Pause, Play, TriangleAlert } from 'lucide-react';
import { toast } from 'sonner';
import { formatMetres } from '../../domain/format.ts';
import type { RouteStep } from '../../domain/guidance.ts';
import { useT } from '../../i18n/index.ts';
import { ROUTE_COLOR, useActiveRoute } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';
import { Button } from '../ui/Button.tsx';
import { IconButton } from '../ui/IconButton.tsx';
import { RerouteNotice } from './RerouteNotice.tsx';
import { StepList } from './StepList.tsx';

export function NavHeader() {
  const { t, locale } = useT();
  const active = useActiveRoute();
  const stepIndex = useApp((s) => s.stepIndex);
  const playing = useApp((s) => s.playing);
  const { setStep, setPlaying, endNav } = useApp.getState();
  if (!active) return null;
  const { steps, cumulative } = active.route;
  const last = steps.length - 1;
  const i = Math.min(stepIndex, last);
  const arrived = i === last;
  const total = cumulative[cumulative.length - 1] || 1;
  const done = cumulative[steps[i].ptRange[0]];
  const remainingS = steps.slice(i).reduce((s, x) => s + x.seconds, 0);
  const minutes = Math.max(1, Math.round(remainingS / 60));
  const eta = new Date(Date.now() + remainingS * 1000);
  const etaText = `${eta.getHours()}:${String(eta.getMinutes()).padStart(2, '0')}`;

  return (
    <div className="px-4 pb-3.5">
      <div className="flex items-baseline gap-2.5">
        <span className="sn-bigtime sn-sign" style={{ color: arrived ? 'var(--sn-color-ok)' : undefined }}>
          {arrived ? t('arrived') : locale === 'ja' ? `${t('remaining')} ${minutes}分` : `${minutes} min`}
        </span>
        {!arrived && (
          <span className="sn-sub sn-sign">
            {formatMetres(total - done)} · {locale === 'ja' ? `${etaText} 着` : `arrive ${etaText}`}
          </span>
        )}
        <span className="sn-sub sn-sign ml-auto">
          {i}/{last}
        </span>
      </div>
      <div className="sn-progress mt-2.5" role="progressbar" aria-valuemin={0} aria-valuemax={last} aria-valuenow={i} aria-label={t('stepList')}>
        <i style={{ transform: `scaleX(${done / total})`, background: ROUTE_COLOR[active.tone].css, transition: 'transform 420ms var(--sn-ease-out)' }} />
      </div>
      <div className="flex items-center gap-2 mt-3.5" data-sheet-ignore>
        <Button variant="danger" onClick={endNav}>
          {t('end')}
        </Button>
        <IconButton label={t('prev')} variant="soft" className="sn-icon-btn--lg" disabled={i <= 1} style={{ opacity: i <= 1 ? 0.35 : 1 }} onClick={() => setStep(i - 1)}>
          <ChevronLeft size={24} strokeWidth={2.4} aria-hidden />
        </IconButton>
        <Button variant="soft" disabled={arrived} onClick={() => setPlaying(!playing)} aria-pressed={playing}>
          {playing ? <Pause size={17} strokeWidth={2.4} fill="currentColor" aria-hidden /> : <Play size={17} strokeWidth={2.4} fill="currentColor" aria-hidden />}
          {playing ? t('pause') : t('demoWalk')}
        </Button>
        <Button className="flex-1" disabled={arrived} onClick={() => setStep(i + 1)}>
          {t('next')}
          <ChevronRight size={20} strokeWidth={2.6} aria-hidden />
        </Button>
      </div>
    </div>
  );
}

export function NavBody() {
  const { t, locale } = useT();
  const active = useActiveRoute();
  const stepIndex = useApp((s) => s.stepIndex);
  const { setStep, rerouteAround, setAllowStairsPreview } = useApp.getState();
  if (!active) return null;

  const reroute = (step: RouteStep) => {
    rerouteAround(step.connectorId!, step.fromNodeId);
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
        <StepList steps={active.route.steps} current={stepIndex} onStep={(i) => setStep(Math.max(1, i))} onReroute={reroute} tone={active.tone} />
      </section>
    </div>
  );
}
