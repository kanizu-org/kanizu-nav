import assert from 'node:assert/strict';
import { createServer } from 'vite';

// Use Vite's real SVG glob and URL loader without opening a listener.
const vite = await createServer({ server: { middlewareMode: true, hmr: false } });
try {
  const { resolveStaNaviIconUrl: icon } = await vite.ssrLoadModule('/src/icons/stanavi.tsx');
  for (const stem of [
    'bus', 'information', 'locker', 'midori_no_madoguchi', 'multipurpose_toilet',
    'smoking', 'ticket', 'toilet_man', 'toilet_woman',
  ]) {
    const file = `map_facility_${stem}.svg`;
    assert.ok(icon(stem).endsWith(`/facility/${file}`), stem);
    assert.equal(icon(`icon/map_elements/map/facility/${file}`), icon(stem));
    assert.equal(icon(null, stem), icon(stem));
  }
  assert.equal(icon('marker_toilet_man'), icon('toilet_man'));
  assert.equal(icon('poi_default_bus'), icon('bus'));
  assert.ok(icon('map_floor_access_elevator_down').endsWith('/map_floor_access_elevator_down.svg'));
  assert.ok(icon('poi_default_atm').endsWith('/poi_default_atm.svg'));
  assert.equal(icon('unknown', 'restroom'), icon('toilet'));
} finally {
  await vite.close();
}
