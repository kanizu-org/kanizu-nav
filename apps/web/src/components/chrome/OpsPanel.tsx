import { RotateCcw } from 'lucide-react';
import { useMemo } from 'react';
import { useT } from '../../i18n/index.ts';
import { floorShort } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';
import { Switch } from '../ui/Switch.tsx';

/** Elevators and which of them are out of service right now. */
export function useElevatorStatus() {
  const station = useApp((s) => s.station);
  const blocked = useApp((s) => s.blocked);
  return useMemo(() => {
    const elevators = station.pois.filter((p) => p.category === 'elevator' && p.connectorId);
    return { elevators, down: elevators.filter((p) => blocked.includes(p.connectorId!)) };
  }, [station, blocked]);
}

/**
 * The operations demo: take an elevator out of service, or drop the position fix, and
 * watch the rest of the app respond. Shared by the mobile popover, the sidebar and the menu.
 */
export function OpsPanel() {
  const { t } = useT();
  const station = useApp((s) => s.station);
  const blocked = useApp((s) => s.blocked);
  const positionAvailable = useApp((s) => s.positionAvailable);
  const { toggleBlocked, resetDemo, setPositionAvailable } = useApp.getState();
  const { elevators } = useElevatorStatus();
  const dirty = blocked.length > 0 || !positionAvailable;

  return (
    <div className="sn-ops">
      <p className="sn-sub m-0">{t('opsHint')}</p>
      <div>
        {elevators.map((p) => {
          const out = blocked.includes(p.connectorId!);
          return (
            <div key={p.id} className="sn-opsrow">
              <span className="sn-status-dot" data-tone={out ? 'danger' : 'ok'} aria-hidden="true" />
              <span className="flex-1 min-w-0">
                <span className="sn-row__title sn-sign block">{p.connectorId}</span>
                <span className="sn-sub">
                  <span className="sn-sign">{p.serves?.map((id) => floorShort(station, id)).join(' · ')}</span> · {out ? t('outOfService') : t('inService')}
                </span>
              </span>
              <Switch checked={out} onChange={() => toggleBlocked(p.connectorId!)} label={`${p.connectorId} ${t('outOfService')}`} />
            </div>
          );
        })}
        <div className="sn-opsrow">
          <span className="sn-status-dot" data-tone={positionAvailable ? 'ok' : 'warn'} aria-hidden="true" />
          <span className="flex-1 min-w-0">
            <span className="sn-row__title block">{t('gps')}</span>
            <span className="sn-sub">{positionAvailable ? t('gpsOn') : t('gpsOff')}</span>
          </span>
          <Switch tone="ok" checked={positionAvailable} onChange={setPositionAvailable} label={t('gps')} />
        </div>
      </div>
      {dirty && (
        <button type="button" className="sn-link" onClick={resetDemo}>
          <RotateCcw size={13} strokeWidth={2.4} aria-hidden />
          {t('resetDemo')}
        </button>
      )}
    </div>
  );
}
