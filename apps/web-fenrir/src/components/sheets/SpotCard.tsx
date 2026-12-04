import type { CSSProperties, ReactNode } from 'react';
import { clock, formatWalk, lockerMark, zoneLabel } from '../../domain/format.ts';
import { canReserveNow, CROWD_LABEL, likeable, SPOT_COLOR, spotClass, spotIcon, takesReservations } from '../../domain/taxonomy.ts';
import type { Poi } from '../../domain/types.ts';
import { CrowdGlyph, Icon, LockerMark, type IconName } from '../../icons/Icon.tsx';
import { useT } from '../../i18n/index.ts';
import { floorShort, likesOf, spotName, useCostOf, useHasPosition } from '../../state/derived.ts';
import { MYSPOT_LIMIT, useApp } from '../../state/store.ts';
import { Button, CircleButton, Label } from '../ui/kit.tsx';

/** The category thumbnail: a tinted 40 px tile carrying the place's pictogram. */
export function SpotTile({ poi, size = 40 }: { poi: Poi; size?: number }) {
  const c = SPOT_COLOR[spotClass(poi)];
  return (
    <span className="tile" style={{ width: size, height: size, background: c.bg, color: c.fg }} aria-hidden="true">
      <Icon name={spotIcon(poi)} size={Math.round(size * 0.6)} />
    </span>
  );
}

/** "12分 · 1F 改札内 · 混雑度": walking time only when there is a position to measure from. */
export function AreaInfo({ poi, crowd = true }: { poi: Poi; crowd?: boolean }) {
  const { t, locale } = useT();
  const station = useApp((s) => s.station);
  const costOf = useCostOf();
  const hasPosition = useHasPosition();
  const cost = costOf(poi);
  return (
    <div className="areainfo">
      {hasPosition && Number.isFinite(cost) && (
        <span className="areainfo__walk">
          <Icon name="navi_fill" size={16} />
          <span className="num">{formatWalk(cost, locale)}</span>
        </span>
      )}
      <Label>
        {floorShort(station, poi.levelId)} {t(zoneLabel(poi))}
      </Label>
      {crowd && poi.crowd != null && (
        <span className="areainfo__crowd" title={t(CROWD_LABEL[poi.crowd])}>
          <span>{t('crowd')}</span>
          <CrowdGlyph level={poi.crowd} />
          <span className="areainfo__crowdlabel" data-level={poi.crowd}>
            {t(CROWD_LABEL[poi.crowd])}
          </span>
        </span>
      )}
    </div>
  );
}

/** Inline locker strip: one mark per size class. */
export function LockerStrip({ poi }: { poi: Poi }) {
  const { t } = useT();
  if (!poi.locker) return null;
  const word = { ok: 'lockerOk', few: 'lockerFew', full: 'lockerFull', unknown: 'lockerUnknown' } as const;
  return (
    <div className="strip">
      <Label variant="secondary">{t('availability')}</Label>
      <ul className="strip__items">
        {poi.locker.rows.map((r) => {
          const mark = lockerMark(r);
          return (
            <li key={r.size} className="strip__item" aria-label={`${r.size} ${t(word[mark])}`}>
              <span className="num">{r.size}</span>
              {mark === 'unknown' ? <span className="strip__unknown">{t('lockerUnknownShort')}</span> : <LockerMark state={mark} />}
            </li>
          );
        })}
      </ul>
    </div>
  );
}

const RESTROOM: { key: 'men' | 'women' | 'accessible' | 'diaper' | 'ostomate'; icon: IconName; color: string }[] = [
  { key: 'men', icon: 'man', color: 'var(--spot-toilet-man)' },
  { key: 'women', icon: 'woman', color: 'var(--spot-toilet-woman)' },
  { key: 'accessible', icon: 'wheel_chair', color: 'var(--spot-facility)' },
  { key: 'diaper', icon: 'baby', color: 'var(--spot-priority-facility)' },
  { key: 'ostomate', icon: 'ostomate', color: 'var(--spot-facility)' },
];

/** The five restroom pictograms; what a block lacks stays in place, greyed out. */
export function RestroomStrip({ poi, labelled = false }: { poi: Poi; labelled?: boolean }) {
  const { t } = useT();
  if (!poi.restroom) return null;
  return (
    <ul className="wc" data-labelled={labelled}>
      {RESTROOM.map((r) => {
        const has = poi.restroom![r.key];
        return (
          <li key={r.key} className="wc__item" data-off={!has} style={{ '--wc': r.color } as CSSProperties} aria-label={`${t(`wc_${r.key}`)}${has ? '' : ` — ${t('notAvailable')}`}`}>
            <Icon name={r.icon} size={labelled ? 24 : 20} />
            {labelled && <span>{t(`wc_${r.key}`)}</span>}
          </li>
        );
      })}
    </ul>
  );
}

/** ★ toggle shared by cards and details: saving asks for a name first. */
export function useMySpotToggle() {
  const { t } = useT();
  return (poi: Poi) => {
    const s = useApp.getState();
    if (s.saved.includes(poi.id)) {
      s.removeSpot(poi.id);
      s.showToast(t('mySpotRemoved'));
    } else if (s.saved.length >= MYSPOT_LIMIT) s.openDialog({ kind: 'myspot-limit' });
    else s.openDialog({ kind: 'myspot-add', poiId: poi.id });
  };
}

export function useShare() {
  const { t } = useT();
  return async (title: string) => {
    const url = location.href;
    try {
      if (navigator.share) await navigator.share({ title, url });
      else {
        await navigator.clipboard.writeText(`${title}\n${url}`);
        useApp.getState().showToast(t('linkCopied'));
      }
    } catch (err) {
      // a dismissed share sheet is not an error worth reporting
      if ((err as Error)?.name !== 'AbortError') useApp.getState().showToast(t('shareFailed'));
    }
  };
}

export function LikeButton({ poi, size = 'm' }: { poi: Poi; size?: 'm' | 's' }) {
  const { t } = useT();
  const liked = useApp((s) => s.liked);
  const on = liked.includes(poi.id);
  return (
    <button type="button" className="like" data-size={size} data-on={on} aria-pressed={on} aria-label={t('like')} onClick={() => useApp.getState().toggleLike(poi.id)}>
      <Icon name={on ? 'thumb_up_fill' : 'thumb_up'} size={size === 'm' ? 20 : 16} />
      <span className="num">{likesOf(poi, liked)}</span>
    </button>
  );
}

export function ReserveButton({ poi, size = 's' }: { poi: Poi; size?: 's' | 'm' }) {
  const { t } = useT();
  const lockerReserve = !!poi.locker?.reservable;
  if (!lockerReserve && !takesReservations(poi)) return null;
  const ok = lockerReserve ? poi.locker!.rows.some((r) => (r.free ?? 0) > 0) : canReserveNow(poi);
  return (
    <Button variant="secondary" size={size} iconRight="open_in_new" disabled={!ok} onClick={() => useApp.getState().openDialog({ kind: 'external', title: t('reserve') })}>
      {t('reserve')}
    </Button>
  );
}

/** One row of the spot list (Ver.002): name, where it is, what it offers, what you can do. */
export function SpotCard({ poi, footer }: { poi: Poi; footer?: ReactNode }) {
  const { t, locale } = useT();
  const saved = useApp((s) => s.saved);
  const savedNames = useApp((s) => s.savedNames);
  const toggleSpot = useMySpotToggle();
  const share = useShare();
  const { selectPoi, planRoute, openDialog } = useApp.getState();
  const isSaved = saved.includes(poi.id);
  const name = spotName(poi, savedNames, locale);

  return (
    <li className="spot">
      <div className="spot__head">
        <button type="button" className="spot__main" onClick={() => selectPoi(poi.id)}>
          <SpotTile poi={poi} />
          <span className="spot__text">
            <span className="spot__name">{name}</span>
            {name !== poi.name[locale] && <span className="spot__orig">{poi.name[locale]}</span>}
          </span>
        </button>
        <CircleButton
          size={32}
          icon={isSaved ? 'myspot_fill' : 'myspot'}
          tone={isSaved ? 'myspot' : undefined}
          label={t(isSaved ? 'mySpotRemove' : 'mySpotAdd')}
          aria-pressed={isSaved}
          onClick={() => toggleSpot(poi)}
        />
      </div>
      <AreaInfo poi={poi} />
      {poi.hours && (
        <p className="spot__hours">
          {poi.hours.allDay ? t('firstToLast') : `${clock(poi.hours.open, locale)}〜${clock(poi.hours.close, locale)}`}
          {poi.kind && <span> · {t(poi.kind)}</span>}
        </p>
      )}
      {poi.tags && poi.tags.length > 0 && (
        <div className="spot__tags">
          {poi.tags.slice(0, 3).map((tag) => (
            <Label key={tag.en} variant="brand">
              {t(tag)}
            </Label>
          ))}
        </div>
      )}
      <LockerStrip poi={poi} />
      {poi.restroom && <RestroomStrip poi={poi} />}
      <div className="spot__actions">
        <Button size="s" icon="route" onClick={() => planRoute(poi.id)}>
          {t('route')}
        </Button>
        <ReserveButton poi={poi} />
        {(poi.category === 'food' || poi.category === 'shop') && (
          <Button variant="secondary" size="s" onClick={() => openDialog({ kind: 'external', title: 'WEB' })}>
            WEB
          </Button>
        )}
        {likeable(poi) && <LikeButton poi={poi} size="s" />}
        <CircleButton size={32} icon="share" label={t('share')} onClick={() => void share(name)} />
        {footer}
      </div>
    </li>
  );
}
