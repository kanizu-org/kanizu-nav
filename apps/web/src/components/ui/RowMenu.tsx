import { Menu } from '@base-ui/react/menu';
import type { ReactNode } from 'react';

export interface RowMenuItem {
  label: string;
  icon?: ReactNode;
  /** `danger` for an action that removes something. */
  tone?: 'danger';
  onSelect(): void;
}

/**
 * The secondary actions of a list row, behind one "more" button, on Base UI's Menu:
 * focus management, arrow keys, Escape and outside-press come from the primitive.
 * One 44 px target replaces a row of icon buttons, so the row's title keeps its width.
 */
export function RowMenu({ label, items, children }: { label: string; items: RowMenuItem[]; children: ReactNode }) {
  return (
    <Menu.Root>
      <Menu.Trigger className="sn-icon-btn sn-icon-btn--sm" aria-label={label} title={label} data-sheet-ignore>
        {children}
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Positioner className="sn-menu__positioner" side="bottom" align="end" sideOffset={6} collisionPadding={12}>
          <Menu.Popup className="sn-menu">
            {items.map((it) => (
              <Menu.Item key={it.label} className="sn-menu__item" data-tone={it.tone} onClick={it.onSelect}>
                {it.label}
                {it.icon}
              </Menu.Item>
            ))}
          </Menu.Popup>
        </Menu.Positioner>
      </Menu.Portal>
    </Menu.Root>
  );
}
