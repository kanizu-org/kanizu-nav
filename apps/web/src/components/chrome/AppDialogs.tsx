import { useT } from '../../i18n/index.ts';
import { useApp } from '../../state/store.ts';
import { FixLocationDialog, SnAlertDialog, SnChoiceDialog, SnConfirmDialog } from '../ui/Dialog.tsx';

/** Every app-wide dialog. Mounted closed once its chunk is here, so each one opens with its own motion. */
export function AppDialogs() {
  const { t } = useT();
  const noPositionDialogOpen = useApp((s) => s.noPositionDialogOpen);
  const zoneDialogOpen = useApp((s) => s.zoneDialogOpen);
  const clearPositionConfirmOpen = useApp((s) => s.clearPositionConfirmOpen);
  const alertDialog = useApp((s) => s.alertDialog);
  const {
    closeNoPositionDialog,
    closeZoneDialog,
    openFixModal,
    confirmFixZone,
    showToast,
    closeClearPositionConfirm,
    clearPosition,
    dismissAlert,
  } = useApp.getState();

  return (
    <>
      <FixLocationDialog />
      <SnChoiceDialog
        open={noPositionDialogOpen}
        title={t('noPosition')}
        body={t('noPositionBody')}
        testId="no-position-dialog"
        onCancel={closeNoPositionDialog}
        choices={[
          {
            id: 'no-position-pick',
            label: t('pickWhereIAm'),
            variant: 'primary',
            onSelect: () => {
              closeNoPositionDialog();
              openFixModal();
            },
          },
        ]}
      />
      <SnChoiceDialog
        open={zoneDialogOpen}
        title={t('zoneAmbiguousPrompt')}
        body={t('zoneAmbiguousBody')}
        testId="zone-disambiguation-dialog"
        onCancel={closeZoneDialog}
        choices={[
          {
            id: 'zone-choice-inside',
            label: t('paidZone'),
            variant: 'primary',
            onSelect: () => {
              confirmFixZone(true);
              showToast(t('zoneConfirmedToast'));
            },
          },
          {
            id: 'zone-choice-outside',
            label: t('freeZone'),
            variant: 'tinted',
            onSelect: () => {
              confirmFixZone(false);
              showToast(t('zoneConfirmedToast'));
            },
          },
        ]}
      />
      <SnConfirmDialog
        open={clearPositionConfirmOpen}
        title={t('clearPosition')}
        body={t('clearPositionConfirm')}
        confirmLabel={t('clearPosition')}
        destructive
        testId="clear-position-confirm"
        onCancel={closeClearPositionConfirm}
        onConfirm={clearPosition}
      />
      <SnAlertDialog
        open={alertDialog !== null}
        title={alertDialog?.title ?? ''}
        body={alertDialog?.body}
        testId="app-alert-dialog"
        onClose={dismissAlert}
      />
    </>
  );
}
