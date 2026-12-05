import { Check, RotateCcw } from 'lucide-react';
import { useMemo } from 'react';
import { useT } from '../../i18n/index.ts';
import { openDemoBundle } from '../../knznav/open.ts';
import { floorShort } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';
import { Switch } from '../ui/Switch.tsx';

/**
 * 1-tap switcher for dynamically discovered local `.knznav` bundles + the clean-room synthetic demo station.
 * Renders nothing in production/CI builds where `/__demo-bundles/index.json` returns no bundles.
 */
export function StationSwitcher({ onSelect }: { onSelect?: () => void }) {
  const { t, locale } = useT();
  const demoBundles = useApp((s) => s.demoBundles);
  const activeBundleSlug = useApp((s) => s.activeBundleSlug);
  const station = useApp((s) => s.station);
  const loading = useApp((s) => s.loadingPackage);
  const { useSynthetic: switchToSynthetic } = useApp.getState();

  if (demoBundles.length === 0) return null;

  const isSynthetic = station.meta.source === 'synthetic';

  return (
    <div className="sn-station-switcher" role="group" aria-label={t('switchStation')}>
      <div className="sn-station-switcher__list">
        {demoBundles.map((b) => {
          const isActive =
            !isSynthetic &&
            (activeBundleSlug === b.slug || (Boolean(b.station_id) && station.meta.id === b.station_id));
          const displayName = b.name?.[locale] ?? b.slug;
          const floorText =
            b.floor_count != null
              ? locale === 'ja'
                ? `${b.floor_count}${t('floorCountUnit')}`
                : `${b.floor_count} ${t('floorCountUnit')}`
              : null;
          return (
            <button
              key={b.file}
              type="button"
              className="sn-station-opt"
              data-active={isActive}
              aria-pressed={isActive}
              disabled={loading}
              onClick={() => {
                onSelect?.();
                if (!isActive) void openDemoBundle(b.slug);
              }}
            >
              <span className="sn-station-opt__main">
                <span className="sn-station-opt__name sn-clamp-1">{displayName}</span>
                {floorText && <span className="sn-station-opt__meta sn-sign">{floorText}</span>}
              </span>
              {isActive && <Check size={16} strokeWidth={2.6} className="sn-station-opt__check" aria-hidden />}
            </button>
          );
        })}
        <button
          type="button"
          className="sn-station-opt"
          data-active={isSynthetic}
          aria-pressed={isSynthetic}
          disabled={loading}
          onClick={() => {
            onSelect?.();
            if (!isSynthetic) switchToSynthetic();
          }}
        >
          <span className="sn-station-opt__main">
            <span className="sn-station-opt__name sn-clamp-1">{t('syntheticStationDemo')}</span>
          </span>
          {isSynthetic && <Check size={16} strokeWidth={2.6} className="sn-station-opt__check" aria-hidden />}
        </button>
      </div>
    </div>
  );
}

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
