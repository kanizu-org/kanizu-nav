import { useState } from 'react';
import { Icon } from '../../icons/Icon.tsx';
import { useT } from '../../i18n/index.ts';
import { useApp } from '../../state/store.ts';
import { areaName } from '../chrome/Header.tsx';
import { SpotCard } from '../sheets/SpotCard.tsx';
import { Chip, IconButton } from '../ui/kit.tsx';
import { ScreenShell } from './Settings.tsx';

/** My Spots (X06): everything saved, newest first, with rename. */
export function MySpots() {
  const { t, locale } = useT();
  const station = useApp((s) => s.station);
  const saved = useApp((s) => s.saved);
  const [area, setArea] = useState<'all' | 'here'>('all');
  const { setScreen, openDialog } = useApp.getState();
  const pois = saved.map((id) => station.pois.find((p) => p.id === id)).filter((p) => !!p);

  return (
    <ScreenShell title={t('mySpots')} onBack={() => setScreen('settings')}>
      <div className="results__chips results__chips--pad">
        <Chip on={area === 'all'} onClick={() => setArea('all')}>
          {t('allAreas')}
        </Chip>
        <Chip on={area === 'here'} onClick={() => setArea('here')}>
          {areaName(station.meta.name[locale], locale)}
        </Chip>
      </div>
      {pois.length ? (
        <ul className="results__list">
          {pois.map((p) => (
            <SpotCard key={p.id} poi={p} footer={<IconButton icon="edit" label={t('rename')} className="spot__edit" onClick={() => openDialog({ kind: 'myspot-rename', poiId: p.id })} />} />
          ))}
        </ul>
      ) : (
        <div className="empty">
          <Icon name="myspot" size={40} />
          <p className="empty__title">{t('mySpotsEmpty')}</p>
          <p className="empty__hint">{t('mySpotsEmptyHint')}</p>
        </div>
      )}
    </ScreenShell>
  );
}
