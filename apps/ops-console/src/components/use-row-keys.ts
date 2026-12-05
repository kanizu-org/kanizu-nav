'use client';

import { useEffect, useRef, useState, type RefObject } from 'react';

interface Options {
  /** Number of rows `j` / `k` move through. */
  count: number;
  /** `Enter` on the row under the cursor. */
  onEnter?: (index: number) => void;
  /** `Esc`, wherever the focus is. */
  onEscape?: () => void;
  /** The control `/` focuses. */
  filter?: RefObject<HTMLElement | null>;
}

const isTyping = (target: EventTarget | null) =>
  target instanceof HTMLElement && (target.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName));

/** Buttons, links and the like handle their own `Enter`. */
const isControl = (target: EventTarget | null) =>
  target instanceof HTMLElement && target.closest('a, button, summary, [role="button"], [role="switch"]') !== null;

/**
 * Keyboard navigation for a page's main table: `j` / `k` move a row cursor,
 * `Enter` acts on that row, `/` focuses the filter and `Esc` backs out.
 * Mark each row with `data-keyrow={index}` inside the element `rows` refers to.
 */
export function useRowKeys({ count, onEnter, onEscape, filter }: Options): { cursor: number; rows: RefObject<HTMLTableSectionElement | null> } {
  const [cursor, setCursor] = useState(-1);
  const rows = useRef<HTMLTableSectionElement | null>(null);
  const latest = useRef({ count, onEnter, onEscape, filter, cursor });
  latest.current = { count, onEnter, onEscape, filter, cursor };

  useEffect(() => {
    if (cursor >= count) setCursor(count - 1);
  }, [count, cursor]);

  useEffect(() => {
    if (cursor >= 0) rows.current?.querySelector(`[data-keyrow="${cursor}"]`)?.scrollIntoView({ block: 'nearest' });
  }, [cursor]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      // Keys pressed while an IME is composing belong to the IME: `Esc` there cancels a conversion.
      if (event.isComposing || event.keyCode === 229) return;
      if (event.defaultPrevented || event.metaKey || event.ctrlKey || event.altKey) return;
      const now = latest.current;
      if (event.key === 'Escape') {
        if (isTyping(event.target)) (event.target as HTMLElement).blur();
        now.onEscape?.();
        return;
      }
      if (isTyping(event.target)) return;
      if (event.key === 'j' || event.key === 'k') {
        if (now.count === 0) return;
        event.preventDefault();
        setCursor((current) => (event.key === 'j' ? Math.min(now.count - 1, current + 1) : Math.max(0, current < 0 ? 0 : current - 1)));
      } else if (event.key === 'Enter') {
        if (now.cursor < 0 || isControl(event.target)) return;
        event.preventDefault();
        now.onEnter?.(now.cursor);
      } else if (event.key === '/' && now.filter?.current) {
        event.preventDefault();
        now.filter.current.focus();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  return { cursor, rows };
}
