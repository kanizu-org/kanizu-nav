import { Accessibility, Check, Clock, ExternalLink, Navigation, Pencil, Share2, Star, X } from 'lucide-react';
import { useState } from 'react';
import { toast } from 'sonner';
import { clock, formatWalk, lockerFree, openState, yen } from '../../domain/format.ts';
import type { LockerRow, LockerSize, Poi } from '../../domain/types.ts';
import { useT } from '../../i18n/index.ts';
import { CROWD_LABEL } from '../../i18n/strings.ts';
import { floorShort, useCostOf } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';
import { Button } from '../ui/Button.tsx';
import { IconButton } from '../ui/IconButton.tsx';
import { CROWD_TONE, CrowdMeter, FloorTag, Pill } from '../ui/Pill.tsx';
import { Switch } from '../ui/Switch.tsx';
import { PoiDot } from './PoiRow.tsx';

function useSelected(): Poi | undefined {
  return useApp((s) => (s.selectedPoiId ? s.station.pois.find((p) => p.id === s.selectedPoiId) : undefined));
}

export function DetailHeader() {
  const { t, locale } = useT();
  const poi = useSelected();
  const station = useApp((s) => s.station);
  const isSaved = useApp((s) => (poi ? s.saved.includes(poi.id) : false));
  const alias = useApp((s) => (poi ? s.savedNames[poi.id] : undefined));
  const blocked = useApp((s) => (poi?.connectorId ? s.blocked.includes(poi.connectorId) : false));
  const { back, planRoute, toggleSaved, renameSaved } = useApp.getState();
  const costOf = useCostOf();
  const [renaming, setRenaming] = useState(false);
  const [draft, setDraft] = useState('');

  if (!poi) return null;
  const cost = costOf(poi);
  const open = openState(poi.hours);
  const free = lockerFree(poi.locker);

  const share = async () => {
    const url = `${location.origin}${location.pathname}?poi=${poi.id}`;
    try {
      if (navigator.share) await navigator.share({ title: poi.name[locale], url });
      else {
        await navigator.clipboard.writeText(url);
        toast(t('shareCopied'));
      }
    } catch {
      /* the share sheet was dismissed */
    }
  };

  const commitRename = () => {
    renameSaved(poi.id, draft);
    setRenaming(false);
    toast(t('renamedToast'));
  };

  return (
    <div className="px-4 pb-3.5 sn-swap">
      <div className="flex items-start gap-3">
        <PoiDot poi={poi} size={44} />
        <div className="flex-1 min-w-0">
          <h1 className="sn-h1 sn-clamp-2">{alias ?? poi.name[locale]}</h1>
          <p className="sn-sub m-0 mt-0.5">
            {alias && alias !== poi.name[locale] ? `${poi.name[locale]} · ` : ''}
            {t(poi.kind)}
          </p>
        </div>
        <IconButton label={t('close')} variant="soft" className="sn-icon-btn--sm" onClick={back}>
          <X size={18} strokeWidth={2.4} aria-hidden />
        </IconButton>
      </div>

      {isSaved && renaming && (
        <div className="flex items-center gap-1.5 mt-2.5" data-sheet-ignore>
          <input
            className="sn-rename-input flex-1"
            type="text"
            value={draft}
            autoFocus
            placeholder={t('renamePlaceholder')}
            aria-label={t('rename')}
            onChange={(e) => setDraft(e.target.value)}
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

      {/* where it is, in the order a person asks: which floor → which side of the gates → is it usable */}
      <div className="flex flex-wrap items-center gap-1.5 mt-2.5">
        <Pill tone={poi.zone === 'paid' ? 'paid' : 'unpaid'} className="sn-zonepill">
          <FloorTag>{floorShort(station, poi.levelId)}</FloorTag>
          {poi.zone === 'paid' ? t('paid') : t('unpaid')}
        </Pill>
        {blocked && <Pill tone="danger">{t('outOfService')}</Pill>}
        {poi.icOnly && <Pill tone="ic">{t('icOnly')}</Pill>}
        {open && !open.allDay && <Pill tone={open.open ? 'ok' : 'neutral'}>{t(open.label)}</Pill>}
        {free != null && (
          <Pill tone={free > 0 ? 'ok' : 'danger'} className="sn-num">
            {free > 0 ? `${t('free')} ${free}` : t('full')}
          </Pill>
        )}
        {poi.crowd != null && (
          <Pill tone={CROWD_TONE[poi.crowd]}>
            <CrowdMeter level={poi.crowd} />
            {t(CROWD_LABEL[poi.crowd])}
          </Pill>
        )}
        {poi.accessible && (
          <Pill tone="stepfree">
            <Accessibility size={13} strokeWidth={2.4} aria-hidden />
            {t('filterAccessible')}
          </Pill>
        )}
        {isSaved && !renaming && (
          <button
            type="button"
            className="sn-pill sn-pill--ghost"
            onClick={() => {
              setDraft(alias ?? poi.name[locale]);
              setRenaming(true);
            }}
          >
            <Pencil size={11} strokeWidth={2.4} aria-hidden />
            {t('rename')}
          </button>
        )}
      </div>

      <div className="flex items-center gap-2 mt-3.5">
        <Button className="flex-1" onClick={() => planRoute(poi.id)} disabled={!Number.isFinite(cost)}>
          <Navigation size={18} strokeWidth={2.4} fill="currentColor" aria-hidden />
          {t('goHere')}
          {Number.isFinite(cost) && <span className="sn-num opacity-85 font-medium">· {formatWalk(cost, locale)}</span>}
        </Button>
        <IconButton
          label={isSaved ? t('saved') : t('save')}
          variant="soft"
          aria-pressed={isSaved}
          data-on={isSaved}
          onClick={() => {
            const on = toggleSaved(poi.id);
            if (!on) setRenaming(false);
            toast(on ? t('savedToast') : t('removedToast'));
          }}
        >
          <Star size={20} strokeWidth={2.2} fill={isSaved ? 'currentColor' : 'none'} aria-hidden />
        </IconButton>
        <IconButton label={t('share')} variant="soft" onClick={share}>
          <Share2 size={19} strokeWidth={2.2} aria-hidden />
        </IconButton>
      </div>
    </div>
  );
}

type CellState = 'avail' | 'few' | 'occupied' | 'held' | 'unknown';

const CELL_STYLES: Record<CellState, { fill: string; stroke: string; led: string }> = {
  avail: { fill: '#e6f6ec', stroke: '#8fd2a8', led: '#1b8a4b' },
  few: { fill: '#fff4d6', stroke: '#e8b949', led: '#d97706' },
  occupied: { fill: '#eceef1', stroke: '#cdd3da', led: '#9aa3ad' },
  held: { fill: '#dff2f3', stroke: '#0f6d72', led: '#0f6d72' },
  unknown: { fill: '#f2f3f5', stroke: '#d6dbe0', led: '#b4bcc6' },
};

const COMPARTMENTS_PER_COL: Record<LockerSize, number> = { SS: 6, S: 5, M: 3, L: 2 };

/**
 * Inline Coin-Locker LED Bay Diagram SVG: mirrors the physical Japanese station smart locker
 * bank (sized bays + central IC kiosk) with live green/amber/gray/held LED indicators.
 */
function LockerBayDiagram({ rows, reservation }: { rows: LockerRow[]; reservation?: LockerSize }) {
  const { t } = useT();
  const colW = 54;
  const kioskW = 46;
  const gap = 8;
  const padX = 12;
  const padY = 12;
  const bodyH = 108;
  const kioskIdx = Math.max(1, Math.floor(rows.length / 2));

  // Build ordered columns (locker tiers + central IC payment kiosk).
  const cols: ({ kind: 'tier'; row: LockerRow } | { kind: 'kiosk' })[] = [];
  let hasKiosk = false;
  rows.forEach((row, i) => {
    if (i === kioskIdx) {
      cols.push({ kind: 'kiosk' });
      hasKiosk = true;
    }
    cols.push({ kind: 'tier', row });
  });
  if (!hasKiosk) cols.push({ kind: 'kiosk' });

  const totalW = padX * 2 + cols.reduce((acc, c) => acc + (c.kind === 'kiosk' ? kioskW : colW), 0) + gap * (cols.length - 1);
  const totalH = padY + bodyH + 26;

  let curX = padX;
  const summary = rows.map((r) => `${r.size}:${r.free == null ? '?' : r.free}/${r.total}`).join(', ');

  return (
    <div className="sn-bay-card mb-2.5">
      <svg
        viewBox={`0 0 ${totalW} ${totalH}`}
        className="w-full h-auto block"
        role="img"
        aria-label={`${t('bayDiagramLabel')} (${summary})`}
      >
        {/* Locker bank housing */}
        <rect x="2" y="2" width={totalW - 4} height={totalH - 4} rx="12" fill="#f7f8fa" stroke="#d9dfe5" strokeWidth="1.2" />
        {/* Top dark slate header fascia matching Kanizu Palette::StaNavi locker_cap */}
        <rect x="2" y="2" width={totalW - 4} height="8" rx="4" fill="#3a5a64" opacity="0.88" />

        {cols.map((col, ci) => {
          const x = curX;
          const w = col.kind === 'kiosk' ? kioskW : colW;
          curX += w + gap;

          if (col.kind === 'kiosk') {
            return (
              <g key={`kiosk-${ci}`}>
                <rect x={x} y={padY} width={w} height={bodyH} rx="6" fill="#2c353d" />
                {/* Touchscreen display */}
                <rect x={x + 6} y={padY + 10} width={w - 12} height="34" rx="3" fill="#0f6d72" />
                <rect x={x + 9} y={padY + 14} width={w - 18} height="8" rx="1.5" fill="#9de3e6" opacity="0.85" />
                <rect x={x + 9} y={padY + 26} width={(w - 20) * 0.6} height="4" rx="1" fill="#ffffff" opacity="0.7" />
                <rect x={x + 9} y={padY + 33} width={(w - 20) * 0.85} height="4" rx="1" fill="#ffffff" opacity="0.45" />
                {/* IC reader pad */}
                <rect x={x + 10} y={padY + 54} width={w - 20} height="16" rx="3" fill="#2e8fd6" />
                <text x={x + w / 2} y={padY + 65} textAnchor="middle" fill="#ffffff" fontSize="7.5" fontWeight="700" fontFamily="var(--sn-font-num)">
                  IC
                </text>
                {/* Receipt slot */}
                <rect x={x + 12} y={padY + 80} width={w - 24} height="3" rx="1.5" fill="#6b7785" />
                <text x={x + w / 2} y={padY + bodyH + 15} textAnchor="middle" fill="#5b6470" fontSize="8.5" fontWeight="700">
                  {t('bayKiosk')}
                </text>
              </g>
            );
          }

          const { row } = col;
          const slots = COMPARTMENTS_PER_COL[row.size];
          const held = reservation === row.size;
          const freeNow = row.free == null ? null : Math.max(0, row.free - (held ? 1 : 0));
          const ratio = freeNow == null ? 0 : freeNow / row.total;
          const openSlots = freeNow == null ? 0 : Math.min(slots - (held ? 1 : 0), freeNow === 0 ? 0 : Math.max(1, Math.round((freeNow / row.total) * slots)));
          const slotGap = 3;
          const slotH = (bodyH - slotGap * (slots - 1)) / slots;

          return (
            <g key={row.size}>
              {Array.from({ length: slots }).map((_, si) => {
                const y = padY + si * (slotH + slotGap);
                let state: CellState = 'occupied';
                if (row.free == null) state = 'unknown';
                else if (held && si === 0) state = 'held';
                else {
                  const idx = held ? si - 1 : si;
                  if (idx >= 0 && idx < openSlots) state = ratio <= 0.25 ? 'few' : 'avail';
                }
                const st = CELL_STYLES[state];
                return (
                  <g key={si}>
                    <rect x={x} y={y} width={w} height={slotH} rx="3.5" fill={st.fill} stroke={st.stroke} strokeWidth="1" />
                    {/* Door handle notch */}
                    <rect x={x + 5} y={y + slotH / 2 - 2.5} width="2.5" height="5" rx="1" fill={st.stroke} />
                    {/* Status LED dot */}
                    <circle cx={x + w - 7} cy={y + slotH / 2} r="2.6" fill={st.led} />
                  </g>
                );
              })}
              <text x={x + w / 2} y={padY + bodyH + 15} textAnchor="middle" fill="#15181c" fontSize="9.5" fontWeight="800" fontFamily="var(--sn-font-num)">
                {row.size}
              </text>
            </g>
          );
        })}
      </svg>

      <div className="sn-bay-legend">
        <span>
          <i style={{ background: CELL_STYLES.avail.led }} aria-hidden="true" />
          {t('bayAvailable')}
        </span>
        <span>
          <i style={{ background: CELL_STYLES.few.led }} aria-hidden="true" />
          {t('bayFewLeft')}
        </span>
        <span>
          <i style={{ background: CELL_STYLES.occupied.led }} aria-hidden="true" />
          {t('bayOccupied')}
        </span>
        {reservation && (
          <span>
            <i style={{ background: CELL_STYLES.held.led }} aria-hidden="true" />
            {t('bayHeld')} ({reservation})
          </span>
        )}
      </div>
    </div>
  );
}

function LockerTable({ poi }: { poi: Poi }) {
  const { t } = useT();
  const reservation = useApp((s) => s.reservations[poi.id]);
  const setReservation = useApp((s) => s.setReservation);
  const locker = poi.locker!;
  return (
    <section className="px-4">
      <h2 className="sn-sec__title">
        {t('vacancy')}
        <span className="font-medium">{t('crowdUpdated')}</span>
      </h2>
      <LockerBayDiagram rows={locker.rows} reservation={reservation} />
      <div className="sn-card py-1!">
        <div className="sn-locker">
          {locker.rows.map((r) => {
            const held = reservation === r.size;
            const free = r.free == null ? null : Math.max(0, r.free - (held ? 1 : 0));
            const ratio = free == null ? 0 : free / r.total;
            return (
              <div key={r.size} className="sn-locker__row">
                <span className="sn-locker__size sn-num">{r.size}</span>
                <div className="block! min-w-0">
                  <div className="flex items-baseline justify-between gap-2">
                    <span className="sn-row__title sn-num">{yen(r.priceYen)}</span>
                    <span className="sn-sub sn-num">{r.dimsCm} cm</span>
                  </div>
                  <div className="sn-locker__bar" aria-hidden="true">
                    <i data-tone={ratio < 0.2 ? 'warn' : undefined} style={{ transform: `scaleX(${ratio})` }} />
                  </div>
                </div>
                <div className="gap-2 justify-end" style={{ minWidth: locker.reservable ? 132 : 64 }}>
                  <span className="sn-num text-right" style={{ color: free === 0 ? 'var(--sn-color-danger)' : undefined }}>
                    <b className="sn-row__title">{free == null ? '—' : free === 0 ? t('full') : free}</b>
                    {free != null && free > 0 && <span className="sn-sub">/{r.total}</span>}
                    {free == null && <span className="sn-sub block">{t('unknown')}</span>}
                  </span>
                  {locker.reservable && (
                    <Button
                      size="sm"
                      variant={held ? 'primary' : 'outline'}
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
              </div>
            );
          })}
        </div>
      </div>
      <p className="sn-sub mt-2 mb-0">
        {t('payment')}: {t(locker.payment)} · {locker.reservable ? t('reservableNote') : t('notReservable')}
      </p>
    </section>
  );
}

export function DetailBody() {
  const { t, locale } = useT();
  const poi = useSelected();
  const station = useApp((s) => s.station);
  const blocked = useApp((s) => (poi?.connectorId ? s.blocked.includes(poi.connectorId) : false));
  const toggleBlocked = useApp((s) => s.toggleBlocked);
  if (!poi) return null;
  const line = poi.lineId ? station.lines.find((l) => l.id === poi.lineId) : undefined;
  const open = openState(poi.hours);

  return (
    <div className="grid gap-5">
      {poi.locker && <LockerTable poi={poi} />}

      {poi.crowd != null && (
        <section className="px-4">
          <h2 className="sn-sec__title">
            {t('crowd')}
            <span className="font-medium">{t('crowdUpdated')}</span>
          </h2>
          <div className="sn-card flex items-center gap-3">
            <div className="sn-crowdbar" data-level={poi.crowd} aria-hidden="true">
              {[0, 1, 2, 3].map((i) => (
                <i key={i} data-on={poi.crowd! >= i} />
              ))}
            </div>
            <div className="flex-1">
              <div className="sn-row__title">{t(CROWD_LABEL[poi.crowd])}</div>
              {poi.seats != null && (
                <div className="sn-sub sn-num">
                  {poi.seats} {t('seats')}
                </div>
              )}
            </div>
          </div>
        </section>
      )}

      {poi.category === 'elevator' && poi.connectorId && (
        <section className="px-4">
          <h2 className="sn-sec__title">{t('facilityStatus')}</h2>
          <div className="sn-card flex items-center gap-3">
            <span className="sn-statuscard__dot" data-tone={blocked ? 'danger' : 'ok'} aria-hidden="true" />
            <div className="flex-1 min-w-0">
              <div className="sn-row__title">{blocked ? t('outOfService') : t('inService')}</div>
              <div className="sn-sub">
                {t('serves')}: {poi.serves?.map((id) => floorShort(station, id)).join(' · ')}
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
          <div className="sn-notice sn-notice--info">
            <span aria-hidden="true">IC</span>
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
        <section className="px-4 flex flex-wrap gap-1.5">
          {poi.tags.map((tag) => (
            <Pill key={tag.en} tone="ghost">
              {tag[locale]}
            </Pill>
          ))}
        </section>
      )}

      <section className="px-4">
        <dl className="sn-kv m-0">
          {line && (
            <>
              <dt>{t('line')}</dt>
              <dd className="flex items-center gap-2">
                <span className="sn-linebadge sn-linebadge--sm sn-num" style={{ color: line.color }}>
                  <span>{line.symbol}</span>
                </span>
                {line.name[locale]}
              </dd>
            </>
          )}
          <dt>{t('floor')}</dt>
          <dd>
            {t(station.floors.find((f) => f.levelId === poi.levelId)?.name ?? { ja: '', en: '' })} · {poi.zone === 'paid' ? t('paid') : t('unpaid')}
          </dd>
          {poi.hours && (
            <>
              <dt>{t('hours')}</dt>
              <dd className="sn-num flex items-center gap-1.5">
                <Clock size={14} strokeWidth={2.2} color="var(--sn-color-ink-3)" aria-hidden />
                {open?.allDay ? t('firstToLast') : `${clock(poi.hours.open, locale)} – ${clock(poi.hours.close, locale)}`}
                {poi.hours.note && <span className="sn-sub">· {t(poi.hours.note)}</span>}
              </dd>
            </>
          )}
        </dl>
        <div className="grid gap-2 mt-4">
          <Button
            variant="soft"
            block
            onClick={() => {
              useApp.setState({ routeFrom: poi.id, routeTo: null });
              useApp.getState().openSearch('to');
            }}
          >
            {t('startHere')}
          </Button>
          {poi.outsideStation && (
            <Button
              variant="outline"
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
