import { Menu } from '@base-ui/react/menu';
import { useRef, type ReactNode } from 'react';

export interface RowMenuItem {
  label: string;
  icon?: ReactNode;
  /** `danger` for an action that removes something. */
  tone?: 'danger';
  /** The action puts focus somewhere itself (it opens an editor, say), so the menu must not send it back to its button. */
  takesFocus?: boolean;
  onSelect(): void;
}

/**
 * The secondary actions of a list row, behind one "more" button, on Base UI's Menu:
 * focus management, arrow keys, Escape and outside-press come from the primitive.
 * One 44 px target replaces a row of icon buttons, so the row's title keeps its width.
 */
export function RowMenu({ label, items, children }: { label: string; items: RowMenuItem[]; children: ReactNode }) {
  // Read when the menu closes, which can be the commit that unmounts the row: a ref, not state.
  const keepFocus = useRef(false);
  return (
    <Menu.Root
      onOpenChange={(open) => {
        if (open) keepFocus.current = false;
      }}
    >
      <Menu.Trigger className="sn-icon-btn sn-icon-btn--sm" aria-label={label} title={label} data-sheet-ignore>
        {children}
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Positioner className="sn-menu__positioner" side="bottom" align="end" sideOffset={6} collisionPadding={12}>
          <Menu.Popup className="sn-menu" finalFocus={() => !keepFocus.current}>
            {items.map((it) => (
              <Menu.Item
                key={it.label}
                className="sn-menu__item"
                data-tone={it.tone}
                onClick={() => {
                  keepFocus.current = it.takesFocus === true;
                  it.onSelect();
                }}
              >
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
