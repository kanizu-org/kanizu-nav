import { CHIP_GROUPS, MYSPOT_CHIP, SIGHTS_CHIP } from '../../domain/taxonomy.ts';
import { useT } from '../../i18n/index.ts';
import { useApp } from '../../state/store.ts';
import { Button, IconButton } from '../ui/kit.tsx';

export function SheetTitle({ title, onClose, onBack }: { title: string; onClose?(): void; onBack?(): void }) {
  const { t } = useT();
  return (
    <div className="sheet__titlerow">
      {onBack && <IconButton icon="arrow_back" label={t('back')} onClick={onBack} />}
      <h2 className="sheet__title">{title}</h2>
      {onClose && <IconButton icon="close" label={t('close')} onClick={onClose} />}
    </div>
  );
}

export function CategoriesHeader() {
  const { t } = useT();
  return <SheetTitle title={t('categoryList')} onClose={useApp.getState().goHome} />;
}

export function CategoriesBody() {
  const { t } = useT();
  const { showResults } = useApp.getState();
  return (
    <div className="cats">
      <div className="cats__chips">
        <Button variant="secondary" size="s" icon="myspot_fill" className="btn--myspot" onClick={() => showResults({ type: 'chip', key: MYSPOT_CHIP.key })}>
          {t(MYSPOT_CHIP.label)}
        </Button>
        <Button variant="secondary" size="s" onClick={() => showResults({ type: 'chip', key: SIGHTS_CHIP.key })}>
          {t(SIGHTS_CHIP.label)}
        </Button>
      </div>
      {CHIP_GROUPS.map((g) => (
        <section key={g.key} className="cats__group">
          <h3 className="cats__heading">{t(g.title)}</h3>
          <div className="cats__chips">
            {g.chips.map((c) => (
              <Button key={c.key} variant="secondary" size="s" onClick={() => showResults({ type: 'chip', key: c.key })}>
                {t(c.label)}
              </Button>
            ))}
          </div>
        </section>
      ))}
    </div>
  );
}
