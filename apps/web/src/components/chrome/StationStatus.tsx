import { Check } from 'lucide-react';
import { useMemo } from 'react';
import { useT } from '../../i18n/index.ts';
import { openDemoBundle, openSyntheticStation } from '../../knznav/open.ts';
import { useApp } from '../../state/store.ts';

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
              if (!isSynthetic) void openSyntheticStation({ silent: true });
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
    const elevators = station.elevators;
    return { elevators, down: elevators.filter((e) => blocked.includes(e.assetId)) };
  }, [station, blocked]);
}
