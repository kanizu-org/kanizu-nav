import { Icon } from '../../icons/Icon.tsx';
import { useT } from '../../i18n/index.ts';
import { HERE_NAME, mapPinName, spotName, useHasPosition } from '../../state/derived.ts';
import { useApp, type MapPin, type RouteEndpoint } from '../../state/store.ts';
import { IconButton } from '../ui/kit.tsx';
import { GoalPin, OriginChips } from '../sheets/RouteSheet.tsx';

/** Origin / destination card that takes the header's place while a route is on screen. */
export function NavCard() {
  const { t, locale } = useT();
  const station = useApp((s) => s.station);
  const routeFrom = useApp((s) => s.routeFrom);
  const routeTo = useApp((s) => s.routeTo);
  const fromMapPin = useApp((s) => s.fromMapPin);
  const toMapPin = useApp((s) => s.toMapPin);
  const mapPick = useApp((s) => s.mapPick);
  const savedNames = useApp((s) => s.savedNames);
  const hasPosition = useHasPosition();
  const { focusSearch, swapEndpoints } = useApp.getState();

  const nameOf = (ep: RouteEndpoint | null, pin: MapPin | null): string | null => {
    if (!ep) return null;
    if (ep === 'here') return hasPosition ? t(HERE_NAME) : null;
    if (ep === 'map') return pin ? t(mapPinName(station, pin.levelId)) : null;
    const poi = station.pois.find((p) => p.id === ep);
    return poi ? spotName(poi, savedNames, locale) : null;
  };
  const from = nameOf(routeFrom, fromMapPin);
  const to = nameOf(routeTo, toMapPin);
  const fromIsHere = routeFrom === 'here' && hasPosition;

  return (
    <>
      <div className="navcard">
        <div className="navcard__icons" aria-hidden="true">
          {fromIsHere ? <Icon name="navi_fill" className="navcard__here" /> : <span className="ring" />}
          <span className="navcard__dots" />
          <GoalPin />
        </div>
        <div className="navcard__rows">
          <button type="button" className="navcard__row" data-empty={!from} data-picking={mapPick === 'from'} onClick={() => focusSearch('from')}>
            {mapPick === 'from' ? t('tapMapOrigin') : (from ?? t('originPlaceholder'))}
          </button>
          <button type="button" className="navcard__row" data-empty={!to} data-picking={mapPick === 'to'} onClick={() => focusSearch('to')}>
            {mapPick === 'to' ? t('tapMapDest') : (to ?? t('destPlaceholder'))}
          </button>
        </div>
        <IconButton icon="swap" label={t('swap')} disabled={!from || !to} onClick={swapEndpoints} />
      </div>
      {!from && !mapPick && <OriginChips which="from" />}
    </>
  );
}
