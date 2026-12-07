import { Check, ChevronRight, Download, FileUp, Package, Star, Undo2 } from 'lucide-react';
import { useEffect, useMemo, useRef } from 'react';
import { AUTONYM, LANGS, countLabel, pickL10n, useT } from '../../i18n/index.ts';
import { downloadCurrentPackage, listDemoBundles, openDemoBundle, openPackage, openSyntheticStation } from '../../knznav/open.ts';
import { useApp } from '../../state/store.ts';
import { Button } from '../ui/Button.tsx';
import { Drawer } from '../ui/Drawer.tsx';
import { Pill } from '../ui/Pill.tsx';
import { Segmented } from '../ui/Segmented.tsx';
import { DemoWalkPanel } from './DemoWalkPanel.tsx';
import { OpsPanel } from './OpsPanel.tsx';

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function MenuDrawer() {
  const { t, locale, lang } = useT();
  const open = useApp((s) => s.menuOpen);
  const stylePreset = useApp((s) => s.stylePreset);
  const station = useApp((s) => s.station);
  const saved = useApp((s) => s.saved);
  const loading = useApp((s) => s.loadingPackage);
  const demoBundles = useApp((s) => s.demoBundles);
  const activeBundleSlug = useApp((s) => s.activeBundleSlug);
  const { setMenuOpen, setLang, setStylePreset, openCategory, setDemoBundles } = useApp.getState();
  const fileRef = useRef<HTMLInputElement>(null);
  const synthetic = station.meta.source === 'synthetic';
  const savedCount = useMemo(() => {
    const ids = new Set(station.pois.map((p) => p.id));
    return saved.filter((id) => ids.has(id)).length;
  }, [station, saved]);

  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    void listDemoBundles().then((bundles) => {
      if (!cancelled) setDemoBundles(bundles);
    });
    return () => {
      cancelled = true;
    };
  }, [open, setDemoBundles]);

  return (
    <Drawer open={open} onOpenChange={setMenuOpen} title={t('menu')} closeLabel={t('close')}>
      <div className="grid gap-6 px-4 pt-3">
        <section>
          <h3 className="sn-sec__title">{t('language')}</h3>
          {/* Each autonym tagged with its own language, so its Han glyphs use the right regional forms. */}
          <div role="radiogroup" aria-label={t('language')} className="sn-lang-list">
            {LANGS.map((l) => (
              <button
                key={l}
                type="button"
                role="radio"
                aria-checked={l === lang}
                className="sn-row sn-lang-list__item"
                data-active={l === lang || undefined}
                onClick={() => setLang(l)}
              >
                <span lang={l} className="sn-row__title flex-1">
                  {AUTONYM[l]}
                </span>
                {l === lang && <Check size={18} strokeWidth={2.6} aria-hidden />}
              </button>
            ))}
          </div>
        </section>

        <section>
          <h3 className="sn-sec__title">{t('stylePreset')}</h3>
          <Segmented
            label={t('stylePreset')}
            layoutId="style-preset-pill"
            value={stylePreset}
            onChange={setStylePreset}
            items={[
              { value: 'evolved', label: t('styleEvolved') },
              { value: 'reference', label: t('styleReference') },
            ]}
          />
        </section>

        <section>
          <h3 className="sn-sec__title">{t('mySpots')}</h3>
          <button
            type="button"
            className="sn-demo-bundle"
            onClick={() => {
              setMenuOpen(false);
              openCategory('saved');
            }}
          >
            <Star
              size={17}
              strokeWidth={2.2}
              fill={savedCount > 0 ? 'var(--sn-color-star)' : 'none'}
              color={savedCount > 0 ? 'var(--sn-color-star)' : 'var(--sn-color-brand)'}
              className="flex-none"
              aria-hidden
            />
            <span className="sn-demo-bundle__main">
              <span className="sn-demo-bundle__slug truncate">{t('mySpots')}</span>
              <span className="sn-sub sn-sign">
                {savedCount > 0 ? countLabel(savedCount, locale) : t('mySpotsEmpty')}
              </span>
            </span>
            <ChevronRight size={17} strokeWidth={2.2} color="var(--sn-color-ink-3)" className="flex-none" aria-hidden />
          </button>
        </section>

        <section>
          <h3 className="sn-sec__title">{t('dataPackage')}</h3>
          <div>
            <div className="flex items-center gap-2">
              <span className="sn-row__title flex-1 sn-clamp-2">{pickL10n(station.meta.name, lang)}</span>
              <Pill tone={synthetic ? 'neutral' : 'ok'}>{synthetic ? 'SYNTHETIC' : '.knznav'}</Pill>
            </div>
            <p className="sn-sub m-0 mt-1">
              {synthetic ? t('synthetic') : `${station.floors.length} ${t('floor')} · ${station.pois.length} POI · ${station.counts.nodes} nodes`}
            </p>
            <input
              ref={fileRef}
              type="file"
              accept=".knznav,.zip,application/zip"
              className="sn-sr"
              tabIndex={-1}
              aria-hidden="true"
              onChange={(e) => {
                const f = e.target.files?.[0];
                e.target.value = '';
                if (f) void openPackage(f);
              }}
            />
            <div className="grid gap-2 mt-3">
              <Button variant="ink" block disabled={loading} onClick={() => fileRef.current?.click()}>
                <FileUp size={18} strokeWidth={2.3} aria-hidden />
                {loading ? t('loading') : t('loadPackage')}
              </Button>
              {synthetic ? (
                <Button
                  variant="soft"
                  block
                  onClick={() => {
                    void downloadCurrentPackage(station.meta.id);
                  }}
                >
                  <Download size={18} strokeWidth={2.3} aria-hidden />
                  {t('exportSample')}
                </Button>
              ) : (
                <Button
                  variant="soft"
                  block
                  disabled={loading}
                  onClick={() => {
                    void openSyntheticStation({ silent: true });
                  }}
                >
                  <Undo2 size={18} strokeWidth={2.3} aria-hidden />
                  {t('backToSynthetic')}
                </Button>
              )}
            </div>
            <p className="sn-sub m-0 mt-2.5">
              {t('loadHint')} {synthetic ? t('exportHint') : ''}
            </p>
          </div>
        </section>

        {demoBundles.length > 0 && (
          <section>
            <h3 className="sn-sec__title">{t('demoPackages')}</h3>
            <p className="sn-sub m-0 mb-2.5">{t('demoPackagesHint')}</p>
            <div className="sn-demo-bundles">
              {demoBundles.map((b) => {
                const isActive =
                  !synthetic &&
                  (activeBundleSlug === b.slug || (Boolean(b.station_id) && station.meta.id === b.station_id));
                const label = b.name?.[locale] ?? b.slug;
                const floorPart =
                  b.floor_count != null
                    ? locale === 'ja'
                      ? `${b.floor_count}${t('floorCountUnit')} · `
                      : `${b.floor_count} ${t('floorCountUnit')} · `
                    : '';
                return (
                  <button
                    key={b.file}
                    type="button"
                    className="sn-demo-bundle"
                    data-active={isActive}
                    aria-pressed={isActive}
                    aria-current={isActive ? 'true' : undefined}
                    disabled={loading}
                    onClick={() => {
                      if (!isActive) void openDemoBundle(b.slug);
                    }}
                  >
                    <Package size={16} strokeWidth={2.2} className="sn-demo-bundle__icon" aria-hidden />
                    <span className="sn-demo-bundle__main">
                      <span className="sn-demo-bundle__slug truncate">{label}</span>
                      <span className="sn-sub sn-sign">
                        {floorPart}
                        {formatBytes(b.size_bytes)}
                      </span>
                    </span>
                    {isActive ? (
                      <Check size={16} strokeWidth={2.6} className="sn-station-opt__check" aria-hidden />
                    ) : (
                      <span className="sn-demo-bundle__cta">{t('load')}</span>
                    )}
                  </button>
                );
              })}
            </div>
          </section>
        )}

        <section>
          <h3 className="sn-sec__title">{t('demoWalkSimulator')}</h3>
          <DemoWalkPanel onAction={() => setMenuOpen(false)} />
        </section>

        <section>
          <h3 className="sn-sec__title">{t('opsDemo')}</h3>
          <OpsPanel />
        </section>

        <section>
          <h3 className="sn-sec__title">{t('credits')}</h3>
          {station.meta.credits.map((c) => (
            <p key={c} className="sn-sub m-0">
              {c}
            </p>
          ))}
          <p className="sn-sub m-0 mt-2">{t('prototypeNote')}</p>
        </section>
      </div>
    </Drawer>
  );
}
