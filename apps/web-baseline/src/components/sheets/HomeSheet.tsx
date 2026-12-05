import type { ReactNode } from 'react';
import { useT } from '../../i18n/index.ts';
import { useApp } from '../../state/store.ts';
import { areaName } from '../chrome/Header.tsx';

/**
 * Area information cards. Every card is fictional and drawn in CSS/SVG — there is
 * no photograph, logo or brand anywhere in this rail.
 */
interface Card {
  id: string;
  pr?: boolean;
  title: { ja: string; en: string };
  caption: { ja: string; en: string };
  art: ReactNode;
  /** Category the card opens. */
  chip: string;
}

const CARDS: Card[] = [
  {
    id: 'open',
    title: { ja: '地下1階 のれん横丁', en: 'B1 Noren Alley' },
    caption: { ja: '駅構内グルメ 4店舗が並ぶ食の小路', en: 'Four places to eat, one short alley' },
    chip: 'food-all',
    art: (
      <svg viewBox="0 0 192 128" preserveAspectRatio="xMidYMid slice">
        <rect width="192" height="128" fill="#fff" />
        <rect width="192" height="6" fill="#e54a1a" />
        <rect y="122" width="192" height="6" fill="#75b001" />
        <rect y="116" width="192" height="6" fill="#de8303" />
        <text x="96" y="52" textAnchor="middle" fontSize="15" fontWeight="700" fill="#1a1a1a">
          のれん横丁
        </text>
        <rect x="52" y="60" width="88" height="14" rx="2" fill="#1a1a1a" />
        <text x="96" y="70.5" textAnchor="middle" fontSize="8" fontWeight="700" fill="#fff" letterSpacing="1">
          B1F FOOD ALLEY
        </text>
        <text x="96" y="102" textAnchor="middle" fontSize="22" fontWeight="700" fontFamily="var(--font-number)" letterSpacing="1">
          <tspan fill="#0082d9">O</tspan>
          <tspan fill="#e54a1a">P</tspan>
          <tspan fill="#75b001">E</tspan>
          <tspan fill="#de8303">N</tspan>
        </text>
      </svg>
    ),
  },
  {
    id: 'locker',
    pr: true,
    title: { ja: 'ロッカーは予約できます', en: 'Lockers can be reserved' },
    caption: { ja: '空き状況をリアルタイムで確認', en: 'Check live availability first' },
    chip: 'locker',
    art: (
      <svg viewBox="0 0 192 128" preserveAspectRatio="xMidYMid slice">
        <defs>
          <linearGradient id="hc-a" x1="0" y1="0" x2="1" y2="1">
            <stop offset="0" stopColor="#2b868e" />
            <stop offset="1" stopColor="#197982" />
          </linearGradient>
        </defs>
        <rect width="192" height="128" fill="url(#hc-a)" />
        <text x="16" y="34" fontSize="13" fontWeight="700" fill="#fff">
          手ぶらで、駅をあるこう。
        </text>
        <g transform="translate(22 52)">
          {[0, 1, 2, 3].map((c) =>
            [0, 1].map((r) => (
              <g key={`${c}${r}`} transform={`translate(${c * 38} ${r * 32})`}>
                <rect width="34" height="28" rx="3" fill="#fff" opacity={c === 2 && r === 0 ? 1 : 0.86} />
                <circle cx="27" cy="14" r="2.5" fill={c === 2 && r === 0 ? '#e54a1a' : '#9fc9cd'} />
                <rect x="6" y="7" width="12" height="3" rx="1.5" fill="#cfe5e6" />
              </g>
            )),
          )}
        </g>
      </svg>
    ),
  },
  {
    id: 'fair',
    pr: true,
    title: { ja: '春の駅弁まつり', en: 'Spring Ekiben Fair' },
    caption: { ja: '特急線コンコースで開催中', en: 'On now at the Express concourse' },
    chip: 'souvenir',
    art: (
      <svg viewBox="0 0 192 128" preserveAspectRatio="xMidYMid slice">
        <rect width="192" height="128" fill="#fcf3e6" />
        <path d="M0 0h192v20c-24 10-48-10-72 0s-48-10-72 0S24 10 0 20z" fill="#d0e1d4" />
        <g fill="#fb4e73" opacity=".85">
          {[
            [24, 44],
            [164, 38],
            [150, 96],
            [34, 100],
          ].map(([x, y]) => (
            <g key={`${x}-${y}`} transform={`translate(${x} ${y})`}>
              {[0, 72, 144, 216, 288].map((a) => (
                <ellipse key={a} rx="3.5" ry="6" cy="-6" transform={`rotate(${a})`} />
              ))}
            </g>
          ))}
        </g>
        <text x="96" y="62" textAnchor="middle" fontSize="20" fontWeight="700" fill="#ca3e3b">
          駅弁まつり
        </text>
        <rect x="56" y="76" width="80" height="20" rx="10" fill="#197982" />
        <text x="96" y="90" textAnchor="middle" fontSize="10" fontWeight="700" fill="#fff">
          3月20日 → 4月7日
        </text>
      </svg>
    ),
  },
  {
    id: 'stamp',
    title: { ja: '桜町スタンプラリー', en: 'Sakuramachi stamp rally' },
    caption: { ja: '駅構内5か所をめぐろう', en: 'Five stamps around the station' },
    chip: 'sights',
    art: (
      <svg viewBox="0 0 192 128" preserveAspectRatio="xMidYMid slice">
        <rect width="192" height="128" fill="#e5eff7" />
        <path d="M18 98C48 60 70 104 98 70s52-4 78-40" fill="none" stroke="#0082d9" strokeWidth="5" strokeLinecap="round" strokeDasharray="1 11" />
        {[
          [18, 98, '#e56313'],
          [62, 86, '#75b001'],
          [98, 70, '#7153a3'],
          [138, 58, '#de8303'],
          [176, 30, '#e54a1a'],
        ].map(([x, y, c], i) => (
          <g key={i} transform={`translate(${x} ${y})`}>
            <circle r="11" fill="#fff" stroke={c as string} strokeWidth="3" />
            <text y="4" textAnchor="middle" fontSize="11" fontWeight="700" fontFamily="var(--font-number)" fill={c as string}>
              {i + 1}
            </text>
          </g>
        ))}
        <text x="14" y="26" fontSize="13" fontWeight="700" fill="#51618f">
          STAMP RALLY
        </text>
      </svg>
    ),
  },
  {
    id: 'works',
    title: { ja: '西口エレベーター工事のお知らせ', en: 'West exit lift works' },
    caption: { ja: '期間中は東口をご利用ください', en: 'Please use the east exit meanwhile' },
    chip: 'elevator',
    art: (
      <svg viewBox="0 0 192 128" preserveAspectRatio="xMidYMid slice">
        <rect width="192" height="128" fill="#f2f2f2" />
        <g transform="translate(96 54)">
          <path d="M0-30 34 28h-68z" fill="#fff" stroke="#de8303" strokeWidth="6" strokeLinejoin="round" />
          <rect x="-3" y="-10" width="6" height="20" rx="3" fill="#333" />
          <circle cy="18" r="3.5" fill="#333" />
        </g>
        <rect y="104" width="192" height="24" fill="#333" />
        <g fill="#d4b400">
          {[0, 1, 2, 3, 4, 5, 6, 7].map((i) => (
            <path key={i} d={`M${i * 28 - 8} 128l14-24h12l-14 24z`} />
          ))}
        </g>
      </svg>
    ),
  },
];

export function HomeTitle() {
  const { locale } = useT();
  const station = useApp((s) => s.station);
  const area = areaName(station.meta.name[locale], locale);
  return <h2 className="sheet__title">{locale === 'ja' ? `${area.replace(/中央$/, '')}エリアの関連情報` : `Around ${area}`}</h2>;
}

export function HomeBody() {
  const { t } = useT();
  const { showResults } = useApp.getState();
  return (
    <div className="rail" data-sheet-ignore>
      {CARDS.map((c) => (
        <button key={c.id} type="button" className="promo" onClick={() => showResults({ type: 'chip', key: c.chip })}>
          <span className="promo__art">
            {c.art}
            {c.pr && <span className="promo__pr">PR</span>}
          </span>
          <span className="promo__title">{t(c.title)}</span>
          <span className="promo__caption">{t(c.caption)}</span>
        </button>
      ))}
    </div>
  );
}
