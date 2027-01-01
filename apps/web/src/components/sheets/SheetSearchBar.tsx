import { ChevronLeft, Search, X } from 'lucide-react';
import { useEffect, useRef } from 'react';
import { useT } from '../../i18n/index.ts';
import { useApp } from '../../state/store.ts';
import { useWorld } from '../../state/world.ts';
import { IconButton } from '../ui/IconButton.tsx';

/**
 * The search field: at the top of the bottom sheet on a phone (inside thumb reach), at the
 * top of the sidebar on desktop. Stays mounted across `home` and `search` modes so tapping it expands the sheet to `full`
 * with instant keyboard focus and zero visual jump.
 */
export function SheetSearchBar() {
  const { t } = useT();
  const mode = useApp((s) => s.mode);
  const query = useApp((s) => s.query);
  const pick = useApp((s) => s.pick);
  const { setQuery, openSearch, submitSearch, back } = useApp.getState();
  const inputRef = useRef<HTMLInputElement>(null);
  const searching = mode === 'search';

  useEffect(() => {
    if (searching) {
      // Auto-focus when entering search programmatically (e.g. from route endpoints).
      const id = requestAnimationFrame(() => inputRef.current?.focus());
      return () => cancelAnimationFrame(id);
    }
    inputRef.current?.blur();
  }, [searching, pick]);

  const world = useWorld(s => s.snapshot !== null);
  const placeholder = pick === 'from' ? t('searchFrom') : pick === 'to' ? t('searchTo') : world ? t('worldSearch') : t('searchPlaceholder');

  return (
    <div className="sn-sheet-search-wrap px-4 pb-2.5">
      <div className="sn-sheet-search" role="search" data-searching={searching}>
        {searching && pick ? (
          <IconButton label={t('back')} className="sn-icon-btn--sm" onClick={back} data-sheet-ignore>
            <ChevronLeft size={22} strokeWidth={2.4} aria-hidden />
          </IconButton>
        ) : (
          <span className="sn-sheet-search__icon" aria-hidden="true">
            <Search size={18} strokeWidth={2.3} />
          </span>
        )}
        <input
          ref={inputRef}
          className="sn-sheet-search__input"
          type="search"
          inputMode="search"
          enterKeyHint="search"
          autoComplete="off"
          autoCorrect="off"
          autoCapitalize="off"
          spellCheck={false}
          data-sheet-ignore
          id="sn-search-input"
          aria-controls={searching ? 'sn-search-results' : undefined}
          aria-label={placeholder}
          placeholder={placeholder}
          value={searching ? query : ''}
          onChange={(e) => {
            if (!searching) openSearch(null);
            setQuery(e.target.value);
          }}
          onClick={() => {
            if (!searching) openSearch(null);
          }}
          onFocus={() => {
            if (!searching) openSearch(null);
          }}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing) return;
            if (e.key === 'Escape') {
              e.preventDefault();
              back();
              return;
            }
            const results = document.querySelectorAll<HTMLButtonElement>('#sn-search-results button:not(:disabled)');
            if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
              e.preventDefault();
              results[e.key === 'ArrowDown' ? 0 : results.length - 1]?.focus();
            }
            if (e.key === 'Enter') {
              e.preventDefault();
              if (world && !pick && results.length) {
                results[0].click();
                return;
              }
              e.currentTarget.blur();
              if (searching && !pick && query.trim()) {
                submitSearch(query);
              }
            }
          }}
        />
        {searching && query !== '' && (
          <IconButton
            label={t('clear')}
            className="sn-icon-btn--sm"
            data-sheet-ignore
            onClick={() => {
              setQuery('');
              inputRef.current?.focus();
            }}
          >
            <X size={17} strokeWidth={2.4} aria-hidden />
          </IconButton>
        )}
      </div>
      {searching && (
        <button type="button" className="sn-sheet-search__cancel" data-sheet-ignore onClick={back}>
          {t('cancel')}
        </button>
      )}
    </div>
  );
}
