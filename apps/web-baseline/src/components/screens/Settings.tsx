import { useRef, type ReactNode } from 'react';
import { Icon, type IconName } from '../../icons/Icon.tsx';
import { useT } from '../../i18n/index.ts';
import { isPackageFile, openPackage } from '../../knznav/open.ts';
import { useApp } from '../../state/store.ts';
import { Button, IconButton, Toggle } from '../ui/kit.tsx';

export function ScreenShell({ title, children, onBack }: { title: string; children: ReactNode; onBack(): void }) {
  const { t } = useT();
  return (
    <div className="screenwrap" onPointerDown={(e) => e.target === e.currentTarget && onBack()}>
      <section className="screen" aria-label={title}>
        <header className="screen__bar">
          <IconButton icon="arrow_back" label={t('back')} onClick={onBack} />
          <h1 className="screen__title">{title}</h1>
        </header>
        <div className="screen__body">{children}</div>
      </section>
    </div>
  );
}

function Row({ icon, label, hint, children, onClick }: { icon?: IconName; label: string; hint?: string; children?: ReactNode; onClick?(): void }) {
  const body = (
    <>
      {icon && <Icon name={icon} />}
      <span className="row__text">
        <span className="row__label">{label}</span>
        {hint && <span className="row__hint">{hint}</span>}
      </span>
      {children}
    </>
  );
  return onClick ? (
    <button type="button" className="row" onClick={onClick}>
      {body}
      <Icon name="arrow_forward" size={20} className="row__chev" />
    </button>
  ) : (
    <div className="row">{body}</div>
  );
}

/** Settings (X02). The prototype's operations controls live at the bottom, out of the way. */
export function Settings() {
  const { t } = useT();
  const locale = useApp((s) => s.locale);
  const station = useApp((s) => s.station);
  const blocked = useApp((s) => s.blocked);
  const positionAvailable = useApp((s) => s.positionAvailable);
  const notifyDeals = useApp((s) => s.notifyDeals);
  const notifyOnMap = useApp((s) => s.notifyOnMap);
  const loading = useApp((s) => s.loadingPackage);
  const saved = useApp((s) => s.saved);
  const fileRef = useRef<HTMLInputElement>(null);
  const { setScreen, setLocale, setNotify, toggleBlocked, setPositionAvailable, useSynthetic, openDialog, showToast, resetDemo } = useApp.getState();
  const lifts = station.pois.filter((p) => p.category === 'elevator' && p.connectorId).slice(0, 2);
  const isPackage = station.meta.source === 'knznav';

  const exportSample = async () => {
    const { plan } = useApp.getState();
    if (!plan) return;
    const { downloadSyntheticPackage } = await import('../../knznav/exportSample.ts');
    await downloadSyntheticPackage(station, plan);
    showToast(t('exported'));
  };

  return (
    <ScreenShell title={t('settings')} onBack={() => setScreen(null)}>
      <div className="group">
        <Row icon="language" label={t('language')}>
          <span className="select">
            <select value={locale} aria-label={t('language')} onChange={(e) => setLocale(e.target.value as 'ja' | 'en')}>
              <option value="ja">日本語</option>
              <option value="en">English</option>
            </select>
            <Icon name="drop_down" />
          </span>
        </Row>
        <Row icon="myspot" label={t('mySpots')} hint={saved.length ? `${saved.length}` : undefined} onClick={() => setScreen('myspots')} />
      </div>

      <h2 className="group__title">{t('notifySection')}</h2>
      <div className="group">
        <Row label={t('notifyDeals')}>
          <Toggle checked={notifyDeals} onChange={(v) => setNotify('notifyDeals', v)} label={t('notifyDeals')} />
        </Row>
        <Row label={t('notifyOnMap')}>
          <Toggle checked={notifyOnMap} onChange={(v) => setNotify('notifyOnMap', v)} label={t('notifyOnMap')} />
        </Row>
      </div>

      <h2 className="group__title">{t('aboutSection')}</h2>
      <div className="group">
        <Row label={t('aboutTitle')} onClick={() => openDialog({ kind: 'about' })} />
        <Row label={t('terms')} onClick={() => openDialog({ kind: 'external', title: t('terms') })} />
        <Row label={t('privacy')} onClick={() => openDialog({ kind: 'external', title: t('privacy') })} />
      </div>

      <h2 className="group__title">{t('opsSection')}</h2>
      <p className="group__note">{t('opsNote')}</p>
      <div className="group">
        {lifts.map((p) => (
          <Row key={p.id} icon="elevator" label={`${p.connectorId} ${t('outage')}`} hint={t(p.name)}>
            <Toggle checked={blocked.includes(p.connectorId!)} onChange={() => toggleBlocked(p.connectorId!)} label={`${p.connectorId} ${t('outage')}`} />
          </Row>
        ))}
        <Row icon="navi" label={t('noGps')} hint={t('noGpsHint')}>
          <Toggle checked={!positionAvailable} onChange={(v) => setPositionAvailable(!v)} label={t('noGps')} />
        </Row>
      </div>

      <div className="group group--pad">
        <p className="row__label">{t('packageTitle')}</p>
        <p className="row__hint">{isPackage ? `${t('packageLoaded')}: ${station.meta.name[locale]}` : t('packageHint')}</p>
        <div className="group__buttons">
          <Button variant="secondary" size="s" disabled={loading} onClick={() => fileRef.current?.click()}>
            {loading ? t('loading') : t('packageOpen')}
          </Button>
          {isPackage ? (
            <Button variant="secondary" size="s" onClick={useSynthetic}>
              {t('packageReset')}
            </Button>
          ) : (
            <Button variant="tertiary" size="s" onClick={() => void exportSample()}>
              {t('packageExport')}
            </Button>
          )}
          <Button variant="tertiary" size="s" onClick={resetDemo}>
            {t('opsReset')}
          </Button>
        </div>
        <input
          ref={fileRef}
          type="file"
          accept=".knznav,.zip,application/zip"
          hidden
          onChange={(e) => {
            const file = Array.from(e.target.files ?? []).find(isPackageFile) ?? e.target.files?.[0];
            e.target.value = '';
            if (file) {
              setScreen(null);
              void openPackage(file);
            }
          }}
        />
      </div>

      <p className="screen__foot">
        Sta.Navi prototype · {t('syntheticNote')}
        <br />
        Ver. 0.2.0
      </p>
    </ScreenShell>
  );
}
