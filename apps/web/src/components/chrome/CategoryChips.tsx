import type { CategoryId } from '../../domain/types.ts';
import { CAT_COLOR, catInk, CategoryIcon } from '../../icons/index.tsx';
import { useT } from '../../i18n/index.ts';
import { CATEGORY_LABEL } from '../../i18n/strings.ts';
import { useApp } from '../../state/store.ts';
import { Chip } from '../ui/Chip.tsx';

/** Ordered by how urgently people look for each thing inside a station. */
export const CHIP_ORDER: CategoryId[] = ['restroom', 'locker', 'elevator', 'gate', 'food', 'platform', 'exit', 'shop', 'info'];

export function CategoryChips() {
  const { t } = useT();
  const mode = useApp((s) => s.mode);
  const category = useApp((s) => s.category);
  const available = useApp((s) => s.station.pois).reduce((set, p) => set.add(p.category), new Set<CategoryId>());
  const { openCategory, goHome } = useApp.getState();
  const hidden = mode !== 'home' && mode !== 'category';
  return (
    <div className="sn-chiprow" data-hidden={hidden} aria-hidden={hidden} inert={hidden}>
      <div className="sn-chips" role="group" aria-label={t('categories')}>
        {CHIP_ORDER.filter((c) => available.has(c)).map((c) => {
          const active = mode === 'category' && category === c;
          return (
            <Chip
              key={c}
              active={active}
              icon={<CategoryIcon category={c} size={13} />}
              dotColor={CAT_COLOR[c]}
              dotInk={catInk(c)}
              onClick={() => (active ? goHome() : openCategory(c))}
            >
              {t(CATEGORY_LABEL[c])}
            </Chip>
          );
        })}
      </div>
    </div>
  );
}
