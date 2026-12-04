import type { CSSProperties } from 'react';
import { clock, yen } from '../../domain/format.ts';
import { likeable, SPOT_COLOR, spotClass, spotIcon } from '../../domain/taxonomy.ts';
import type { Poi } from '../../domain/types.ts';
import { Icon } from '../../icons/Icon.tsx';
import { useT } from '../../i18n/index.ts';
import { floorShort, spotName } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';
import { Button, CircleButton, Label } from '../ui/kit.tsx';
import { SheetTitle } from './CategoriesSheet.tsx';
import { AreaInfo, LikeButton, ReserveButton, RestroomStrip, useMySpotToggle, useShare } from './SpotCard.tsx';

function usePoi(): Poi | null {
  const station = useApp((s) => s.station);
  const id = useApp((s) => s.selectedPoiId);
  return station.pois.find((p) => p.id === id) ?? null;
}

export function DetailHeader() {
  const { locale } = useT();
  const poi = usePoi();
  const savedNames = useApp((s) => s.savedNames);
  const fromList = useApp((s) => s.detailFromList);
  const { closeDetail, goHome } = useApp.getState();
  if (!poi) return null;
  return <SheetTitle title={spotName(poi, savedNames, locale)} onBack={fromList ? closeDetail : undefined} onClose={goHome} />;
}

/** The detail's picture slot, drawn rather than photographed: the place's own pictogram on its tint. */
function Artwork({ poi }: { poi: Poi }) {
  const c = SPOT_COLOR[spotClass(poi)];
  const icon = spotIcon(poi);
  return (
    <div className="detail__art" style={{ '--art-bg': c.bg, '--art-fg': c.fg } as CSSProperties} aria-hidden="true">
      <span className="detail__artrow">
        {[0, 1, 2, 3, 4, 5, 6].map((i) => (
          <Icon key={i} name={icon} size={36} />
        ))}
      </span>
      <span className="detail__arthero">
        <Icon name={icon} size={56} />
      </span>
    </div>
  );
}

function LockerTable({ poi }: { poi: Poi }) {
  const { t } = useT();
  const { openDialog } = useApp.getState();
  const locker = poi.locker!;
  return (
    <section className="detail__section">
      <h3 className="detail__heading">{t('availability')}</h3>
      <ul className="lockers">
        {locker.rows.map((r) => (
          <li key={r.size} className="lockers__row">
            <span className="lockers__size num">{r.size}</span>
            <span className="lockers__price">
              <span className="lockers__yen">¥</span>
              <span className="num">{yen(r.priceYen).slice(1)}</span>
            </span>
            <span className="lockers__free">
              {r.free == null ? (
                <span className="lockers__unknown">{t('lockerUnknown')}</span>
              ) : (
                <span className="lockers__count">
                  <span>{t('free')}</span>
                  <b className="num" data-zero={r.free === 0}>
                    {r.free}
                  </b>
                  <span>{t('unitCount')}</span>
                </span>
              )}
              <Button
                variant="secondary"
                size="s"
                iconRight="open_in_new"
                disabled={!locker.reservable || !r.free}
                onClick={() => openDialog({ kind: 'external', title: `${t('reserve')} — ${r.size}` })}
              >
                {t('reserve')}
              </Button>
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}

function InfoCard({ rows, note }: { rows: [string, string][]; note?: string }) {
  if (!rows.length) return null;
  return (
    <dl className="infocard">
      {rows.map(([k, v]) => (
        <div key={k} className="infocard__row">
          <dt>{k}</dt>
          <dd>{v}</dd>
        </div>
      ))}
      {note && <p className="infocard__note">{note}</p>}
    </dl>
  );
}

export function DetailBody() {
  const { t, locale } = useT();
  const poi = usePoi();
  const station = useApp((s) => s.station);
  const saved = useApp((s) => s.saved);
  const savedNames = useApp((s) => s.savedNames);
  const blocked = useApp((s) => s.blocked);
  const toggleSpot = useMySpotToggle();
  const share = useShare();
  const { planRoute, openDialog } = useApp.getState();
  if (!poi) return null;

  const isSaved = saved.includes(poi.id);
  const name = spotName(poi, savedNames, locale);
  const line = poi.lineId ? station.lines.find((l) => l.id === poi.lineId) : null;
  const outOfService = !!poi.connectorId && blocked.includes(poi.connectorId);

  const rows: [string, string][] = [];
  if (poi.hours) rows.push([t('hours'), poi.hours.allDay ? t('firstToLast') : `${clock(poi.hours.open, locale)}〜${clock(poi.hours.close, locale)}`]);
  if (poi.locker) rows.push([t('payment'), t(poi.locker.payment)]);
  if (poi.counter) rows.push([t('fee'), `${yen(poi.counter.priceYen)} / ${t(poi.counter.unit)}`]);
  if (poi.seats) rows.push([t('seats'), locale === 'ja' ? `${poi.seats}席` : `${poi.seats}`]);
  if (poi.serves) rows.push([t('servesFloors'), poi.serves.map((id) => floorShort(station, id)).join(' · ')]);
  if (line) rows.push([t('line'), t(line.name)]);
  rows.push([t('category'), t(poi.kind)]);
  const note = poi.hours?.note ? t(poi.hours.note) : poi.counter?.note ? t(poi.counter.note) : poi.locker ? t('lockerNote') : undefined;

  return (
    <div className="detail">
      {name !== poi.name[locale] && <p className="detail__orig">{poi.name[locale]}</p>}
      <AreaInfo poi={poi} />
      {outOfService && (
        <p className="alert alert--danger" role="status">
          <Icon name="warning" size={20} />
          <span>{t('evOutNote')}</span>
        </p>
      )}

      <div className="detail__actions">
        <Button icon="route" className="detail__route" onClick={() => planRoute(poi.id)}>
          {t('route')}
        </Button>
        <CircleButton
          icon={isSaved ? 'myspot_fill' : 'myspot'}
          tone={isSaved ? 'myspot' : undefined}
          label={t(isSaved ? 'mySpotRemove' : 'mySpotAdd')}
          aria-pressed={isSaved}
          onClick={() => toggleSpot(poi)}
        />
        <CircleButton icon="share" label={t('share')} onClick={() => void share(name)} />
        {likeable(poi) && <LikeButton poi={poi} />}
        <ReserveButton poi={poi} size="m" />
      </div>
      {isSaved && (
        <button type="button" className="detail__rename" onClick={() => openDialog({ kind: 'myspot-rename', poiId: poi.id })}>
          <Icon name="edit" size={16} />
          {t('rename')}
        </button>
      )}

      {(poi.category === 'food' || poi.category === 'shop') && <Artwork poi={poi} />}

      {poi.tags && poi.tags.length > 0 && (
        <div className="spot__tags">
          {poi.tags.map((tag) => (
            <Label key={tag.en} variant="brand">
              {t(tag)}
            </Label>
          ))}
        </div>
      )}
      {poi.description && <p className="detail__desc">{t(poi.description)}</p>}

      {poi.locker && <LockerTable poi={poi} />}
      {poi.restroom && (
        <section className="detail__section">
          <h3 className="detail__heading">{t('facilities')}</h3>
          <RestroomStrip poi={poi} labelled />
        </section>
      )}

      <InfoCard rows={rows} note={note} />

      {poi.outsideStation && (
        <Button variant="secondary" size="m" iconRight="open_in_new" onClick={() => openDialog({ kind: 'external', title: t('openStreetMap') })}>
          {t('openStreetMap')}
        </Button>
      )}
    </div>
  );
}
