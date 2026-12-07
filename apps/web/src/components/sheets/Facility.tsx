import { lockerMark, type LockerMark } from '../../domain/format.ts';
import { DEMO_DATA_LABEL } from '../../domain/lockerBays.ts';
import type { LockerRow, LockerSize, RestroomAmenities } from '../../domain/types.ts';
import { Picto, type PictoName } from '../../icons/index.tsx';
import { useT } from '../../i18n/index.ts';
import type { StrKey } from '../../i18n/strings.ts';
import { cn } from '../../lib/cn.ts';

const AMENITIES: { key: keyof RestroomAmenities; picto: PictoName; label: StrKey }[] = [
  { key: 'men', picto: 'toilet-men', label: 'amenMen' },
  { key: 'women', picto: 'toilet-women', label: 'amenWomen' },
  { key: 'accessible', picto: 'toilet-accessible', label: 'amenAccessible' },
  { key: 'diaper', picto: 'toilet-diaper', label: 'amenDiaper' },
  { key: 'ostomate', picto: 'toilet-ostomate', label: 'amenOstomate' },
];

/**
 * What a restroom block offers. All five are always drawn in the same order, so a missing
 * one is seen as a gap in a familiar row: present in full ink, absent at 30%.
 */
export function AmenityRow({ amenities }: { amenities: RestroomAmenities }) {
  const { t } = useT();
  return (
    <ul className="sn-amen">
      {AMENITIES.map((a) => {
        const on = amenities[a.key];
        return (
          <li key={a.key} data-on={on}>
            <Picto name={a.picto} size={30} />
            <span className="sn-amen__label">{t(a.label)}</span>
            <span className="sr-only">{on ? t('amenYes') : t('amenNo')}</span>
          </li>
        );
      })}
    </ul>
  );
}

/** The same five, as one line inside a list row. */
export function AmenityStrip({ amenities }: { amenities: RestroomAmenities }) {
  const { t } = useT();
  const present = AMENITIES.filter((a) => amenities[a.key]).map((a) => t(a.label));
  return (
    <span className="sn-amen-strip" role="img" aria-label={`${t('amenities')}: ${present.join('、')}`}>
      {AMENITIES.map((a) => (
        <Picto key={a.key} name={a.picto} size={17} style={{ opacity: amenities[a.key] ? 1 : 0.3 }} />
      ))}
    </span>
  );
}

/* ○ plenty · △ a few left · × none — the marks a locker bank's own display uses, drawn as shapes. */
const MARK_PATH: Record<Exclude<LockerMark, 'unknown'>, string> = {
  ok: 'M7 1.5a5.5 5.5 0 1 0 0 11a5.5 5.5 0 0 0 0-11Zm0 1.9a3.6 3.6 0 1 1 0 7.2a3.6 3.6 0 0 1 0-7.2Z',
  few: 'M7 1.4L13.2 12.4H.8ZM7 5.2L4.1 10.5h5.8Z',
  full: 'M3.1 1.8L7 5.7l3.9-3.9l1.3 1.3L8.3 7l3.9 3.9l-1.3 1.3L7 8.3l-3.9 3.9l-1.3-1.3L5.7 7L1.8 3.1Z',
};

export const MARK_LABEL: Record<LockerMark, StrKey> = { ok: 'markOk', few: 'markFew', full: 'markFull', unknown: 'markUnknown' };

export function MarkGlyph({ mark, size = 14 }: { mark: Exclude<LockerMark, 'unknown'>; size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 14 14" fill="currentColor" fillRule="evenodd" aria-hidden="true" focusable="false">
      <path d={MARK_PATH[mark]} />
    </svg>
  );
}

/** Marks simulated data. Every row that shows locker availability carries one. */
export function DemoBadge() {
  const { lang } = useT();
  return <span className="sn-demo-badge">{DEMO_DATA_LABEL[lang]}</span>;
}

/** Simulated space by size on one line, dev builds only: Demo data · SS ○ · S ○ · M 不明 · L × · XL ○. */
export function LockerStrip({ rows, held, className }: { rows: LockerRow[]; held?: LockerSize; className?: string }) {
  const { t } = useT();
  return (
    <span className={cn('sn-lstrip', className)}>
      <DemoBadge />
      {rows.map((r) => {
        const mark = lockerMark(r, held === r.size ? 1 : 0);
        return (
          <span key={r.size} className="sn-lstrip__item" data-mark={mark}>
            <span className="sn-sign">{r.size}</span>
            {mark === 'unknown' ? (
              <span className="sn-lstrip__text">{t('markUnknown')}</span>
            ) : (
              <>
                <MarkGlyph mark={mark} />
                <span className="sr-only">{t(MARK_LABEL[mark])}</span>
              </>
            )}
          </span>
        );
      })}
    </span>
  );
}

/** How to read the three marks — shown once, under the full table. */
export function MarkLegend() {
  const { t } = useT();
  return (
    <p className="sn-marklegend">
      {(['ok', 'few', 'full'] as const).map((m) => (
        <span key={m} data-mark={m}>
          <MarkGlyph mark={m} size={12} />
          {t(MARK_LABEL[m])}
        </span>
      ))}
    </p>
  );
}
