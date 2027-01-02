import { useT } from '../../i18n/index.ts';
import { useJourney, type JourneyState } from '../../state/journey.ts';
import { useWorld } from '../../state/world.ts';
import type { Transit } from '../../wasm/transit.ts';
import { Button } from '../ui/Button.tsx';
import { Car, DataAge } from './JourneyPlanSheet.tsx';
import { LineStrip } from './LineStrip.tsx';

const headings = {
  walk_to_train: 'journeyWalk',
  on_platform: 'journeyPlatform',
  confirm_boarding: 'journeyBoard',
  riding: 'journeyRiding',
  confirm_alighting: 'journeyAlight',
  walk_to_goal: 'journeyExit',
  done: 'done',
} as const;

export function RideSheet({ state, transit }: { state: JourneyState; transit: Transit }) {
  const { t } = useT();
  const { notice, via, instruction, trains, paused, simulated } = useJourney();
  const following = useWorld((s) => s.snapshot?.following_train);
  const { phase, prompt } = state;
  const service = phase.service ?? phase.offer;
  const arriving = notice?.kind === 'approaching';
  const label = state.snapshot.car?.label ?? state.advice?.one?.label;
  if (phase.kind === 'needs_help')
    return (
      <strong role="alert">{t(phase.reason === 'no_step_free_exit' && state.snapshot.car ? 'journeyHelp' : 'journeyStaff')}</strong>
    );
  if (prompt?.kind === 'confirm_location')
    return (
      <>
        <strong role="alert">{t('journeyRestore')}</strong>
        {prompt.at === 'train' ? (
          <Button onClick={() => transit.event('located_on_train')}>{t('journeyOn')}</Button>
        ) : (
          <Button onClick={() => transit.event('located', { side: prompt.at, place: { node_id: 100 } })}>
            {t('journeyEntrance')}
          </Button>
        )}
      </>
    );
  return (
    <>
      <div aria-live="polite" aria-atomic="true">
        <h3 className="text-lg font-bold">{t(headings[phase.kind as keyof typeof headings])}</h3>
        {service && (
          <p>
            {service.train_number} · <Car label={label} />{' '}
            <DataAge train={trains.find((d) => d.railway === service.railway && d.train_number === service.train_number)} />
          </p>
        )}
      </div>
      {notice?.kind === 'car_changed' && <p role="alert">{notice.reason === 'avoids_outage' ? t('journeyChange') : t(notice.text)}</p>}
      {phase.service && (
        <>
          <LineStrip />
          <div className="sn-sub">{t('journeyEstimate')}</div>
        </>
      )}
      {arriving && phase.kind === 'riding' && <strong role="alert">{t('journeyAlert')}</strong>}
      {(phase.kind === 'walk_to_train' || phase.kind === 'walk_to_goal') && (
        <div role="status">
          {instruction && t(instruction)} · {via.join(' → ')}
        </div>
      )}
      {prompt?.kind === 'next_service' && (
        <Button onClick={() => transit.event('choose', { service: prompt.service })}>
          {t('journeyLater')} · {prompt.service?.train_number} <Car label={prompt.car} />
        </Button>
      )}
      {phase.kind === 'confirm_boarding' && (
        <Button onClick={() => transit.event('im_on', { car: label ? 'as_advised' : 'unknown' })}>{t('journeyOn')}</Button>
      )}
      {phase.kind === 'confirm_alighting' && <Button onClick={() => transit.event('im_off')}>{t('journeyOff')}</Button>}
      {phase.offer && (
        <Button variant="soft" onClick={() => transit.event('missed_it')}>
          {t('journeyMissed')}
        </Button>
      )}
      {phase.kind === 'riding' && (
        <>
          {!arriving && !following && <Button onClick={() => transit.follow()}>{t('journeyFollow')}</Button>}
          <div className="flex flex-wrap gap-2">
            <Button variant="soft" onClick={() => transit.event('wrong_train')}>
              {t('journeyWrong')}
            </Button>
            {!arriving && (
              <Button variant="soft" onClick={() => transit.event('not_on_after_all')}>
                {t('journeyNotOn')}
              </Button>
            )}
          </div>
        </>
      )}
      {simulated && phase.kind !== 'done' && (
        <fieldset className="flex flex-wrap gap-2 border-t pt-2">
          <legend className="sn-sub">{t('journeyDemoControls')}</legend>
          <Button size="sm" variant="soft" onClick={() => transit.advance(60000)}>
            {t('journeySkip')}
          </Button>
          {phase.kind === 'walk_to_train' && (
            <Button size="sm" variant="soft" aria-pressed={paused} onClick={() => transit.pause()}>
              {t(paused ? 'resume' : 'pause')}
            </Button>
          )}
          {(phase.offer || phase.kind === 'riding') && (
            <>
              <Button size="sm" variant="soft" onClick={() => transit.outage(['ev-b'])}>
                {t('journeyOut')}
              </Button>
              <Button size="sm" variant="soft" onClick={() => transit.outage(['ev-b', 'ev-a'])}>
                {t('journeyBoth')}
              </Button>
            </>
          )}
        </fieldset>
      )}
    </>
  );
}
