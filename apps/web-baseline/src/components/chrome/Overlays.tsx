import { useEffect, useRef, useState, type ReactNode } from 'react';
import { Icon } from '../../icons/Icon.tsx';
import { useT } from '../../i18n/index.ts';
import { spotName } from '../../state/derived.ts';
import { MYSPOT_LIMIT, MYSPOT_NAME_MAX, useApp } from '../../state/store.ts';
import { Button } from '../ui/kit.tsx';
import { areaName } from './Header.tsx';

/** One line of feedback above the sheet; it leaves by itself. */
export function Toast() {
  const toast = useApp((s) => s.toast);
  useEffect(() => {
    if (!toast) return;
    const id = setTimeout(() => useApp.getState().clearToast(toast.id), 3200);
    return () => clearTimeout(id);
  }, [toast]);
  return (
    <div className="toastwrap" aria-live="polite" aria-atomic="true">
      {toast && (
        <div key={toast.id} className="toast" role="status">
          {toast.text}
        </div>
      )}
    </div>
  );
}

function Shell({ title, children, actions, onClose }: { title: string; children?: ReactNode; actions: ReactNode; onClose(): void }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const prev = document.activeElement as HTMLElement | null;
    (ref.current?.querySelector<HTMLElement>('input, [data-autofocus]') ?? ref.current)?.focus();
    const key = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    document.addEventListener('keydown', key);
    return () => {
      document.removeEventListener('keydown', key);
      prev?.focus?.();
    };
  }, [onClose]);
  return (
    <div className="overlay" onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
      <div ref={ref} className="dialog" role="dialog" aria-modal="true" aria-label={title} tabIndex={-1}>
        <h2 className="dialog__title">{title}</h2>
        {children}
        <div className="dialog__actions">{actions}</div>
      </div>
    </div>
  );
}

function SpotNameDialog({ poiId, rename }: { poiId: string; rename: boolean }) {
  const { t, locale } = useT();
  const station = useApp((s) => s.station);
  const savedNames = useApp((s) => s.savedNames);
  const poi = station.pois.find((p) => p.id === poiId);
  const [name, setName] = useState(() => (poi ? spotName(poi, savedNames, locale) : ''));
  const { openDialog, saveSpot, renameSpot, showToast } = useApp.getState();
  const close = () => openDialog(null);
  if (!poi) return null;
  const submit = () => {
    const value = name.trim() || poi.name[locale];
    if (rename) {
      renameSpot(poi.id, value);
      showToast(t('mySpotRenamed'));
    } else {
      saveSpot(poi.id, value);
      showToast(t('mySpotAdded'));
    }
    close();
  };
  return (
    <Shell
      title={t(rename ? 'mySpotRenameTitle' : 'mySpotAddTitle')}
      onClose={close}
      actions={
        <>
          <Button variant="secondary" size="l" onClick={close}>
            {t('cancel')}
          </Button>
          <Button size="l" onClick={submit}>
            {t(rename ? 'save' : 'register')}
          </Button>
        </>
      }
    >
      <div className="dialog__field">
        <input
          className="textfield"
          value={name}
          maxLength={MYSPOT_NAME_MAX}
          placeholder={t('mySpotNamePlaceholder')}
          aria-label={t('mySpotNamePlaceholder')}
          onChange={(e) => setName(e.target.value)}
          onKeyDown={(e) => e.key === 'Enter' && !e.nativeEvent.isComposing && submit()}
        />
        <p className="dialog__caption">{t('mySpotNameCaption')}</p>
      </div>
    </Shell>
  );
}

/** Every modal the app can raise; at most one at a time. */
export function Dialogs() {
  const { t, locale } = useT();
  const dialog = useApp((s) => s.dialog);
  const station = useApp((s) => s.station);
  const { openDialog, focusSearch, startMapPick, planRoute } = useApp.getState();
  const close = () => openDialog(null);
  if (!dialog) return null;

  if (dialog.kind === 'myspot-add' || dialog.kind === 'myspot-rename') return <SpotNameDialog key={dialog.poiId} poiId={dialog.poiId} rename={dialog.kind === 'myspot-rename'} />;

  const ok = (
    <Button size="l" data-autofocus onClick={close}>
      {t('ok')}
    </Button>
  );

  if (dialog.kind === 'myspot-limit') {
    return (
      <Shell title={t('mySpotLimitTitle')} onClose={close} actions={ok}>
        <p className="dialog__body">{t('mySpotLimitBody').replace('{n}', String(MYSPOT_LIMIT))}</p>
      </Shell>
    );
  }
  if (dialog.kind === 'no-gps') {
    const s = useApp.getState();
    const routing = s.mode === 'route';
    const target = dialog.which ?? 'from';
    return (
      <Shell
        title={t('noGpsTitle')}
        onClose={close}
        actions={
          routing ? (
            <>
              <Button
                variant="secondary"
                size="l"
                onClick={() => {
                  close();
                  startMapPick(target);
                }}
              >
                {t('pickOnMap')}
              </Button>
              <Button
                size="l"
                onClick={() => {
                  close();
                  if (!s.routeTo && target === 'from') planRoute(s.selectedPoiId ?? 'here');
                  focusSearch(target);
                }}
              >
                {t(target === 'to' ? 'enterDest' : 'enterOrigin')}
              </Button>
            </>
          ) : (
            ok
          )
        }
      >
        <p className="dialog__body">{t('noGpsBody')}</p>
      </Shell>
    );
  }
  if (dialog.kind === 'external') {
    return (
      <Shell title={dialog.title} onClose={close} actions={ok}>
        <p className="dialog__body">{t('externalBody')}</p>
      </Shell>
    );
  }
  if (dialog.kind === 'area') {
    return (
      <Shell title={t('areaSelect')} onClose={close} actions={ok}>
        <ul className="arealist">
          <li data-on="true">
            <Icon name="check" size={20} />
            {areaName(station.meta.name[locale], locale)}
          </li>
        </ul>
        <p className="dialog__caption">{t('areaOnly')}</p>
      </Shell>
    );
  }
  return (
    <Shell title={t('aboutTitle')} onClose={close} actions={ok}>
      <p className="dialog__body">{t('aboutBody')}</p>
      <p className="dialog__caption">{station.meta.credits.join(' · ')}</p>
    </Shell>
  );
}
