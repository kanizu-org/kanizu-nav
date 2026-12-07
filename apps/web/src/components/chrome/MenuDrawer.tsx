import { Check, ChevronRight, Download, FileUp, ImagePlus, Package, Star, Undo2, X } from 'lucide-react';
import { useEffect, useMemo, useRef, useState } from 'react';
import {
  APP_VERSION,
  formatContentVersion,
  getLegalDocument,
  getMenuSections,
  getUnreviewedKeysForLang,
  isDevBuild,
  type LegalDocumentKind,
} from '../../data/aboutContent.ts';
import { AUTONYM, LANGS, countLabel, pickL10n, useT } from '../../i18n/index.ts';
import { loadedText, PLACE_CONTENT_COPY } from '../../data/placeContent.ts';
import { downloadCurrentPackage, listDemoBundles, openDemoBundle, openPackage, openPlaceContent, openSyntheticStation } from '../../knznav/open.ts';
import { useSavedSpots } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';
import { Button } from '../ui/Button.tsx';
import { Drawer } from '../ui/Drawer.tsx';
import { Pill } from '../ui/Pill.tsx';
import { Segmented } from '../ui/Segmented.tsx';
import { DemoWalkPanel } from './DemoWalkPanel.tsx';
import { LegalDocumentModal, LicencesModal, Q8InspectorModal } from './OnboardingModals.tsx';
import { OpsPanel } from './OpsPanel.tsx';

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function MenuDrawer({ isDev = isDevBuild() }: { isDev?: boolean } = {}) {
  const { t, locale, lang } = useT();
  const open = useApp((s) => s.menuOpen);
  const stylePreset = useApp((s) => s.stylePreset);
  const station = useApp((s) => s.station);
  const savedSpots = useSavedSpots();
  const loading = useApp((s) => s.loadingPackage);
  const demoBundles = useApp((s) => s.demoBundles);
  const activeBundleSlug = useApp((s) => s.activeBundleSlug);
  const { setMenuOpen, setLang, setStylePreset, openCategory, setDemoBundles, openTutorial } = useApp.getState();
  const fileRef = useRef<HTMLInputElement>(null);
  const sidecarRef = useRef<HTMLInputElement>(null);
  const placeContentLoaded = useApp((s) => s.placeContentLoaded);
  const placeContentCount = useApp((s) => s.storeProfiles.length);
  const [activeLegalDoc, setActiveLegalDoc] = useState<LegalDocumentKind | null>(null);
  const [licencesOpen, setLicencesOpen] = useState(false);
  const [q8Open, setQ8Open] = useState(false);

  const menuConfig = useMemo(() => getMenuSections(isDev, lang), [isDev, lang]);
  const unreviewedKeys = useMemo(
    () => (menuConfig.showDeveloper ? getUnreviewedKeysForLang(lang, isDev) : []),
    [menuConfig.showDeveloper, lang, isDev],
  );
  const synthetic = station.meta.source === 'synthetic';
  const savedCount = savedSpots.length;

  useEffect(() => {
    if (!open || !menuConfig.showDeveloper) return;
    let cancelled = false;
    void listDemoBundles().then((bundles) => {
      if (!cancelled) setDemoBundles(bundles);
    });
    return () => {
      cancelled = true;
    };
  }, [open, menuConfig.showDeveloper, setDemoBundles]);

  const handleDrawerOpenChange = (nextOpen: boolean) => {
    if (!nextOpen) {
      setActiveLegalDoc(null);
      setLicencesOpen(false);
      setQ8Open(false);
    }
    setMenuOpen(nextOpen);
  };

  return (
    <Drawer open={open} onOpenChange={handleDrawerOpenChange} title={t('menu')} closeLabel={t('close')}>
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
                  {savedCount > 0 ? countLabel(savedCount, lang) : t('mySpotsEmpty')}
                </span>
              </span>
              <ChevronRight size={17} strokeWidth={2.2} color="var(--sn-color-ink-3)" className="flex-none" aria-hidden />
            </button>
          </section>

          <section data-section="place-content">
            <h3 className="sn-sec__title">{PLACE_CONTENT_COPY.section[lang]}</h3>
            <input
              ref={sidecarRef}
              type="file"
              accept=".zip,application/zip"
              className="sn-sr"
              tabIndex={-1}
              aria-hidden="true"
              onChange={(e) => {
                const f = e.target.files?.[0];
                e.target.value = '';
                if (f) void openPlaceContent(f);
              }}
            />
            <div className="grid gap-2">
              <Button variant="soft" block disabled={loading} onClick={() => sidecarRef.current?.click()}>
                <ImagePlus size={18} strokeWidth={2.3} aria-hidden />
                {PLACE_CONTENT_COPY.load[lang]}
              </Button>
              {placeContentLoaded && (
                <Button variant="soft" block onClick={() => useApp.getState().clearPlaceContent()}>
                  <X size={18} strokeWidth={2.3} aria-hidden />
                  {PLACE_CONTENT_COPY.clear[lang]}
                </Button>
              )}
            </div>
            {placeContentLoaded && <p className="sn-sub m-0 mt-2">{loadedText(placeContentCount, lang)}</p>}
          </section>

          <section data-section="about">
            <h3 className="sn-sec__title">{t('aboutSection')}</h3>
            <div className="sn-about-list">
              <button
                type="button"
                className="sn-row sn-about-row"
                data-testid="about-how-to-use"
                onClick={() => openTutorial()}
              >
                <span className="sn-row__title flex-1">{t('howToUse')}</span>
                <ChevronRight size={17} strokeWidth={2.2} color="var(--sn-color-ink-3)" aria-hidden />
              </button>
              <button
                type="button"
                className="sn-row sn-about-row"
                data-testid="about-terms"
                onClick={() => setActiveLegalDoc('terms')}
              >
                <span className="sn-row__title flex-1">{t('termsOfUse')}</span>
                <ChevronRight size={17} strokeWidth={2.2} color="var(--sn-color-ink-3)" aria-hidden />
              </button>
              <button
                type="button"
                className="sn-row sn-about-row"
                data-testid="about-privacy"
                onClick={() => setActiveLegalDoc('privacy')}
              >
                <span className="sn-row__title flex-1">{t('privacyPolicy')}</span>
                <ChevronRight size={17} strokeWidth={2.2} color="var(--sn-color-ink-3)" aria-hidden />
              </button>
              <button
                type="button"
                className="sn-row sn-about-row"
                data-testid="about-contact"
                onClick={() => setActiveLegalDoc('contact')}
              >
                <span className="sn-row__title flex-1">{t('contactFeedback')}</span>
                <ChevronRight size={17} strokeWidth={2.2} color="var(--sn-color-ink-3)" aria-hidden />
              </button>
              <button
                type="button"
                className="sn-row sn-about-row"
                data-testid="about-licences"
                onClick={() => setLicencesOpen(true)}
              >
                <span className="sn-row__title flex-1">{t('openSourceLicences')}</span>
                <ChevronRight size={17} strokeWidth={2.2} color="var(--sn-color-ink-3)" aria-hidden />
              </button>
              <div className="sn-row sn-about-row sn-about-row--info" data-testid="about-app-version">
                <span className="sn-row__title flex-1">{t('appVersion')}</span>
                <span className="sn-sub sn-sign">{APP_VERSION}</span>
              </div>
              <div className="sn-row sn-about-row sn-about-row--info" data-testid="about-content-version">
                <span className="sn-row__title flex-1">{t('contentVersion')}</span>
                <span className="sn-sub sn-sign">{formatContentVersion(station.meta, lang)}</span>
              </div>
            </div>

            {menuConfig.showMachineTranslationDisclosure && (
              <div className="sn-about-disclosure" data-testid="about-machine-translation">
                <p className="sn-about-disclosure__title m-0">{t('machineTranslationTitle')}</p>
                <p className="sn-sub m-0">{t('machineTranslationNotice')}</p>
              </div>
            )}
          </section>

          {menuConfig.showDeveloper && (
            <section className="sn-dev-group" data-section="developer">
              <h3 className="sn-sec__title">{t('developerSection')}</h3>
              <p className="sn-sub m-0 mb-3">{t('developerDebugOnlyHint')}</p>

              <div className="grid gap-5">
                <div>
                  <h4 className="sn-sec__title">{t('stylePreset')}</h4>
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
                </div>

                <div>
                  <h4 className="sn-sec__title">{t('dataPackage')}</h4>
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

                {demoBundles.length > 0 && (
                  <div>
                    <h4 className="sn-sec__title">{t('demoPackages')}</h4>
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
                  </div>
                )}

                <div>
                  <h4 className="sn-sec__title">{t('demoWalkSimulator')}</h4>
                  <DemoWalkPanel onAction={() => setMenuOpen(false)} />
                </div>

                <div>
                  <h4 className="sn-sec__title">{t('opsDemo')}</h4>
                  <OpsPanel />
                </div>

                <div>
                  <button
                    type="button"
                    className="sn-demo-bundle"
                    data-testid="developer-q8-inspector"
                    onClick={() => setQ8Open(true)}
                  >
                    <span className="sn-demo-bundle__main">
                      <span className="sn-demo-bundle__slug truncate">{t('q8UnreviewedInspector')}</span>
                      <span className="sn-sub sn-sign">{unreviewedKeys.length}</span>
                    </span>
                    <ChevronRight size={17} strokeWidth={2.2} color="var(--sn-color-ink-3)" className="flex-none" aria-hidden />
                  </button>
                </div>

                <div>
                  <h4 className="sn-sec__title">{t('credits')}</h4>
                  {station.meta.credits.map((c) => (
                    <p key={c} className="sn-sub m-0">
                      {c}
                    </p>
                  ))}
                  <p className="sn-sub m-0 mt-2">{t('prototypeNote')}</p>
                </div>
              </div>
            </section>
          )}
        </div>

        {activeLegalDoc && (
          <LegalDocumentModal
            doc={getLegalDocument(activeLegalDoc, lang)}
            onClose={() => setActiveLegalDoc(null)}
          />
        )}
        {licencesOpen && <LicencesModal onClose={() => setLicencesOpen(false)} />}
        {q8Open && menuConfig.showDeveloper && (
          <Q8InspectorModal lang={lang} keys={unreviewedKeys} onClose={() => setQ8Open(false)} />
        )}
      </Drawer>
  );
}
