import { Dialog } from '@base-ui/react/dialog';
import { X } from 'lucide-react';
import { useEffect, useState, type FormEvent, type ReactNode } from 'react';
import { pickL10n } from '../../i18n/lang.ts';
import { useT } from '../../i18n/index.ts';
import { useApp } from '../../state/store.ts';
import type { QuickPickItem } from '../../wasm/types.ts';
import { Button } from './Button.tsx';

export interface DialogChoice {
  id: string;
  label: string;
  variant?: 'primary' | 'tinted' | 'soft' | 'ink' | 'danger';
  onSelect: () => void;
}

/**
 * Shape 1: Informational alert dialog with a single dismiss/OK action.
 * Built on Base UI `Dialog.Portal` matching Sta.Navi material/radius/typography tokens.
 */
export function SnAlertDialog({
  open,
  title,
  body,
  dismissLabel,
  onClose,
  testId,
}: {
  open: boolean;
  title: string;
  body?: string;
  dismissLabel?: string;
  onClose: () => void;
  testId?: string;
}) {
  const { t, lang } = useT();
  return (
    <Dialog.Root
      open={open}
      onOpenChange={(next) => {
        if (!next) onClose();
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop forceRender className="sn-modal-backdrop" />
        <Dialog.Viewport className="sn-modal-viewport">
          <Dialog.Popup className="sn-modal-card sn-modal-card--compact" lang={lang} data-testid={testId}>
            <Dialog.Title className="sn-h1 m-0">{title}</Dialog.Title>
            {body && <Dialog.Description className="sn-sub m-0 mt-2">{body}</Dialog.Description>}
            <div className="mt-5">
              <Button variant="primary" block onClick={onClose}>
                {dismissLabel ?? t('dialogOk')}
              </Button>
            </div>
          </Dialog.Popup>
        </Dialog.Viewport>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

/**
 * Shape 2: Confirmation dialog with Cancel + primary or destructive action.
 */
export function SnConfirmDialog({
  open,
  title,
  body,
  confirmLabel,
  cancelLabel,
  destructive = false,
  onConfirm,
  onCancel,
  testId,
}: {
  open: boolean;
  title: string;
  body?: string;
  confirmLabel: string;
  cancelLabel?: string;
  destructive?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
  testId?: string;
}) {
  const { t, lang } = useT();
  return (
    <Dialog.Root
      open={open}
      onOpenChange={(next) => {
        if (!next) onCancel();
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop forceRender className="sn-modal-backdrop" />
        <Dialog.Viewport className="sn-modal-viewport">
          <Dialog.Popup className="sn-modal-card sn-modal-card--compact" lang={lang} data-testid={testId}>
            <Dialog.Title className="sn-h1 m-0">{title}</Dialog.Title>
            {body && <Dialog.Description className="sn-sub m-0 mt-2">{body}</Dialog.Description>}
            <div className="mt-5 flex gap-2">
              <Button variant="soft" className="flex-1" onClick={onCancel}>
                {cancelLabel ?? t('cancel')}
              </Button>
              <Button variant={destructive ? 'danger' : 'primary'} className="flex-1" onClick={onConfirm}>
                {confirmLabel}
              </Button>
            </div>
          </Dialog.Popup>
        </Dialog.Viewport>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

/**
 * Shape 3: Action-choice dialog with stacked choices + Cancel.
 * Used for No-position locate ("Pick where I am" / Cancel) and
 * fare-gate disambiguation ("Inside gates" / "Outside gates" / Cancel).
 */
export function SnChoiceDialog({
  open,
  title,
  body,
  choices,
  cancelLabel,
  onCancel,
  children,
  testId,
}: {
  open: boolean;
  title: string;
  body?: string;
  choices: DialogChoice[];
  cancelLabel?: string;
  onCancel: () => void;
  children?: ReactNode;
  testId?: string;
}) {
  const { t, lang } = useT();
  return (
    <Dialog.Root
      open={open}
      onOpenChange={(next) => {
        if (!next) onCancel();
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop forceRender className="sn-modal-backdrop" />
        <Dialog.Viewport className="sn-modal-viewport">
          <Dialog.Popup className="sn-modal-card sn-modal-card--compact" lang={lang} data-testid={testId}>
            <div className="sn-modal-head">
              <Dialog.Title className="sn-h1 flex-1 m-0">{title}</Dialog.Title>
              <Dialog.Close className="sn-icon-btn sn-icon-btn--soft sn-icon-btn--sm" aria-label={t('close')}>
                <X size={18} strokeWidth={2.4} aria-hidden />
              </Dialog.Close>
            </div>
            {body && <Dialog.Description className="sn-sub m-0 mt-2">{body}</Dialog.Description>}
            {children}
            <div className="mt-4 grid gap-2">
              {choices.map((choice) => (
                <Button
                  key={choice.id}
                  variant={choice.variant ?? 'soft'}
                  block
                  data-testid={choice.id}
                  onClick={choice.onSelect}
                >
                  {choice.label}
                </Button>
              ))}
              <Button variant="soft" block onClick={onCancel}>
                {cancelLabel ?? t('cancel')}
              </Button>
            </div>
          </Dialog.Popup>
        </Dialog.Viewport>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

/**
 * Global Tier 0 Fix Location dialog (accessible from Browse, Route Preview, and Active Nav).
 * Offers quick picks (`position.quick_picks`), fare-gate zone confirmation (`position.confirm_zone`),
 * and map-tap placement (`position.pin`).
 */
export function FixLocationDialog() {
  const { t, lang } = useT();
  const open = useApp((s) => s.fixModalOpen);
  const station = useApp((s) => s.station);
  const quickPicks = useApp((s) => s.quickPicks);
  const zoneAmbiguous = useApp((s) => s.zoneAmbiguous);
  const positionAvailable = useApp((s) => s.positionAvailable);
  const { closeFixModal, applyFixQuickPick, scanAnchor, confirmFixZone, startMapPick, showToast, openClearPositionConfirm } = useApp.getState();
  const [signCode, setSignCode] = useState('');
  const [signCodeError, setSignCodeError] = useState(false);

  useEffect(() => {
    if (!open) {
      setSignCode('');
      setSignCodeError(false);
    }
  }, [open]);

  const onSubmitSignCode = (e: FormEvent) => {
    e.preventDefault();
    const trimmed = signCode.trim();
    if (!trimmed) return;
    const res = scanAnchor(trimmed, { asCode: true });
    if (res.ok) {
      setSignCode('');
      setSignCodeError(false);
      showToast(t('positionUpdatedToast'));
    } else {
      setSignCodeError(true);
    }
  };

  const floorShortOf = (levelId: string): string => {
    const canon = station.levelAlias[levelId] ?? levelId;
    return station.floors.find((f) => f.levelId === canon || f.levelId === levelId)?.shortName ?? levelId;
  };

  const quickPickLabel = (item: QuickPickItem): string => {
    if (item.name) return pickL10n(item.name, lang);
    if (lang === 'ja') return item.label_ja || item.label_en || item.kind;
    return item.label_en || item.label_ja || item.kind;
  };

  return (
    <Dialog.Root
      open={open}
      onOpenChange={(next) => {
        if (!next) closeFixModal();
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop forceRender className="sn-modal-backdrop" />
        <Dialog.Viewport className="sn-modal-viewport">
          <Dialog.Popup className="sn-modal-card sn-modal-card--doc" lang={lang} data-testid="fix-location-dialog">
            <div className="sn-modal-head">
              <Dialog.Title className="sn-h1 flex-1 m-0">{t('fixSheetTitle')}</Dialog.Title>
              <Dialog.Close className="sn-icon-btn sn-icon-btn--soft sn-icon-btn--sm" aria-label={t('close')}>
                <X size={18} strokeWidth={2.4} aria-hidden />
              </Dialog.Close>
            </div>
            <Dialog.Description className="sn-sub m-0 mt-2">{t('fixSheetHint')}</Dialog.Description>
            <div className="sn-modal-body mt-3 grid gap-3">
              <form className="sn-signcode-form" onSubmit={onSubmitSignCode} data-testid="sign-code-form">
                <label className="sn-signcode-form__label" htmlFor="sn-sign-code-input">
                  {t('signCodeLabel')}
                </label>
                <div className="sn-signcode-form__row">
                  <input
                    id="sn-sign-code-input"
                    type="text"
                    className="sn-signcode-form__input"
                    value={signCode}
                    onChange={(e) => {
                      setSignCode(e.target.value);
                      if (signCodeError) setSignCodeError(false);
                    }}
                    placeholder={t('signCodePlaceholder')}
                    autoComplete="off"
                    autoCapitalize="characters"
                    spellCheck={false}
                    aria-invalid={signCodeError || undefined}
                    data-testid="sign-code-input"
                  />
                  <Button
                    type="submit"
                    size="sm"
                    variant="primary"
                    disabled={!signCode.trim()}
                    data-testid="sign-code-submit"
                  >
                    {t('signCodeSubmit')}
                  </Button>
                </div>
                {signCodeError && (
                  <p className="sn-signcode-form__err" role="alert" data-testid="sign-code-error">
                    {t('signCodeNotFound')}
                  </p>
                )}
              </form>

              {(station.hasZones || zoneAmbiguous) && (
                <div className="flex gap-2">
                  <Button
                    size="sm"
                    variant={zoneAmbiguous ? 'primary' : 'soft'}
                    className="flex-1"
                    onClick={() => {
                      confirmFixZone(true);
                      showToast(t('zoneConfirmedToast'));
                    }}
                  >
                    {t('paidZone')}
                  </Button>
                  <Button
                    size="sm"
                    variant={zoneAmbiguous ? 'tinted' : 'soft'}
                    className="flex-1"
                    onClick={() => {
                      confirmFixZone(false);
                      showToast(t('zoneConfirmedToast'));
                    }}
                  >
                    {t('freeZone')}
                  </Button>
                </div>
              )}

              {quickPicks.length > 0 && (
                <div className="sn-about-list">
                  {quickPicks.map((item) => (
                    <button
                      key={item.poi_id ?? `node-${item.node_id}`}
                      type="button"
                      className="sn-row sn-about-row"
                      onClick={() => {
                        applyFixQuickPick(item);
                        showToast(t('positionUpdatedToast'));
                      }}
                    >
                      <span className="sn-row__title flex-1 truncate">{quickPickLabel(item)}</span>
                      <span className="sn-sign text-xs opacity-75 shrink-0">{floorShortOf(item.level_id)}</span>
                    </button>
                  ))}
                </div>
              )}

              <Button
                variant="tinted"
                block
                onClick={() => {
                  closeFixModal();
                  startMapPick('teleport');
                }}
              >
                {t('pickOnMap')}
              </Button>

              {positionAvailable && (
                <Button variant="soft" block data-testid="clear-position" onClick={openClearPositionConfirm}>
                  {t('clearPosition')}
                </Button>
              )}
            </div>
          </Dialog.Popup>
        </Dialog.Viewport>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
