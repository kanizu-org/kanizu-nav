import { Check, Clock, CornerUpRight, ExternalLink, Globe, MapPin, Pencil, Phone, Share, Star, X } from 'lucide-react';
import { useEffect, useMemo, useRef, useState } from 'react';
import { toast } from 'sonner';
import { isDevBuild } from '../../data/aboutContent.ts';
import { extractLockerPaymentMethods, lockerBankStatus, type LockerBankStatus } from '../../data/lockerTelemetry.ts';
import { BADGE_LABEL, PLACE_CONTENT_COPY, storeSections } from '../../data/placeContent.ts';
import { formatStoreTag, isStepFreeTag, matchStoreProfile, type StoreProfile } from '../../data/storePages.ts';
import { clock, formatWalk, lockerFree, lockerMark, openState, yen } from '../../domain/format.ts';
import { baysLabel, lockerDetail, LOCKER_BAYS_TITLE, LOCKER_SIZE_LABEL, totalBaysLabel, type LockerBaysBlock } from '../../domain/lockerBays.ts';
import type { Lang, LockerInfo, Poi } from '../../domain/types.ts';
import { Picto } from '../../icons/index.tsx';
import { pickL10n, secondaryJa, useT } from '../../i18n/index.ts';
import { CROWD_LABEL, type StrKey } from '../../i18n/strings.ts';
import { floorShort, mapPinName, useCostOf, useHasPosition, useSavedSpots } from '../../state/derived.ts';
import { MAX_SPOT_NAME_LEN, MY_SPOTS_LIMIT_MESSAGE, sanitizeSpotName } from '../../state/mySpots.ts';
import { useApp } from '../../state/store.ts';
import { Button } from '../ui/Button.tsx';
import { IconButton } from '../ui/IconButton.tsx';
import { CrowdIndicator, FloorTag, Pill } from '../ui/Pill.tsx';
import { Switch } from '../ui/Switch.tsx';
import { AmenityRow, DemoBadge, MARK_LABEL, MarkGlyph, MarkLegend } from './Facility.tsx';
import { PoiBadge } from './PoiRow.tsx';
import { useStoreHeroSrc } from './useStoreHero.ts';

function useSelected(): Poi | undefined {
  return useApp((s) => (s.selectedPoiId ? s.station.pois.find((p) => p.id === s.selectedPoiId) : undefined));
}

function useMatchedStore(poi: Poi | undefined): StoreProfile | undefined {
  const storeProfiles = useApp((s) => s.storeProfiles);
  return useMemo(() => (poi ? matchStoreProfile(poi, storeProfiles) : undefined), [poi, storeProfiles]);
}

export function useSelectedStoreProfile(): StoreProfile | undefined {
  const poi = useSelected();
  return useMatchedStore(poi);
}

/** A locker bank's state as one toned phrase in the facts line: "空きあり 36" / "残りわずか 3" / "満車". */
const LOCKER_STATUS: Record<LockerBankStatus, { label: StrKey; tone: 'ok' | 'warn' | 'danger' | 'muted' }> = {
  available: { label: 'lockerStatusAvailable', tone: 'ok' },
  few: { label: 'lockerStatusFew', tone: 'warn' },
  full: { label: 'lockerStatusFull', tone: 'danger' },
  unknown: { label: 'lockerStatusUnknown', tone: 'muted' },
};

function StoreHero({
  poi,
  store,
  badge,
  closeLabel,
  onClose,
}: {
  poi: Poi;
  store: StoreProfile;
  badge: string | undefined;
  closeLabel: string;
  onClose(): void;
}) {
  const src = useStoreHeroSrc(store);
  const imgRef = useRef<HTMLImageElement>(null);
  const [loaded, setLoaded] = useState(false);
  const [errored, setErrored] = useState(false);

  useEffect(() => {
    setErrored(false);
    const el = imgRef.current;
    setLoaded(Boolean(src && el && el.complete && el.naturalWidth > 0));
  }, [src]);

  const showImg = Boolean(src && !errored);

  return (
    <div className="sn-store-hero aspect-[16/9] max-h-[210px] w-full">
      {showImg ? (
        <img
          ref={imgRef}
          src={src}
          alt=""
          className="sn-store-hero__img w-full h-full object-cover"
          data-loaded={loaded}
          onLoad={() => setLoaded(true)}
          onError={() => setErrored(true)}
        />
      ) : (
        <div className="sn-store-hero__fallback" aria-hidden="true">
          <PoiBadge poi={poi} size={52} surface="map" />
        </div>
      )}
      <div className="sn-store-hero__scrim" aria-hidden="true" />
      {badge && <span className="sn-store-hero__badge">{badge}</span>}
      <IconButton label={closeLabel} className="sn-icon-btn--sm sn-store-hero__close" onClick={onClose}>
        <X size={18} strokeWidth={2.4} aria-hidden />
      </IconButton>
    </div>
  );
}

/**
 * A store's title: the profile's Japanese or English name, except that a
 * Chinese or Korean reader gets the package's own translation when it has one
 * (a name that is not just the English stand-in).
 */
function storeDisplayName(store: StoreProfile, poi: Poi, lang: Lang): string {
  if (lang === 'ja' && store.display_name_ja) return store.display_name_ja;
  if (lang === 'en' && store.display_name_en) return store.display_name_en;
  const localized = poi.name[lang];
  if (lang !== 'ja' && lang !== 'en' && localized && localized !== poi.name.en) return localized;
  return store.display_name_en ?? pickL10n(poi.name, lang);
}

export function DetailHeader() {
  const { t, locale, lang } = useT();
  const poi = useSelected();
  const selectedMapPoint = useApp((s) => s.selectedMapPoint);
  const store = useMatchedStore(poi);
  const station = useApp((s) => s.station);
  const savedSpots = useSavedSpots();
  const savedSpot = useMemo(() => {
    if (poi) return savedSpots.find((r) => r.poi?.id === poi.id)?.spot;
    if (selectedMapPoint) {
      return savedSpots.find(
        (r) =>
          (selectedMapPoint.savedSpotId && r.spot.id === selectedMapPoint.savedSpotId) ||
          (r.spot.poiId === null &&
            r.resolvedLevelId === selectedMapPoint.levelId &&
            Math.hypot(r.eastM - selectedMapPoint.x, r.northM - selectedMapPoint.y) < 0.5),
      )?.spot;
    }
    return undefined;
  }, [poi, selectedMapPoint, savedSpots]);
  const isSaved = Boolean(savedSpot);
  const alias = savedSpot?.name;
  const reservation = useApp((s) => (poi ? s.reservations[poi.id] : undefined));
  const blocked = useApp((s) => (poi?.connectorId ? s.blocked.includes(poi.connectorId) : false));
  const { back, planRoute, setProfile, toggleSavePoi, toggleSavePoint, renameMySpot, openSearch, setDetent } = useApp.getState();
  const costOf = useCostOf();
  const hasPosition = useHasPosition();
  const [renaming, setRenaming] = useState(false);
  const [draft, setDraft] = useState('');

  useEffect(() => {
    setRenaming(false);
  }, [poi?.id, selectedMapPoint?.savedSpotId, selectedMapPoint?.x, selectedMapPoint?.y]);

  if (!poi && selectedMapPoint) {
    const title = savedSpot?.name ?? pickL10n(mapPinName(station, selectedMapPoint.levelId, selectedMapPoint.name), lang);
    const floorLabel = floorShort(station, selectedMapPoint.levelId);
    const commitPointRename = () => {
      if (!savedSpot) return;
      const clean = sanitizeSpotName(draft);
      if (clean) {
        renameMySpot(savedSpot.id, clean);
        toast(t('renamedToast'));
      }
      setRenaming(false);
    };
    return (
      <div className="sn-detail-header px-4 pb-3.5 sn-swap">
        <div className="sn-detail-head">
          <span
            className="flex items-center justify-center rounded-xl"
            style={{ width: 44, height: 44, background: isSaved ? 'color-mix(in srgb, var(--sn-color-star) 18%, transparent)' : 'var(--sn-color-brand-soft)' }}
            aria-hidden="true"
          >
            {isSaved ? (
              <Star size={22} strokeWidth={2.2} fill="var(--sn-color-star)" color="var(--sn-color-star)" />
            ) : (
              <MapPin size={22} strokeWidth={2.2} color="var(--sn-color-brand)" />
            )}
          </span>
          <div className="min-w-0">
            <h1 className="sn-h1 sn-clamp-2">{title}</h1>
            <p className="sn-sub m-0 mt-0.5">{t('mapPoint')}</p>
          </div>
          <IconButton label={t('close')} variant="soft" className="sn-icon-btn--sm" onClick={back}>
            <X size={18} strokeWidth={2.4} aria-hidden />
          </IconButton>

          <div className="sn-meta">
            {floorLabel && <FloorTag>{floorLabel}</FloorTag>}
          </div>
          {isSaved && !renaming && (
            <div className="sn-detail-head__extra">
              <button
                type="button"
                className="sn-link"
                onClick={() => {
                  setDraft(savedSpot?.name ?? title);
                  setRenaming(true);
                }}
              >
                <Pencil size={12} strokeWidth={2.4} aria-hidden />
                {t('rename')}
              </button>
            </div>
          )}
        </div>

        {isSaved && renaming && (
          <div className="flex items-center gap-1.5 mt-2.5" data-sheet-ignore>
            <input
              className="sn-rename-input flex-1"
              type="text"
              value={draft}
              maxLength={MAX_SPOT_NAME_LEN}
              autoFocus
              placeholder={t('renamePlaceholder')}
              aria-label={t('rename')}
              enterKeyHint="done"
              autoCapitalize="off"
              autoCorrect="off"
              onFocus={() => setDetent('full')}
              onChange={(e) => setDraft(Array.from(e.target.value).slice(0, MAX_SPOT_NAME_LEN).join(''))}
              onKeyDown={(e) => {
                if (e.key === 'Enter') commitPointRename();
                if (e.key === 'Escape') setRenaming(false);
              }}
            />
            <IconButton label={t('done')} variant="soft" className="sn-icon-btn--sm" onClick={commitPointRename}>
              <Check size={17} strokeWidth={2.5} color="var(--sn-color-brand)" aria-hidden />
            </IconButton>
            <IconButton label={t('cancel')} variant="soft" className="sn-icon-btn--sm" onClick={() => setRenaming(false)}>
              <X size={17} strokeWidth={2.3} aria-hidden />
            </IconButton>
          </div>
        )}

        <div className="grid gap-2 mt-3.5">
          <div className="flex items-center gap-2">
            <Button
              className="flex-1"
              onClick={() => {
                useApp.setState({ toMapPin: { ...selectedMapPoint, name: title } });
                planRoute('map');
              }}
            >
              <CornerUpRight size={19} strokeWidth={2.6} aria-hidden />
              {t('routeHere')}
            </Button>
            <IconButton
              label={isSaved ? t('saved') : t('save')}
              variant="soft"
              className="sn-icon-btn--lg"
              aria-pressed={isSaved}
              data-on={isSaved}
              onClick={() => {
                const res = toggleSavePoint({ ...selectedMapPoint, name: title });
                if (res.status === 'limit_reached') {
                  toast(pickL10n(MY_SPOTS_LIMIT_MESSAGE, lang));
                  return;
                }
                if (res.status === 'removed') setRenaming(false);
                toast(res.status === 'removed' ? t('removedToast') : t('savedToast'));
              }}
            >
              <Star size={20} strokeWidth={2.2} fill={isSaved ? 'currentColor' : 'none'} aria-hidden />
            </IconButton>
          </div>
          <Button
            variant="soft"
            block
            onClick={() => {
              useApp.setState({
                routeFrom: 'map',
                fromMapPin: { ...selectedMapPoint, name: title },
                routeTo: null,
                toMapPin: null,
              });
              openSearch('to');
            }}
          >
            {t('startHere')}
          </Button>
        </div>
      </div>
    );
  }

  if (!poi) return null;
  const cost = costOf(poi);
  const open = openState(poi.hours);
  const { bays, demo } = lockerDetail(poi, isDevBuild());
  const isLocker = bays != null || demo != null;
  const rawFree = lockerFree(demo ?? undefined);
  const heldRow = reservation && demo ? demo.rows.find((r) => r.size === reservation) : undefined;
  const free = rawFree == null ? null : Math.max(0, rawFree - (heldRow && heldRow.free != null && heldRow.free > 0 ? 1 : 0));
  const bankStatus = demo ? lockerBankStatus(demo, reservation) : null;

  const displayName = store ? storeDisplayName(store, poi, lang) : pickL10n(poi.name, lang);
  const signage = secondaryJa(poi.name, lang);
  const signageJa = signage !== displayName ? signage : undefined;

  const share = async () => {
    const url = `${location.origin}${location.pathname}?poi=${poi.id}`;
    try {
      if (navigator.share) await navigator.share({ title: displayName, url });
      else {
        await navigator.clipboard.writeText(url);
        toast(t('shareCopied'));
      }
    } catch {
      /* the share sheet was dismissed */
    }
  };

  const commitRename = () => {
    if (!savedSpot) return;
    const clean = sanitizeSpotName(draft);
    if (clean) {
      renameMySpot(savedSpot.id, clean);
      toast(t('renamedToast'));
    }
    setRenaming(false);
  };

  // The photo-led header only when there is a photo; otherwise the plain one below.
  if (store && storeSections(store).hero) {
    const badge = locale === 'ja' ? (store.category_badge_ja ?? store.category_badge) : store.category_badge;
    const building = locale === 'ja' ? (store.building_label_ja ?? store.building_label) : store.building_label;
    const floorLabel = store.floor_label || floorShort(station, poi.levelId);
    const routeDisabled = hasPosition && !Number.isFinite(cost);

    return (
      <div className="sn-store-header sn-swap">
        <StoreHero key={store.hero_image ?? 'none'} poi={poi} store={store} badge={badge} closeLabel={t('close')} onClose={back} />

        <div className="px-4 pt-3.5 pb-3.5">
          <div className="min-w-0">
            <h1 className="sn-h1 sn-clamp-2">{alias ?? displayName}</h1>
            {signageJa && !alias && (
              <p lang="ja" className="sn-signage-ja m-0 mt-0.5" data-testid="signage-ja">
                {signageJa}
              </p>
            )}
            {alias && alias !== displayName && <p className="sn-sub m-0 mt-0.5">{displayName}</p>}
          </div>

          {isSaved && renaming && (
            <div className="flex items-center gap-1.5 mt-2.5" data-sheet-ignore>
              <input
                className="sn-rename-input flex-1"
                type="text"
                value={draft}
                maxLength={MAX_SPOT_NAME_LEN}
                autoFocus
                placeholder={t('renamePlaceholder')}
                aria-label={t('rename')}
                enterKeyHint="done"
                autoCapitalize="off"
                autoCorrect="off"
                onFocus={() => setDetent('full')}
                onChange={(e) => setDraft(Array.from(e.target.value).slice(0, MAX_SPOT_NAME_LEN).join(''))}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') commitRename();
                  if (e.key === 'Escape') setRenaming(false);
                }}
              />
              <IconButton label={t('done')} variant="soft" className="sn-icon-btn--sm" onClick={commitRename}>
                <Check size={17} strokeWidth={2.5} color="var(--sn-color-brand)" aria-hidden />
              </IconButton>
              <IconButton label={t('cancel')} variant="soft" className="sn-icon-btn--sm" onClick={() => setRenaming(false)}>
                <X size={17} strokeWidth={2.3} aria-hidden />
              </IconButton>
            </div>
          )}

          {/* one line of facts in one treatment; only the open state takes a colour */}
          <div className="sn-meta">
            {floorLabel && <FloorTag>{floorLabel}</FloorTag>}
            <span className="sn-meta__item">{poi.zone === 'paid' ? t('paid') : t('unpaid')}</span>
            {building && <span className="sn-meta__item">{building}</span>}
            {open && !open.allDay && (
              <span className="sn-meta__item" data-tone={open.open ? 'ok' : 'muted'}>
                {open.open ? t('openNow') : t('closedNow')}
              </span>
            )}
            {store.hours ? (
              <span className="sn-meta__item sn-sign">
                <Clock size={12} strokeWidth={2.3} color="var(--sn-color-ink-3)" aria-hidden />
                {store.hours}
              </span>
            ) : (
              open &&
              !open.allDay && (
                <span className="sn-meta__item" data-tone={open.open ? 'ok' : 'muted'}>
                  {t(open.label)}
                </span>
              )
            )}
          </div>

          {isSaved && !renaming && (
            <div className="flex items-center gap-3 mt-1.5">
              <button
                type="button"
                className="sn-link"
                onClick={() => {
                  setDraft(alias ?? displayName);
                  setRenaming(true);
                }}
              >
                <Pencil size={12} strokeWidth={2.4} aria-hidden />
                {t('rename')}
              </button>
            </div>
          )}

          <div className="grid gap-2 mt-3.5">
            <div className="flex items-center gap-2">
              <Button
                className="flex-1"
                onClick={() => {
                  setProfile('fastest');
                  planRoute(poi.id);
                }}
                disabled={routeDisabled}
              >
                <CornerUpRight size={19} strokeWidth={2.6} aria-hidden />
                {t('routeHere')}
                {hasPosition && Number.isFinite(cost) && <span className="sn-sign sn-btn__aside">{formatWalk(cost, lang)}</span>}
              </Button>
              <IconButton
                label={isSaved ? t('saved') : t('save')}
                variant="soft"
                className="sn-icon-btn--lg"
                aria-pressed={isSaved}
                data-on={isSaved}
                onClick={() => {
                  const res = toggleSavePoi(poi.id);
                  if (res.status === 'limit_reached') {
                    toast(pickL10n(MY_SPOTS_LIMIT_MESSAGE, lang));
                    return;
                  }
                  if (res.status === 'removed') setRenaming(false);
                  toast(res.status === 'removed' ? t('removedToast') : t('savedToast'));
                }}
              >
                <Star size={20} strokeWidth={2.2} fill={isSaved ? 'currentColor' : 'none'} aria-hidden />
              </IconButton>
              <IconButton label={t('share')} variant="soft" className="sn-icon-btn--lg" onClick={share}>
                <Share size={19} strokeWidth={2.2} aria-hidden />
              </IconButton>
            </div>

            <button
              type="button"
              className="sn-btn sn-btn--stepfree sn-btn--block"
              disabled={routeDisabled}
              onClick={() => {
                setProfile('stepfree');
                planRoute(poi.id);
              }}
            >
              <Picto name="toilet-accessible" size={18} />
              <span>{t('stepFreeRoute')}</span>
            </button>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="sn-detail-header px-4 pb-3.5 sn-swap">
      {/* pictogram, then one text column: title, kind and the facts line share its left edge */}
      <div className="sn-detail-head">
        <PoiBadge poi={poi} size={44} surface="map" />
        <div className="min-w-0">
          <h1 className="sn-h1 sn-clamp-2">{alias ?? pickL10n(poi.name, lang)}</h1>
          {/* What the physical sign in front of the visitor says, in Japanese glyphs. */}
          {signage && !alias && (
            <p lang="ja" className="sn-signage-ja m-0 mt-0.5" data-testid="signage-ja">
              {signage}
            </p>
          )}
          <p className="sn-sub m-0 mt-0.5">
            {alias && alias !== pickL10n(poi.name, lang) ? `${pickL10n(poi.name, lang)} · ` : ''}
            {t(poi.kind)}
          </p>
        </div>
        <IconButton label={t('close')} variant="soft" className="sn-icon-btn--sm" onClick={back}>
          <X size={18} strokeWidth={2.4} aria-hidden />
        </IconButton>

        {/* where it is, in the order a person asks: which floor → which side of the gates → is it usable */}
        <div className="sn-meta">
          <FloorTag>{floorShort(station, poi.levelId)}</FloorTag>
          <span className="sn-meta__item">{poi.zone === 'paid' ? t('paid') : t('unpaid')}</span>
          {open && !open.allDay && (
            <span className="sn-meta__item" data-tone={open.open ? 'ok' : 'muted'}>
              {t(open.label)}
            </span>
          )}
          {bankStatus && (
            <span className="sn-meta__item sn-locker-status-meta" data-tone={LOCKER_STATUS[bankStatus].tone}>
              <DemoBadge />
              {t(LOCKER_STATUS[bankStatus].label)}
              {free != null && free > 0 && <span className="sn-sign">{free}</span>}
            </span>
          )}
          {poi.icOnly && <span className="sn-meta__item">{t('icOnly')}</span>}
          {poi.accessible && (
            <span className="sn-meta__item" data-tone="stepfree">
              <Picto name="toilet-accessible" size={14} />
              {t('filterAccessible')}
            </span>
          )}
        </div>
        {(blocked || (isSaved && !renaming)) && (
          <div className="sn-detail-head__extra">
            {blocked && <Pill tone="danger">{t('outOfService')}</Pill>}
            {isSaved && !renaming && (
              <button
                type="button"
                className="sn-link"
                onClick={() => {
                  setDraft(alias ?? pickL10n(poi.name, lang));
                  setRenaming(true);
                }}
              >
                <Pencil size={12} strokeWidth={2.4} aria-hidden />
                {t('rename')}
              </button>
            )}
          </div>
        )}
      </div>

      {isSaved && renaming && (
        <div className="flex items-center gap-1.5 mt-2.5" data-sheet-ignore>
          <input
            className="sn-rename-input flex-1"
            type="text"
            value={draft}
            maxLength={MAX_SPOT_NAME_LEN}
            autoFocus
            placeholder={t('renamePlaceholder')}
            aria-label={t('rename')}
            enterKeyHint="done"
            autoCapitalize="off"
            autoCorrect="off"
            onFocus={() => setDetent('full')}
            onChange={(e) => setDraft(Array.from(e.target.value).slice(0, MAX_SPOT_NAME_LEN).join(''))}
            onKeyDown={(e) => {
              if (e.key === 'Enter') commitRename();
              if (e.key === 'Escape') setRenaming(false);
            }}
          />
          <IconButton label={t('done')} variant="soft" className="sn-icon-btn--sm" onClick={commitRename}>
            <Check size={17} strokeWidth={2.5} color="var(--sn-color-brand)" aria-hidden />
          </IconButton>
          <IconButton label={t('cancel')} variant="soft" className="sn-icon-btn--sm" onClick={() => setRenaming(false)}>
            <X size={17} strokeWidth={2.3} aria-hidden />
          </IconButton>
        </div>
      )}


      <div className="grid gap-2 mt-3.5">
        <div className="flex items-center gap-2">
          <Button
            className="flex-1"
            onClick={() => {
              if (isLocker) setProfile('fastest');
              planRoute(poi.id);
            }}
            disabled={hasPosition && !Number.isFinite(cost)}
          >
            <CornerUpRight size={19} strokeWidth={2.6} aria-hidden />
            {isLocker ? t('routeHere') : t('goHere')}
            {hasPosition && Number.isFinite(cost) && <span className="sn-sign sn-btn__aside">{formatWalk(cost, lang)}</span>}
          </Button>
          <IconButton
            label={isSaved ? t('saved') : t('save')}
            variant="soft"
            className="sn-icon-btn--lg"
            aria-pressed={isSaved}
            data-on={isSaved}
            onClick={() => {
              const res = toggleSavePoi(poi.id);
              if (res.status === 'limit_reached') {
                toast(pickL10n(MY_SPOTS_LIMIT_MESSAGE, lang));
                return;
              }
              if (res.status === 'removed') setRenaming(false);
              toast(res.status === 'removed' ? t('removedToast') : t('savedToast'));
            }}
          >
            <Star size={20} strokeWidth={2.2} fill={isSaved ? 'currentColor' : 'none'} aria-hidden />
          </IconButton>
          <IconButton label={t('share')} variant="soft" className="sn-icon-btn--lg" onClick={share}>
            <Share size={19} strokeWidth={2.2} aria-hidden />
          </IconButton>
        </div>
        {isLocker && (
          <button
            type="button"
            className="sn-btn sn-btn--stepfree sn-btn--block"
            disabled={hasPosition && !Number.isFinite(cost)}
            onClick={() => {
              setProfile('stepfree');
              planRoute(poi.id);
            }}
          >
            <Picto name="toilet-accessible" size={18} />
            <span>{t('stepFreeRoute')}</span>
          </button>
        )}
      </div>
    </div>
  );
}

/** Bays by size: package facts, shown in every build. */
function LockerBaysSection({ block }: { block: LockerBaysBlock }) {
  const { lang } = useT();
  return (
    <section className="px-4" data-testid="detail-locker-bays">
      <h2 className="sn-sec__title">
        {LOCKER_BAYS_TITLE[lang]}
        <span className="sn-sign">{totalBaysLabel(block.total, lang)}</span>
      </h2>
      <div className="sn-locker">
        {block.rows.map((r) => (
          <div key={r.size} className="sn-locker__row">
            <span className="sn-locker__size sn-sign">{r.size}</span>
            <span className="sn-locker__spec">
              <span className="sn-row__title">{LOCKER_SIZE_LABEL[r.size][lang]}</span>
            </span>
            <span className="sn-locker__state sn-sign">{baysLabel(r.bays, lang)}</span>
          </div>
        ))}
      </div>
    </section>
  );
}

/** Simulated sizes, prices and availability: dev builds only, every row badged as demo data. */
function LockerTable({ poi, locker }: { poi: Poi; locker: LockerInfo }) {
  const { t, locale } = useT();
  const reservation = useApp((s) => s.reservations[poi.id]);
  const setReservation = useApp((s) => s.setReservation);
  const paymentBadges = extractLockerPaymentMethods(locker, locale);
  return (
    <section className="px-4">
      <h2 className="sn-sec__title">
        {t('lockerSizes')}
        <DemoBadge />
      </h2>
      <div className="sn-locker">
        {locker.rows.map((r) => {
          const held = reservation === r.size;
          const mark = lockerMark(r, held ? 1 : 0);
          const free = r.free == null ? null : Math.max(0, r.free - (held ? 1 : 0));
          return (
            <div key={r.size} className="sn-locker__row">
              <span className="sn-locker__size sn-sign">{r.size}</span>
              <span className="sn-locker__spec">
                <DemoBadge />
                <span className="sn-row__title sn-sign">{yen(r.priceYen)}</span>
                <span className="sn-sub sn-sign">{r.dimsCm} cm</span>
              </span>
              <span className="sn-locker__state" data-mark={mark}>
                {mark !== 'unknown' && <MarkGlyph mark={mark} />}
                {free == null || free === 0 ? (
                  <span>{t(MARK_LABEL[mark])}</span>
                ) : (
                  <span className="sn-sign">
                    <b>{free}</b>
                    <small>/{r.total}</small>
                    <span className="sr-only">{t(MARK_LABEL[mark])}</span>
                  </span>
                )}
              </span>
              {locker.reservable && (
                <Button
                  size="sm"
                  variant={held ? 'primary' : 'tinted'}
                  disabled={!held && !free}
                  aria-pressed={held}
                  onClick={() => {
                    setReservation(poi.id, held ? null : r.size);
                    toast(held ? t('reserveCancelled') : `${r.size}${t('reservedToast')}`);
                  }}
                >
                  {held ? t('reserved') : t('reserve')}
                </Button>
              )}
            </div>
          );
        })}
      </div>
      <MarkLegend />
      {paymentBadges.length > 0 && (
        <div className="sn-locker-payments mt-3">
          <span className="sn-locker-payments__label">{t('paymentMethods')}</span>
          <ul className="sn-store-tags">
            {paymentBadges.map((method) => (
              <li key={method} className="sn-store-tag">
                <span>{formatStoreTag(method, locale)}</span>
              </li>
            ))}
          </ul>
        </div>
      )}
      <p className="sn-sub mt-2 mb-0">{locker.reservable ? t('reservableNote') : t('notReservable')}</p>
    </section>
  );
}

export function DetailBody() {
  const { t, locale, lang } = useT();
  const poi = useSelected();
  const store = useMatchedStore(poi);
  const station = useApp((s) => s.station);
  const blocked = useApp((s) => (poi?.connectorId ? s.blocked.includes(poi.connectorId) : false));
  const toggleBlocked = useApp((s) => s.toggleBlocked);
  if (!poi) return null;
  const line = poi.lineId ? station.lines.find((l) => l.id === poi.lineId) : undefined;
  const locker = lockerDetail(poi, isDevBuild());
  const open = openState(poi.hours);

  if (store) {
    const sections = storeSections(store);
    const desc = store.description ?? (locale === 'ja' ? store.description_ja : store.description_en);
    const building = locale === 'ja' ? (store.building_label_ja ?? store.building_label) : store.building_label;
    const floorName = t(station.floors.find((f) => f.levelId === poi.levelId)?.name ?? { ja: '', en: '' });

    return (
      <div className="grid gap-5 pt-1">
        {(sections.summary || sections.description) && (
          <section className="px-4">
            <h2 className="sn-sec__title">{t('about')}</h2>
            {store.summary && <p className="sn-store-desc m-0 font-semibold">{store.summary}</p>}
            {desc && <p className={`sn-store-desc m-0${store.summary ? ' mt-1.5' : ''}`}>{desc}</p>}
          </section>
        )}

        {sections.badges && (
          <section className="px-4">
            <h2 className="sn-sec__title">{t('features')}</h2>
            <ul className="sn-store-tags" data-testid="content-badges">
              {store.badges?.map((badge) => (
                <li key={badge} className="sn-store-tag" data-tone={badge === 'wheelchair' ? 'stepfree' : undefined}>
                  {badge === 'wheelchair' && <Picto name="toilet-accessible" size={13} />}
                  <span>{BADGE_LABEL[badge][lang]}</span>
                </li>
              ))}
              {store.tags?.map((tag) => {
                const sf = isStepFreeTag(tag);
                return (
                  <li key={tag} className="sn-store-tag" data-tone={sf ? 'stepfree' : undefined}>
                    {sf && <Picto name="toilet-accessible" size={13} />}
                    <span>{formatStoreTag(tag, locale)}</span>
                  </li>
                );
              })}
            </ul>
          </section>
        )}

        {poi.crowd != null && (
          <section className="px-4">
            <h2 className="sn-sec__title">
              {t('crowd')}
              <span>{t('crowdUpdated')}</span>
            </h2>
            <div className="flex items-baseline gap-3">
              <CrowdIndicator level={poi.crowd} label={t(CROWD_LABEL[poi.crowd])} className="sn-crowd--lead" />
              {poi.seats != null && (
                <span className="sn-sub">
                  <span className="sn-sign">{poi.seats}</span> {t('seats')}
                </span>
              )}
            </div>
          </section>
        )}

        <section className="px-4">
          <dl className="sn-kv m-0">
            <dt>{t('floor')}</dt>
            <dd>
              {floorName || store.floor_label} · {poi.zone === 'paid' ? t('paid') : t('unpaid')}
            </dd>
            {building && (
              <>
                <dt>{t('building')}</dt>
                <dd>{building}</dd>
              </>
            )}
            {(store.hours || (poi.hours && !poi.counter)) && (
              <>
                <dt>{t('hours')}</dt>
                <dd className="sn-sign">
                  {store.hours
                    ? store.hours
                    : open?.allDay
                      ? t('firstToLast')
                      : `${clock(poi.hours!.open, lang)} – ${clock(poi.hours!.close, lang)}`}
                  {poi.hours?.note && <span className="sn-sub"> · {t(poi.hours.note)}</span>}
                </dd>
              </>
            )}
            {store.phone && (
              <>
                <dt>{PLACE_CONTENT_COPY.call[lang]}</dt>
                <dd>
                  <a className="sn-link" href={`tel:${store.phone.replace(/[^\d+]/g, '')}`}>
                    <Phone size={12} strokeWidth={2.4} aria-hidden />
                    {store.phone}
                  </a>
                </dd>
              </>
            )}
            {store.url && (
              <>
                <dt>{PLACE_CONTENT_COPY.website[lang]}</dt>
                <dd>
                  <a className="sn-link" href={store.url} target="_blank" rel="noopener noreferrer">
                    <Globe size={12} strokeWidth={2.4} aria-hidden />
                    {new URL(store.url).host}
                  </a>
                </dd>
              </>
            )}
          </dl>
          <div className="grid gap-2 mt-4">
            <div className="flex items-center gap-2">
              <Button
                variant="soft"
                className="flex-1"
                onClick={() => {
                  useApp.setState({ routeFrom: poi.id, routeTo: null });
                  useApp.getState().openSearch('to');
                }}
              >
                {t('startHere')}
              </Button>
              <Button
                variant="soft"
                className="flex-1"
                onClick={() => {
                  useApp.getState().teleportHere(poi.nodeId);
                  toast(t('teleportedToast'));
                }}
              >
                <MapPin size={15} strokeWidth={2.3} aria-hidden />
                {t('teleportHere')}
              </Button>
            </div>
            {poi.outsideStation && (
              <Button variant="soft" block onClick={() => toast(t('externalMapToast'))}>
                <ExternalLink size={16} strokeWidth={2.3} aria-hidden />
                {t('openExternalMap')}
              </Button>
            )}
          </div>
        </section>
      </div>
    );
  }

  return (
    <div className="grid gap-5">
      {poi.restroom && (
        <section className="px-4">
          <h2 className="sn-sec__title">{t('amenities')}</h2>
          <AmenityRow amenities={poi.restroom} />
        </section>
      )}

      {locker.bays && <LockerBaysSection block={locker.bays} />}
      {locker.demo && <LockerTable poi={poi} locker={locker.demo} />}

      {poi.counter && poi.hours && (
        <section className="px-4">
          <h2 className="sn-sec__title">{t('staffedCounter')}</h2>
          <dl className="sn-kv m-0">
            <dt>{t('hours')}</dt>
            <dd className="sn-sign">
              {clock(poi.hours.open, lang)} – {clock(poi.hours.close, lang)}
            </dd>
            <dt>{t('counterFee')}</dt>
            <dd>
              <span className="sn-sign">{yen(poi.counter.priceYen)}</span> · {t(poi.counter.unit)}
            </dd>
          </dl>
          {poi.counter.note && <p className="sn-sub mt-2 mb-0">{t(poi.counter.note)}</p>}
        </section>
      )}

      {poi.crowd != null && (
        <section className="px-4">
          <h2 className="sn-sec__title">
            {t('crowd')}
            <span>{t('crowdUpdated')}</span>
          </h2>
          <div className="flex items-baseline gap-3">
            <CrowdIndicator level={poi.crowd} label={t(CROWD_LABEL[poi.crowd])} className="sn-crowd--lead" />
            {poi.seats != null && (
              <span className="sn-sub">
                <span className="sn-sign">{poi.seats}</span> {t('seats')}
              </span>
            )}
          </div>
        </section>
      )}

      {poi.category === 'elevator' && poi.connectorId && (
        <section className="px-4">
          <h2 className="sn-sec__title">{t('facilityStatus')}</h2>
          <div className="sn-statusline">
            <span className="sn-status-dot" data-tone={blocked ? 'danger' : 'ok'} aria-hidden="true" />
            <div className="flex-1 min-w-0">
              <div className="sn-row__title">{blocked ? t('outOfService') : t('inService')}</div>
              <div className="sn-sub">
                {t('serves')}: <span className="sn-sign">{poi.serves?.map((id) => floorShort(station, id)).join(' · ')}</span>
              </div>
            </div>
            {/* discreet ops hook: lets a demo take this lift out of service from where it stands */}
            <span className="sn-sub">{t('opsDemoShort')}</span>
            <Switch checked={blocked} onChange={() => toggleBlocked(poi.connectorId!)} label={`${poi.connectorId} ${t('outOfService')}`} />
          </div>
        </section>
      )}

      {poi.icOnly && (
        <section className="px-4">
          <div className="sn-notice">
            <Picto name="gate-ic" size={22} />
            <span>{t('icOnlyNote')}</span>
          </div>
        </section>
      )}

      {poi.description && (
        <section className="px-4">
          <h2 className="sn-sec__title">{t('about')}</h2>
          <p className="m-0" style={{ font: 'var(--sn-text-body)' }}>
            {t(poi.description)}
          </p>
        </section>
      )}

      {poi.tags && poi.tags.length > 0 && (
        <section className="px-4">
          <p className="sn-sub m-0">{poi.tags.map((tag) => t(tag)).join(' · ')}</p>
        </section>
      )}

      <section className="px-4">
        <dl className="sn-kv m-0">
          {line && (
            <>
              <dt>{t('line')}</dt>
              <dd className="flex items-center gap-2">
                <span className="sn-linemark sn-sign" style={{ background: line.color }}>
                  {line.symbol}
                </span>
                {pickL10n(line.name, lang)}
              </dd>
            </>
          )}
          <dt>{t('floor')}</dt>
          <dd>
            {t(station.floors.find((f) => f.levelId === poi.levelId)?.name ?? { ja: '', en: '' })} · {poi.zone === 'paid' ? t('paid') : t('unpaid')}
          </dd>
          {poi.hours && !poi.counter && (
            <>
              <dt>{t('hours')}</dt>
              <dd className="sn-sign">
                {open?.allDay ? t('firstToLast') : `${clock(poi.hours.open, lang)} – ${clock(poi.hours.close, lang)}`}
                {poi.hours.note && <span className="sn-sub">· {t(poi.hours.note)}</span>}
              </dd>
            </>
          )}
        </dl>
        <div className="grid gap-2 mt-4">
          <div className="flex items-center gap-2">
            <Button
              variant="soft"
              className="flex-1"
              onClick={() => {
                useApp.setState({ routeFrom: poi.id, routeTo: null });
                useApp.getState().openSearch('to');
              }}
            >
              {t('startHere')}
            </Button>
            <Button
              variant="soft"
              className="flex-1"
              onClick={() => {
                useApp.getState().teleportHere(poi.nodeId);
                toast(t('teleportedToast'));
              }}
            >
              <MapPin size={15} strokeWidth={2.3} aria-hidden />
              {t('teleportHere')}
            </Button>
          </div>
          {poi.outsideStation && (
            <Button
              variant="soft"
              block
              onClick={() => toast(t('externalMapToast'))}
            >
              <ExternalLink size={16} strokeWidth={2.3} aria-hidden />
              {t('openExternalMap')}
            </Button>
          )}
        </div>
      </section>
    </div>
  );
}
