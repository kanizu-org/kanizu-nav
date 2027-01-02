import { useT } from '../../i18n/index.ts';
import { DemoWalkPanel } from './DemoWalkPanel.tsx';
import { OpsPanel } from './OpsPanel.tsx';

/** The operations demo and the walk simulator, as the sidebar and the phone popover show them. */
export function DevPanels({ onAction }: { onAction(): void }) {
  const { t } = useT();
  return (
    <>
      <OpsPanel />
      <div className="sn-popover-sep" aria-hidden="true" />
      <div className="sn-sec__title mb-1">{t('demoWalkSimulator')}</div>
      <DemoWalkPanel onAction={onAction} />
    </>
  );
}
