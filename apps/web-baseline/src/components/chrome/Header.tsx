import { useEffect, useRef } from 'react';
import { chipOf, QUICK_CHIPS, QUICK_CHIPS_PC } from '../../domain/taxonomy.ts';
import { Icon } from '../../icons/Icon.tsx';
import { useT } from '../../i18n/index.ts';
import { useApp } from '../../state/store.ts';
import { IconButton } from '../ui/kit.tsx';

/** "桜町中央駅" → "桜町中央": the header names the area, as the design does. */
export function areaName(name: string, locale: 'ja' | 'en') {
  return locale === 'ja' ? name.replace(/駅$/, '') : name.replace(/ Station$/, '');
}

export function AreaTitle({ pc }: { pc?: boolean }) {
  const { t, locale } = useT();
  const station = useApp((s) => s.station);
  const { openDialog, setScreen } = useApp.getState();
  return (
    <div className="hdr__row">
      <button type="button" className="hdr__title" data-pc={pc} onClick={() => openDialog({ kind: 'area' })} aria-label={t('areaSelect')}>
        <span>{areaName(station.meta.name[locale], locale)}</span>
        <Icon name="arrow_down" size={32} />
      </button>
      <div className="hdr__actions">
        {pc && <IconButton icon="info" label={t('about')} onClick={() => openDialog({ kind: 'about' })} />}
        <IconButton icon="setting" label={t('settings')} onClick={() => setScreen('settings')} />
      </div>
    </div>
  );
}

/** What the field shows while nobody is typing: the question the list is answering. */
function useRestingValue() {
  const { t } = useT();
  const resultsFor = useApp((s) => s.resultsFor);
  if (!resultsFor) return '';
  if (resultsFor.type === 'keyword') return resultsFor.q;
  const chip = chipOf(resultsFor.key);
  return chip ? t(chip.label) : '';
}

export function SearchBar() {
  const { t } = useT();
  const inputRef = useRef<HTMLInputElement>(null);
  const searching = useApp((s) => s.searching);
  const query = useApp((s) => s.query);
  const pick = useApp((s) => s.pick);
  const mode = useApp((s) => s.mode);
  const resting = useRestingValue();
  const { focusSearch, blurSearch, setQuery, showResults, openCategories, goHome } = useApp.getState();

  useEffect(() => {
    if (searching) inputRef.current?.focus();
  }, [searching, pick]);

  const value = searching ? query : resting;
  const submit = () => {
    const q = query.trim();
    if (!q || pick) return;
    inputRef.current?.blur();
    showResults({ type: 'keyword', q });
  };
  const clear = () => {
    if (searching) {
      setQuery('');
      inputRef.current?.focus();
    } else goHome();
  };

  return (
    <div className="searchbar" data-focus={searching}>
      <div className="searchbar__field">
        {searching ? (
          <IconButton
            icon="arrow_back"
            label={t('back')}
            className="searchbar__lead"
            onClick={() => {
              inputRef.current?.blur();
              blurSearch();
            }}
          />
        ) : (
          <span className="searchbar__lead" aria-hidden="true">
            <Icon name="search" />
          </span>
        )}
        <input
          ref={inputRef}
          className="searchbar__input"
          type="search"
          inputMode="search"
          enterKeyHint="search"
          autoComplete="off"
          autoCorrect="off"
          spellCheck={false}
          value={value}
          placeholder={t(pick === 'from' ? 'originPlaceholder' : pick === 'to' ? 'destPlaceholder' : 'searchPlaceholder')}
          aria-label={t('searchPlaceholder')}
          onFocus={() => {
            if (!useApp.getState().searching) focusSearch(pick);
          }}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.nativeEvent.isComposing) submit();
            else if (e.key === 'Escape') {
              inputRef.current?.blur();
              blurSearch();
            }
          }}
        />
        {value && <IconButton icon="close" label={t('clear')} className="searchbar__clear" onClick={clear} />}
      </div>
      <button type="button" className="searchbar__cat" data-on={mode === 'categories' && !searching} aria-label={t('categoryList')} title={t('categoryList')} onClick={() => (mode === 'categories' && !searching ? goHome() : openCategories())}>
        <Icon name="category" />
      </button>
    </div>
  );
}

export function QuickLinks({ pc }: { pc?: boolean }) {
  const { t } = useT();
  const { showResults } = useApp.getState();
  return (
    <nav className="quick" aria-label={t('quickLinks')} data-sheet-ignore>
      {(pc ? QUICK_CHIPS_PC : QUICK_CHIPS).map((key) => {
        const chip = chipOf(key)!;
        return (
          <button key={key} type="button" className="quick__link" onClick={() => showResults({ type: 'chip', key })}>
            <span>{t(chip.label)}</span>
          </button>
        );
      })}
    </nav>
  );
}
