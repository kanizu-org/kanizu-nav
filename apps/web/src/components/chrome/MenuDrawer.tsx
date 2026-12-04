import { Download, FileUp, RotateCcw, Undo2 } from 'lucide-react';
import { useRef } from 'react';
import { useT } from '../../i18n/index.ts';
import { openPackage } from '../../knznav/open.ts';
import { floorShort } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';
import { Button } from '../ui/Button.tsx';
import { Drawer } from '../ui/Drawer.tsx';
import { Pill } from '../ui/Pill.tsx';
import { Segmented } from '../ui/Segmented.tsx';
import { Switch } from '../ui/Switch.tsx';

export function MenuDrawer() {
  const { t, locale } = useT();
  const open = useApp((s) => s.menuOpen);
  const station = useApp((s) => s.station);
  const plan = useApp((s) => s.plan);
  const blocked = useApp((s) => s.blocked);
  const loading = useApp((s) => s.loadingPackage);
  const { setMenuOpen, setLocale, toggleBlocked, resetDemo, useSynthetic: backToSynthetic } = useApp.getState();
  const fileRef = useRef<HTMLInputElement>(null);
  const elevators = station.pois.filter((p) => p.category === 'elevator' && p.connectorId);
  const synthetic = station.meta.source === 'synthetic';

  return (
    <Drawer open={open} onOpenChange={setMenuOpen} title={t('menu')} closeLabel={t('close')}>
      <div className="grid gap-6 px-4 pt-3">
        <section>
          <h3 className="sn-sec__title">{t('language')}</h3>
          <Segmented
            label={t('language')}
            layoutId="lang-pill"
            value={locale}
            onChange={setLocale}
            items={[
              { value: 'ja', label: '日本語' },
              { value: 'en', label: 'English' },
            ]}
          />
        </section>

        <section>
          <h3 className="sn-sec__title">{t('dataPackage')}</h3>
          <div className="sn-card">
            <div className="flex items-center gap-2">
              <span className="sn-row__title flex-1 sn-clamp-2">{station.meta.name[locale]}</span>
              <Pill tone={synthetic ? 'neutral' : 'route'}>{synthetic ? 'SYNTHETIC' : '.knznav'}</Pill>
            </div>
            <p className="sn-sub m-0 mt-1">
              {synthetic ? t('synthetic') : `${station.floors.length} ${t('floor')} · ${station.pois.length} POI · ${station.graph.nodes.length} nodes`}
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
              {synthetic && plan ? (
                <Button
                  variant="outline"
                  block
                  onClick={async () => {
                    const { downloadSyntheticPackage } = await import('../../knznav/exportSample.ts');
                    await downloadSyntheticPackage(station, plan);
                  }}
                >
                  <Download size={18} strokeWidth={2.3} aria-hidden />
                  {t('exportSample')}
                </Button>
              ) : (
                <Button variant="outline" block onClick={backToSynthetic}>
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

        {elevators.length > 0 && (
          <section>
            <h3 className="sn-sec__title">
              {t('opsDemo')}
              <button type="button" className="sn-link" onClick={resetDemo}>
                <RotateCcw size={13} strokeWidth={2.4} aria-hidden />
                {t('resetDemo')}
              </button>
            </h3>
            <p className="sn-sub m-0 mb-2">{t('opsHint')}</p>
            <div className="sn-card py-1!">
              {elevators.map((p) => {
                const out = blocked.includes(p.connectorId!);
                return (
                  <div key={p.id} className="sn-opsrow">
                    <span className="sn-statuscard__dot" data-tone={out ? 'danger' : 'ok'} aria-hidden="true" />
                    <span className="flex-1 min-w-0">
                      <span className="sn-row__title sn-num block">{p.connectorId}</span>
                      <span className="sn-sub sn-num">
                        {p.serves?.map((id) => floorShort(station, id)).join(' · ')} · {out ? t('outOfService') : t('inService')}
                      </span>
                    </span>
                    <Switch checked={out} onChange={() => toggleBlocked(p.connectorId!)} label={`${p.connectorId} ${t('outOfService')}`} />
                  </div>
                );
              })}
            </div>
          </section>
        )}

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
