import { Drawer as BaseDrawer } from '@base-ui/react/drawer';
import { X } from 'lucide-react';
import type { ReactNode } from 'react';

/**
 * Modal sheet for secondary surfaces (menu, ops panel) on Base UI's Drawer:
 * focus trap, scroll lock, Escape and swipe-to-dismiss come from the primitive;
 * the motion is ours (see .sn-drawer__* in app.css).
 */
export function Drawer({
  open,
  onOpenChange,
  title,
  description,
  closeLabel,
  children,
}: {
  open: boolean;
  onOpenChange(open: boolean): void;
  title: string;
  description?: string;
  closeLabel: string;
  children: ReactNode;
}) {
  return (
    <BaseDrawer.Root open={open} onOpenChange={(o) => onOpenChange(o)}>
      <BaseDrawer.Portal>
        <BaseDrawer.Backdrop className="sn-drawer__backdrop" />
        <BaseDrawer.Viewport className="sn-drawer__viewport">
          <BaseDrawer.Popup className="sn-drawer__popup">
            <BaseDrawer.Content>
              <div className="sn-sheet__handle" aria-hidden="true" />
              <div className="flex items-center gap-2 pl-4 pr-2">
                <BaseDrawer.Title className="sn-h1 flex-1">{title}</BaseDrawer.Title>
                <BaseDrawer.Close className="sn-icon-btn sn-icon-btn--soft sn-icon-btn--sm" aria-label={closeLabel}>
                  <X size={18} strokeWidth={2.4} aria-hidden />
                </BaseDrawer.Close>
              </div>
              {description && <BaseDrawer.Description className="sn-sub px-4">{description}</BaseDrawer.Description>}
              {children}
            </BaseDrawer.Content>
          </BaseDrawer.Popup>
        </BaseDrawer.Viewport>
      </BaseDrawer.Portal>
    </BaseDrawer.Root>
  );
}
