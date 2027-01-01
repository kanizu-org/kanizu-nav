import { useEffect, useRef } from 'react';
import { LABEL_MARKER } from '../../../../../crates/knz-ffi/web/knz-web.js';
import { formatStr, useT } from '../../i18n/index.ts';
import { clock } from '../../lib/clock.ts';
import { useJourney, type CarLabel, type Train } from '../../state/journey.ts';
import { useStationPair } from '../../state/world.ts';
import { knzRuntime } from '../../wasm/runtime.ts';
import { Button } from '../ui/Button.tsx';
import { RideSheet } from './RideSheet.tsx';

export function Car({ label }: { label?: CarLabel }) {
  const { lang } = useT();
  if (!label) return null;
  return (
    <strong>
      {'number' in label
        ? formatStr('journeyCar', lang, { n: label.number })
        : formatStr('journeyOrdinal', lang, { n: label.from_front.nth })}
    </strong>
  );
}

export function DataAge({ train, scheduled }: { train?: Train; scheduled?: boolean }) {
  const { t, lang } = useT();
  const simulated = useJourney((s) => s.simulated);
  return (
    <span className="sn-sub">
      {simulated && t('worldDemo')}{' '}
      {scheduled || !train?.observed_at_unix_ms
        ? t('journeyScheduled')
        : formatStr('journeyAge', lang, { n: Math.max(0, Math.floor((clock.now() - train.observed_at_unix_ms) / 1000)) })}
    </span>
  );
}

export function DoorPin() {
  const pin = useRef<HTMLDivElement>(null);
  const state = useJourney((s) => s.state);
  useEffect(
    () =>
      knzRuntime.subscribeFrame((frame) => {
        if (!pin.current) return;
        const marker = frame.labels.slice(0, frame.labelCount).find((l) => l.flags & LABEL_MARKER && l.labelId === 2);
        pin.current.hidden = !marker;
        if (marker) pin.current.style.transform = `translate(${marker.x}px, ${marker.y}px) translate(-50%, -100%)`;
      }),
    [],
  );
  return (
    <div ref={pin} hidden className="absolute top-0 left-0 pointer-events-none rounded-lg bg-blue-700 text-white px-2 py-1 text-sm">
      <Car label={state?.snapshot.car?.label ?? state?.advice?.one?.label} />
    </div>
  );
}

export function JourneyPlanSheet() {
  const { t, lang } = useT();
  const { from, to } = useStationPair();
  const { state, trains, busy, error } = useJourney();
  const world = knzRuntime.world;
  const transit = world?.transit;
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    if (state?.phase.kind) heading.current?.focus({ preventScroll: true });
  }, [state?.phase.kind]);
  if (!world || !transit || !from || !to) return null;
  const offers = state?.offers;
  const planning = state?.phase.kind === 'planning' && state.prompt?.kind !== 'confirm_location';
  const profile = state?.snapshot.plan.profile;
  return (
    <section className="flex flex-col gap-3 p-4" data-sheet-ignore data-phase={state?.phase.kind}>
      <div className="flex items-center justify-between gap-2">
        <h2 tabIndex={-1} ref={heading} className="sn-sec__title m-0">
          {t(world.info(from)!.name)} → {t(world.info(to)!.name)}
        </h2>
        <Button variant="soft" size="sm" disabled={busy} onClick={() => transit.end()}>
          {t('end')}
        </Button>
      </div>
      {busy && <div role="status">{t('loadingStation')}</div>}
      {error && <div role="alert">{t('worldUnavailable')}</div>}
      {!!state?.unconfirmed_lifts.length && <div role="status">{t('journeyUnconfirmed')}</div>}
      {planning && (
        <>
          <div role="group" className="flex gap-2" aria-label={t('journeyPlan')}>
            {(['step_free', 'fastest'] as const).map((p) => (
              <Button
                key={p}
                aria-pressed={profile === p}
                disabled={busy}
                variant={profile === p ? 'primary' : 'soft'}
                onClick={() => transit.plan(from, to, p)}
              >
                {t(p === 'step_free' ? 'journeyStepFree' : 'journeyFastest')}
              </Button>
            ))}
          </div>
          <strong role="status">{t(offers?.offers.length ? 'journeyPlan' : 'journeyEmpty')}</strong>
          {[...(offers?.offers ?? []), ...(offers?.too_tight ?? [])].map((o) => (
            <button
              type="button"
              key={o.key.train_number}
              className="sn-row text-left disabled:opacity-70"
              data-service={o.key.train_number}
              disabled={busy || !o.catch.catchable}
              onClick={() => transit.event('choose', { service: o.key })}
            >
              <div className="flex-1">
                <b>
                  {o.key.train_number} ·{' '}
                  {new Date(o.estimated_departure_a).toLocaleTimeString(lang, {
                    timeZone: 'Asia/Tokyo',
                    hour: '2-digit',
                    minute: '2-digit',
                    hourCycle: 'h23',
                  })}
                </b>
                <div>
                  <DataAge
                    train={trains.find((d) => d.train_number === o.key.train_number)}
                    scheduled={o.live === 'timetable_fallback'}
                  />
                </div>
              </div>
              <div>
                <Car label={o.car.advice.one?.label} />
                <div className="sn-sub">{t(o.catch.catchable ? 'journeyEnough' : 'journeyTight')}</div>
                <div className="sn-sub">{formatStr('journeySlack', lang, { n: Math.floor(o.catch.slack_ms / 1000) })}</div>
              </div>
            </button>
          ))}
        </>
      )}
      {state && !planning && <RideSheet state={state} transit={transit} />}
      <p className="sn-sub m-0">{t('journeyCredit')}</p>
    </section>
  );
}
