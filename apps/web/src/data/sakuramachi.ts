/**
 * 桜町中央 / Sakuramachi Central — a 100 % synthetic five-level mega-hub.
 *
 * Nothing here is derived from a real station, operator, tenant or brand.
 * Coordinates are local ENU metres (x east, y north). The same declarations
 * drive three things so they can never drift apart:
 *   1. the walking graph (nodes / edges / via polylines),
 *   2. the POI index (shared UUIDs), and
 *   3. the architectural plan the 3D builder extrudes.
 */
import type {
  CategoryId,
  CrowdLevel,
  EdgeMarker,
  FareZone,
  Floor,
  Hours,
  L10n,
  Line,
  LockerInfo,
  LuggageCounter,
  NavEdge,
  NavNode,
  NodeKind,
  Poi,
  RestroomAmenities,
  Station,
} from '../domain/types.ts';
import type { ConnectorPlan, FloorPlan, RampConnectorPlan, Rect, StationPlan, UnitTone } from './plan.ts';
import { seededUuid } from './uuid.ts';

type LevelKey = 'B2F' | 'B1F' | '1F' | 'M2F' | '2F';

const Z: Record<LevelKey, number> = { B2F: -11, B1F: -5.5, '1F': 0, M2F: 4, '2F': 8 };
const LEVEL: Record<LevelKey, string> = {
  B2F: seededUuid('level/B2F'),
  B1F: seededUuid('level/B1F'),
  '1F': seededUuid('level/1F'),
  M2F: seededUuid('level/M2F'),
  '2F': seededUuid('level/2F'),
};

const LINE_COLORS = { aoba: '#1e88d2', midorigaoka: '#2a9652', express: '#3d43a8' };

const STAIR_FACTOR = 1.6;
const ESCALATOR_FACTOR = 0.85;
const ELEVATOR_ONE = 48;
const ELEVATOR_TWO = 55;
const GATE_DELAY = 3;
/** A moving walkway carries you: it costs less walking time than its length. */
const WALKWAY_FACTOR = 0.6;

const l = (ja: string, en: string): L10n => ({ ja, en });

class Builder {
  nodes: NavNode[] = [];
  edges: NavEdge[] = [];
  pois: Poi[] = [];
  edgeMarkers: EdgeMarker[] = [];
  private names = new Map<string, number>();
  private levelOf = new Map<number, LevelKey>();
  floors: Record<LevelKey, FloorPlan>;
  connectors: ConnectorPlan[] = [];
  private units = new Map<string, { rect: Rect; level: LevelKey; unitId: string }>();

  constructor() {
    const mk = (k: LevelKey): FloorPlan => ({
      levelId: LEVEL[k],
      outlines: [],
      holes: [],
      zones: [],
      walls: [],
      rails: [],
      units: [],
      gates: [],
      tracks: [],
      tactile: [],
    });
    this.floors = { B2F: mk('B2F'), B1F: mk('B1F'), '1F': mk('1F'), M2F: mk('M2F'), '2F': mk('2F') };
  }

  node(name: string, level: LevelKey, x: number, y: number, kind: NodeKind = 'walk'): number {
    if (this.names.has(name)) throw new Error(`duplicate node ${name}`);
    const id = this.nodes.length;
    this.nodes.push({ id, x, y, z: Z[level], levelId: LEVEL[level], kind });
    this.names.set(name, id);
    this.levelOf.set(id, level);
    return id;
  }

  id(name: string): number {
    const id = this.names.get(name);
    if (id == null) throw new Error(`unknown node ${name}`);
    return id;
  }

  private push(e: Omit<NavEdge, 'id'>) {
    this.edges.push({ id: this.edges.length, ...e });
  }

  walk(a: string, b: string, o: { paid?: boolean; outdoor?: boolean } = {}) {
    const na = this.nodes[this.id(a)];
    const nb = this.nodes[this.id(b)];
    this.push({
      from: na.id,
      to: nb.id,
      costM: Math.hypot(nb.x - na.x, nb.y - na.y),
      stepFree: true,
      oneWay: false,
      fareGate: false,
      paidZone: o.paid ?? false,
      connector: null,
      outdoor: o.outdoor || undefined,
    });
  }

  chain(names: string[], o: { paid?: boolean; outdoor?: boolean } = {}) {
    for (let i = 0; i < names.length - 1; i++) this.walk(names[i], names[i + 1], o);
  }

  gate(outside: string, inside: string, name: L10n, icOnly = false) {
    const na = this.nodes[this.id(outside)];
    const nb = this.nodes[this.id(inside)];
    na.kind = 'gate';
    nb.kind = 'gate';
    this.push({
      from: na.id,
      to: nb.id,
      costM: Math.hypot(nb.x - na.x, nb.y - na.y) + GATE_DELAY,
      stepFree: true,
      oneWay: false,
      fareGate: true,
      connector: null,
      name,
      icOnly: icOnly || undefined,
    });
  }

  /** A moving walkway between two nodes on one floor: a connector that never changes level. */
  walkway(id: string, a: string, b: string, widthM = 1.5) {
    const na = this.nodes[this.id(a)];
    const nb = this.nodes[this.id(b)];
    const level = this.levelOf.get(na.id)!;
    const len = Math.hypot(nb.x - na.x, nb.y - na.y);
    const inset = Math.min(2.4, len * 0.2);
    const ux = (nb.x - na.x) / len;
    const uy = (nb.y - na.y) / len;
    (this.floors[level].walkways ??= []).push({
      id,
      from: [na.x + ux * inset, na.y + uy * inset],
      to: [nb.x - ux * inset, nb.y - uy * inset],
      widthM,
    });
    this.push({
      from: na.id,
      to: nb.id,
      costM: len * WALKWAY_FACTOR,
      stepFree: true,
      oneWay: false,
      fareGate: false,
      paidZone: false,
      connector: 'moving_walkway',
      connectorId: id,
      name: l('動く歩道', 'the moving walkway'),
    });
  }

  /** A platform-edge door position where a wheelchair user can board without assistance. */
  boardingPoint(key: string, level: LevelKey, x: number, y: number, lineId: string) {
    (this.floors[level].boarding ??= []).push([x, y]);
    this.edgeMarkers.push({
      id: seededUuid(`edge/${key}`),
      kind: 'wheelchair-door',
      levelId: LEVEL[level],
      x,
      y,
      z: Z[level],
      name: l('車椅子単独乗降口', 'Wheelchair boarding point'),
      lineId,
    });
  }

  /** Stairs or an escalator. `lower`/`upper` are the approach nodes on each floor. */
  ramp(
    plan: RampConnectorPlan,
    lower: string,
    upper: string,
    o: { direction?: 'up' | 'down'; uturn?: boolean; paid?: boolean } = {},
  ) {
    this.connectors.push(plan);
    const via: [number, number, number][] = [];
    plan.flights.forEach((f, i) => {
      via.push(f.from, f.to);
      const next = plan.flights[i + 1];
      if (next) {
        // Walk the landing: step off the flight, cross over, step onto the next one.
        const len = Math.hypot(f.to[0] - f.from[0], f.to[1] - f.from[1]) || 1;
        const dx = ((f.to[0] - f.from[0]) / len) * 1.5;
        const dy = ((f.to[1] - f.from[1]) / len) * 1.5;
        via.push([f.to[0] + dx, f.to[1] + dy, f.to[2]], [next.from[0] + dx, next.from[1] + dy, next.from[2]]);
      }
    });
    const nl = this.nodes[this.id(lower)];
    const nu = this.nodes[this.id(upper)];
    let len = 0;
    let p: [number, number, number] = [nl.x, nl.y, nl.z];
    for (const q of [...via, [nu.x, nu.y, nu.z] as [number, number, number]]) {
      len += Math.hypot(q[0] - p[0], q[1] - p[1], q[2] - p[2]);
      p = q;
    }
    const down = o.direction === 'down';
    this.push({
      from: down ? nu.id : nl.id,
      to: down ? nl.id : nu.id,
      costM: len * (plan.kind === 'stairs' ? STAIR_FACTOR : ESCALATOR_FACTOR),
      stepFree: false,
      oneWay: plan.kind === 'escalator',
      fareGate: false,
      paidZone: o.paid,
      connector: plan.kind,
      connectorId: plan.id,
      via: down ? [...via].reverse() : via,
      uturn: o.uturn || undefined,
    });
  }

  /** Elevator: every pair of stops gets an edge so a multi-floor ride is one wait. */
  lift(id: string, rect: Rect, door: 'n' | 's' | 'e' | 'w', stops: { level: LevelKey; node: string }[], paid: boolean) {
    const sorted = [...stops].sort((a, b) => Z[a.level] - Z[b.level]);
    this.connectors.push({
      id,
      kind: 'elevator',
      levels: [LEVEL[sorted[0].level], LEVEL[sorted[sorted.length - 1].level]],
      stopLevelIds: sorted.map((s) => LEVEL[s.level]),
      rect,
      z0: Z[sorted[0].level],
      z1: Z[sorted[sorted.length - 1].level],
      stopsZ: sorted.map((s) => Z[s.level]),
      door,
    });
    const cx = (rect[0] + rect[2]) / 2;
    const cy = (rect[1] + rect[3]) / 2;
    for (let i = 0; i < sorted.length; i++) {
      this.nodes[this.id(sorted[i].node)].kind = 'elevator';
      for (let j = i + 1; j < sorted.length; j++) {
        this.push({
          from: this.id(sorted[i].node),
          to: this.id(sorted[j].node),
          costM: j - i === 1 ? ELEVATOR_ONE : ELEVATOR_TWO,
          stepFree: true,
          oneWay: false,
          fareGate: false,
          paidZone: paid,
          connector: 'elevator',
          connectorId: id,
          via: [
            [cx, cy, Z[sorted[i].level]],
            [cx, cy, Z[sorted[j].level]],
          ],
        });
      }
    }
  }

  unit(level: LevelKey, key: string, rect: Rect, tone: UnitTone, heightM = 2.3) {
    const unitId = seededUuid(`unit/${key}`);
    this.floors[level].units.push({ unitId, rect, heightM, tone });
    this.units.set(key, { rect, level, unitId });
    return unitId;
  }

  poi(p: {
    key: string;
    category: CategoryId;
    kind: L10n;
    name: L10n;
    search?: string[];
    /** Either a unit (door auto-placed toward `attach`) … */
    unit?: string;
    /** … or an explicit position on `level` snapped to the node `at`. */
    level?: LevelKey;
    x?: number;
    y?: number;
    at?: string;
    attach?: string;
    zone: FareZone;
    hours?: Hours;
    crowd?: CrowdLevel;
    seats?: number;
    tags?: L10n[];
    description?: L10n;
    locker?: LockerInfo;
    restroom?: RestroomAmenities;
    counter?: LuggageCounter;
    lineId?: string;
    connectorId?: string;
    serves?: LevelKey[];
    accessible?: boolean;
    icOnly?: boolean;
    outsideStation?: boolean;
    priority?: number;
  }) {
    const id = seededUuid(`poi/${p.key}`);
    let level: LevelKey;
    let x: number;
    let y: number;
    let nodeId: number;
    let unitId: string | undefined;
    if (p.unit) {
      const u = this.units.get(p.unit);
      if (!u || !p.attach) throw new Error(`poi ${p.key}: unit/attach missing`);
      level = u.level;
      const [x0, y0, x1, y1] = u.rect;
      x = (x0 + x1) / 2;
      y = (y0 + y1) / 2;
      unitId = u.unitId;
      const a = this.nodes[this.id(p.attach)];
      const cx = Math.min(Math.max(a.x, x0 + 0.9), x1 - 0.9);
      const cy = Math.min(Math.max(a.y, y0 + 0.9), y1 - 0.9);
      let dx = cx;
      let dy = cy;
      if (a.y < y0) dy = y0 - 0.7;
      else if (a.y > y1) dy = y1 + 0.7;
      else if (a.x < x0) dx = x0 - 0.7;
      else dx = x1 + 0.7;
      const doorName = `door:${p.key}`;
      nodeId = this.node(doorName, level, dx, dy);
      this.nodes[nodeId].unitId = unitId;
      this.walk(doorName, p.attach, { paid: p.zone === 'paid' });
      const plan = this.floors[level].units.find((un) => un.unitId === unitId);
      if (plan) plan.poiId = id;
    } else {
      if (!p.level || p.x == null || p.y == null || !p.at) throw new Error(`poi ${p.key}: position missing`);
      level = p.level;
      x = p.x;
      y = p.y;
      nodeId = this.id(p.at);
    }
    this.pois.push({
      id,
      category: p.category,
      kind: p.kind,
      name: p.name,
      search: p.search,
      levelId: LEVEL[level],
      x,
      y,
      z: Z[level],
      nodeId,
      unitId,
      zone: p.zone,
      hours: p.hours,
      crowd: p.crowd,
      seats: p.seats,
      tags: p.tags,
      description: p.description,
      locker: p.locker,
      restroom: p.restroom,
      counter: p.counter,
      lineId: p.lineId,
      connectorId: p.connectorId,
      serves: p.serves?.map((k) => LEVEL[k]),
      accessible: p.accessible,
      icOnly: p.icOnly,
      outsideStation: p.outsideStation,
      priority: p.priority ?? 1,
    });
    return id;
  }
}

function build() {
  const b = new Builder();
  const F = b.floors;
  const PAID = { paid: true };

  /* ════════════════════════════ 1F · Concourse ════════════════════════════ */
  {
    const f = F['1F'];
    f.outlines.push(
      [
        [-60, -32],
        [60, -32],
        [60, 32],
        [-60, 32],
      ],
      [
        [-30, 32],
        [52, 32],
        [52, 46],
        [-30, 46],
      ],
      [
        [14, 46],
        [46, 46],
        [46, 60],
        [14, 60],
      ],
    );
    f.holes.push([-58, -18.3, -51.6, -6], [15, 14.2, 26, 16.8], [28.7, 48.5, 31.3, 57.5]);
    f.zones.push(
      { rect: [-60, 12, 60, 32], zone: 'free' },
      { rect: [-60, -32, -40, 12], zone: 'free' },
      { rect: [-40, -32, 60, 12], zone: 'paid' },
      { rect: [-30, 32, 52, 46], zone: 'outdoor' },
      { rect: [14, 46, 46, 60], zone: 'free' },
    );
    f.walls.push(
      [-60, 32, -5, 32],
      [5, 32, 60, 32],
      [-60, -32, -54, -32],
      [-46, -32, 60, -32],
      [-60, -32, -60, 18],
      [-60, 26, -60, 32],
      [60, -32, 60, 18],
      [60, 26, 60, 32],
      [-40, 12, -13, 12],
      [5, 12, 33, 12],
      [43, 12, 60, 12],
      [-40, -32, -40, 12],
      // annex
      [14, 46, 19, 46],
      [25, 46, 46, 46],
      [46, 46, 46, 60],
      [46, 60, 14, 60],
      [14, 60, 14, 46],
    );
    f.gates.push(
      { x: -4, y: 12, axis: 'x', lengthM: 18, icOnly: false },
      { x: 38, y: 12, axis: 'x', lengthM: 10, icOnly: true },
    );
    f.tactile.push([0, 31.5, 0, 17], [0, 17, -4, 17], [-4, 17, -4, 13.4]);

    // free concourse spine
    b.node('f_wexit', '1F', -59.2, 22, 'entrance');
    b.node('f_w', '1F', -52, 22);
    b.node('f_a', '1F', -40, 21);
    b.node('f_b', '1F', -22, 21);
    b.node('f_here', '1F', -9, 23);
    b.node('f_c', '1F', 0, 21);
    b.node('f_nexit', '1F', 0, 31.2, 'entrance');
    b.node('f_d', '1F', 14, 21.5);
    b.node('f_e', '1F', 32, 21);
    b.node('f_g', '1F', 50, 21);
    b.node('f_eexit', '1F', 59.2, 22, 'entrance');
    b.node('f_st7', '1F', 28.8, 15.5);
    b.node('g_c_out', '1F', -4, 15);
    b.node('g_c_in', '1F', -4, 9);
    b.node('g_e_out', '1F', 38, 15);
    b.node('g_e_in', '1F', 38, 9);
    b.chain(['f_wexit', 'f_w', 'f_a', 'f_b', 'f_here', 'f_c', 'f_d', 'f_e', 'f_g', 'f_eexit']);
    b.walk('f_c', 'f_nexit');
    b.walk('f_here', 'g_c_out');
    b.walk('f_c', 'g_c_out');
    b.walk('f_b', 'g_c_out');
    b.walk('f_e', 'g_e_out');
    b.walk('f_g', 'g_e_out');
    b.walk('f_e', 'f_st7');
    b.walk('g_e_out', 'f_st7');
    b.gate('g_c_out', 'g_c_in', l('中央改札', 'Central Gate'));
    b.gate('g_e_out', 'g_e_in', l('東改札', 'East Gate'), true);

    // west leg → South Exit, B1F
    b.node('l_a', '1F', -49.5, 8);
    b.node('l_evc', '1F', -54.6, 4.5);
    b.node('l_b', '1F', -49.5, -4.5);
    b.node('l_top', '1F', -54.8, -3.8);
    b.node('l_c', '1F', -49.5, -21);
    b.node('l_sexit', '1F', -50, -31.2, 'entrance');
    b.walk('f_w', 'l_a');
    b.walk('f_a', 'l_a');
    b.chain(['l_a', 'l_b', 'l_c', 'l_sexit']);
    b.walk('l_a', 'l_evc');
    b.walk('l_b', 'l_evc');
    b.walk('l_b', 'l_top');

    // station-front plaza (outdoor) and the bus-terminal annex
    b.node('o_n', '1F', 0, 35.5);
    b.node('o_mid', '1F', 12, 41);
    b.node('o_annex', '1F', 22, 44.6);
    b.node('a_door', '1F', 22, 47.4, 'entrance');
    b.node('a_hub', '1F', 23.5, 51.5);
    b.node('a_s', '1F', 32.6, 47.4);
    b.node('a_e', '1F', 33, 52.5);
    b.node('a_w', '1F', 26.5, 58.8);
    b.node('a_top', '1F', 30, 58.8);
    b.chain(['f_nexit', 'o_n', 'o_mid', 'o_annex', 'a_door'], { outdoor: true });
    b.chain(['a_door', 'a_hub', 'a_w', 'a_top']);
    b.chain(['a_door', 'a_s', 'a_e']);

    // paid concourse
    b.node('p_h', '1F', -4, 6.5);
    b.node('p_w1', '1F', -20, 8);
    b.node('p_w2', '1F', -34.5, 6.5);
    b.node('p_st1', '1F', -33.5, -2.2);
    b.node('p_es', '1F', -11, -0.2);
    b.node('p_k', '1F', -3, -4.4);
    b.node('p_c', '1F', 11, -4.4);
    b.node('p_st2', '1F', -3, -9.6);
    b.node('p_ev_a', '1F', 18, -3.2);
    b.node('p_j', '1F', 22.5, 0);
    b.node('p_m', '1F', 9, 7);
    b.node('p_n2', '1F', 24, 7);
    b.node('p_n3', '1F', 38, 6);
    b.node('p_e1', '1F', 45, -3.6);
    b.node('p_ev_b', '1F', 50, -3.2);
    b.node('p_sw', '1F', -34.5, -19.5);
    b.node('p_s1', '1F', -15, -19.5);
    b.node('p_s2', '1F', 3, -19.5);
    b.node('p_s3', '1F', 25, -19.5);
    b.node('p_s4', '1F', 49, -19.5);
    b.chain(['g_c_in', 'p_h', 'p_w1', 'p_w2', 'p_st1', 'p_sw', 'p_s1', 'p_s2', 'p_s3', 'p_s4'], PAID);
    b.chain(['p_h', 'p_es', 'p_k', 'p_st2', 'p_s2'], PAID);
    b.walk('p_st2', 'p_s1', PAID);
    b.chain(['p_k', 'p_c', 'p_ev_a', 'p_j', 'p_n2'], PAID);
    b.chain(['p_h', 'p_m', 'p_n2', 'p_n3', 'g_e_in'], PAID);
    b.chain(['p_n3', 'p_e1', 'p_ev_b', 'p_s4'], PAID);
    b.walk('p_j', 'p_e1', PAID);
    b.walk('p_j', 'p_s3', PAID);
    b.walk('p_w1', 'p_es', PAID);

    // tenants — free concourse, north wall
    b.unit('1F', 'kiosk-1f', [-58, 26.5, -47, 31.7], 'shop');
    b.unit('1F', 'wc-1f-free', [-44.5, 26.5, -36.5, 31.7], 'restroom');
    b.unit('1F', 'wc-1f-free-mp', [-36.5, 26.5, -32.5, 31.7], 'restroom');
    b.unit('1F', 'cafe-todaisha', [-29.5, 26.5, -9, 31.7], 'food');
    b.unit('1F', 'tourist-info', [9, 26.5, 21, 31.7], 'info');
    b.unit('1F', 'bento-orizume', [24, 26.5, 40, 31.7], 'food');
    b.unit('1F', 'bakery-muginowa', [43, 26.5, 57.5, 31.7], 'food');
    b.unit('1F', 'ticket-office', [-36, 12.3, -17, 16.6], 'info');
    b.unit('1F', 'locker-1f-east', [46, 12.3, 58, 15.6], 'locker', 1.9);
    b.unit('1F', 'books', [-46.6, -28, -40.4, -9], 'shop');
    // tenants — paid concourse, south wall
    b.unit('1F', 'soba-kazami', [-38.5, -31.7, -26, -24], 'food');
    b.unit('1F', 'drug-aobado', [-23, -31.7, -8, -24], 'shop');
    b.unit('1F', 'kiosk-tsumugi', [-5, -31.7, 11, -24], 'shop');
    b.unit('1F', 'onigiri-musubiha', [15, -31.7, 34, -24], 'food');
    b.unit('1F', 'wc-1f-paid-mp', [39.5, -31.7, 43.5, -24], 'restroom');
    b.unit('1F', 'wc-1f-paid', [43.5, -31.7, 58, -24], 'restroom');
    b.unit('1F', 'locker-1f-paid', [-39.6, 1.5, -37, 11.6], 'locker', 1.9);
    // annex
    b.unit('1F', 'bus-office', [34.6, 46.4, 45.6, 59.6], 'info');
    b.unit('1F', 'locker-annex', [14.4, 50, 19.5, 59.6], 'locker', 1.9);
  }

  /* ════════════════════════════ M2F · Mezzanine ═══════════════════════════ */
  {
    const f = F.M2F;
    f.outlines.push([
      [8, -30],
      [56, -30],
      [56, 4],
      [8, 4],
    ]);
    f.zones.push({ rect: [8, -14, 56, 4], zone: 'paid' }, { rect: [8, -30, 56, -14], zone: 'express' });
    f.walls.push([8, -14, 26, -14], [38, -14, 56, -14]);
    f.rails.push([8, -30, 8, -12.9], [8, -6.6, 8, 4], [8, 4, 56, 4], [56, 4, 56, -30], [56, -30, 8, -30]);
    f.gates.push({ x: 32, y: -14, axis: 'x', lengthM: 12, icOnly: false });

    b.node('m_st2', 'M2F', 10.8, -9.6);
    b.node('m_ev_a', 'M2F', 18, -3.2);
    b.node('m_c2', 'M2F', 32, -6);
    b.node('m_c3', 'M2F', 44, -6);
    b.node('m_ev_b', 'M2F', 50, -3.2);
    b.node('m_gx_out', 'M2F', 32, -11.4);
    b.node('m_gx_in', 'M2F', 32, -16.6);
    b.node('x_a', 'M2F', 31.5, -20.5);
    b.node('x_st', 'M2F', 33.6, -22);
    b.node('x_ev', 'M2F', 27.3, -22);
    b.node('x_b', 'M2F', 19.5, -17.6);
    b.chain(['m_st2', 'm_ev_a', 'm_c2', 'm_c3', 'm_ev_b'], PAID);
    b.walk('m_st2', 'm_c2', PAID);
    b.walk('m_c2', 'm_gx_out', PAID);
    b.gate('m_gx_out', 'm_gx_in', l('特急線のりかえ改札', 'Express Transfer Gate'));
    b.chain(['m_gx_in', 'x_a', 'x_st'], PAID);
    b.walk('x_a', 'x_ev', PAID);
    b.walk('x_a', 'x_b', PAID);

    b.unit('M2F', 'lounge', [22, -1.4, 33, 3.7], 'info');
    b.unit('M2F', 'cafe-harunire', [34.5, -1.4, 47, 3.7], 'food');
    b.unit('M2F', 'express-tickets', [40, -13.7, 47.5, -9.6], 'info');
    b.unit('M2F', 'wc-m2f', [49, -13.7, 55.7, -7.6], 'restroom');
    b.unit('M2F', 'ekiben', [8.3, -29.7, 20, -23.8], 'food');
  }

  /* ════════════════════════════ 2F · Platforms ════════════════════════════ */
  {
    const f = F['2F'];
    f.slabM = 1.1;
    f.outlines.push(
      [
        [-56, -6],
        [56, -6],
        [56, 6],
        [-56, 6],
      ],
      [
        [-56, -28],
        [56, -28],
        [56, -16],
        [-56, -16],
      ],
    );
    f.holes.push([-30.2, 0.8, -17.8, 3.6], [0, -1.9, 8.2, 1.5], [36, -25.6, 44.2, -19.4]);
    f.zones.push({ rect: [-56, -6, 56, 6], zone: 'platform' }, { rect: [-56, -28, 56, -16], zone: 'platform' });
    f.tracks.push(
      { y: 8.5, x0: -60, x1: 60, color: LINE_COLORS.aoba },
      { y: -8.5, x0: -60, x1: 60, color: LINE_COLORS.aoba },
      { y: -13.5, x0: -60, x1: 60, color: LINE_COLORS.express },
      { y: -30.5, x0: -60, x1: 60, color: LINE_COLORS.express },
    );
    f.tactile.push([-55, 5.1, 55, 5.1], [-55, -5.1, 55, -5.1], [-55, -16.9, 55, -16.9], [-55, -27.1, 55, -27.1]);

    b.node('q_a', '2F', -44, 0, 'platform');
    b.node('q_st1', '2F', -33.2, 2.2);
    b.node('q_b', '2F', -33.2, -3.6);
    b.node('q_c', '2F', -12, -3.8, 'platform');
    b.node('q_c2', '2F', 9.6, -3.8);
    b.node('q_es', '2F', 10.6, -0.2);
    b.node('q_ev_a', '2F', 18, -3.2);
    b.node('q_d', '2F', 34, -3.4, 'platform');
    b.node('q_ev_b', '2F', 50, -3.2);
    b.chain(['q_a', 'q_st1', 'q_b', 'q_c', 'q_c2', 'q_ev_a', 'q_d', 'q_ev_b'], PAID);
    b.walk('q_a', 'q_b', PAID);
    b.walk('q_c2', 'q_es', PAID);

    b.node('e_top', '2F', 46.6, -22.4);
    b.node('e_n1', '2F', 45.6, -17.8);
    b.node('e_n2', '2F', 29.4, -18);
    b.node('e_ev', '2F', 27.3, -22);
    b.node('e_n3', '2F', 19, -18);
    b.node('e_c', '2F', 9, -22, 'platform');
    b.node('e_w', '2F', -22, -22, 'platform');
    b.chain(['e_top', 'e_n1', 'e_n2', 'e_n3', 'e_c', 'e_w'], PAID);
    b.walk('e_n2', 'e_ev', PAID);
  }

  /* ═══════════════════════ B1F · Underground concourse ════════════════════ */
  {
    const f = F.B1F;
    f.perimeterWalls = true;
    f.outlines.push([
      [-60, -32],
      [40, -32],
      [40, 32],
      [34, 32],
      [34, 58],
      [26, 58],
      [26, 32],
      [-60, 32],
    ]);
    f.holes.push([25, -4, 36, 2.6]);
    f.zones.push(
      { rect: [-60, -32, 14, 32], zone: 'free' },
      { rect: [14, 10, 40, 32], zone: 'free' },
      { rect: [26, 32, 34, 58], zone: 'free' },
      { rect: [14, -32, 40, 10], zone: 'paid' },
    );
    f.walls.push([14, -32, 14, -8], [14, 2, 14, 10], [14, 10, 40, 10]);
    f.gates.push({ x: 14, y: -3, axis: 'y', lengthM: 10, icOnly: false });

    b.node('b_sw', 'B1F', -55, -21.6);
    b.node('b_w2', 'B1F', -48.5, -21.5);
    b.node('b_w', 'B1F', -49.5, 4.5);
    b.node('b_evc', 'B1F', -54.6, 4.5);
    b.node('b_c1', 'B1F', -30, 4);
    b.node('b_c2', 'B1F', -10, 4);
    b.node('b_c3', 'B1F', 5, -3);
    b.node('b_r1', 'B1F', -49, 19.5);
    b.node('b_r2', 'B1F', -29, 20);
    b.node('b_r3', 'B1F', -11, 20);
    b.node('b_r4', 'B1F', 6.5, 20);
    b.node('b_ne', 'B1F', 20, 21.5);
    b.node('b_st7', 'B1F', 12.4, 15.5);
    b.node('b_p1', 'B1F', 30, 30);
    b.node('b_p2', 'B1F', 30, 45.8);
    b.node('b_s1', 'B1F', -29, -20);
    b.node('b_s2', 'B1F', -7, -20);
    b.node('b_g_out', 'B1F', 11, -3);
    b.node('b_g_in', 'B1F', 17, -3);
    b.chain(['b_sw', 'b_w2', 'b_w', 'b_r1', 'b_r2', 'b_r3', 'b_r4', 'b_ne', 'b_p1']);
    // the long passage to the annex is a moving walkway
    b.walkway('MW-1', 'b_p1', 'b_p2');
    b.walk('b_w', 'b_evc');
    b.chain(['b_w', 'b_c1', 'b_c2', 'b_c3', 'b_g_out']);
    b.walk('b_c1', 'b_r2');
    b.walk('b_c2', 'b_r3');
    b.walk('b_c3', 'b_r4');
    b.chain(['b_w2', 'b_s1', 'b_s2', 'b_c3']);
    b.walk('b_s1', 'b_c1');
    b.walk('b_s2', 'b_c2');
    b.walk('b_st7', 'b_r4');
    b.walk('b_st7', 'b_ne');
    b.walk('b_st7', 'b_c3');
    b.gate('b_g_out', 'b_g_in', l('緑ヶ丘線改札', 'Midorigaoka Line Gate'));

    b.node('b_evd', 'B1F', 20, 1.2);
    b.node('b_q1', 'B1F', 20.5, -8.5);
    b.node('b_q2', 'B1F', 38.2, -8.5);
    b.node('b_top', 'B1F', 38.4, -0.8);
    b.walk('b_g_in', 'b_evd', PAID);
    b.chain(['b_g_in', 'b_q1', 'b_q2', 'b_top'], PAID);

    b.unit('B1F', 'locker-b1-north', [-58, 23.5, -40, 31.7], 'locker', 1.9);
    b.unit('B1F', 'deli-koganeya', [-37, 24, -22, 31.7], 'food');
    b.unit('B1F', 'wagashi-tsukino', [-19, 24, -4, 31.7], 'shop');
    b.unit('B1F', 'ramen-shiomi', [-1, 24, 13.5, 31.7], 'food');
    b.unit('B1F', 'cloak-b1', [15, 25.5, 22.5, 31.7], 'locker', 2.1);
    b.unit('B1F', 'wc-b1', [-37, -31.7, -22, -24], 'restroom');
    b.unit('B1F', 'miyage', [-17, -31.7, 3, -24], 'shop');
  }

  /* ════════════════════════ B2F · Subway platform ═════════════════════════ */
  {
    const f = F.B2F;
    f.slabM = 1.1;
    f.outlines.push([
      [-50, -6],
      [50, -6],
      [50, 6],
      [-50, 6],
    ]);
    f.zones.push({ rect: [-50, -6, 50, 6], zone: 'platform' });
    f.tracks.push(
      { y: 8.5, x0: -56, x1: 56, color: LINE_COLORS.midorigaoka },
      { y: -8.5, x0: -56, x1: 56, color: LINE_COLORS.midorigaoka },
    );
    f.tactile.push([-49, 5.1, 49, 5.1], [-49, -5.1, 49, -5.1]);

    b.node('c_bot', 'B2F', 22.6, -0.8);
    b.node('c_evd', 'B2F', 20, 1.2);
    b.node('c_c', 'B2F', 0, 0, 'platform');
    b.node('c_w', 'B2F', -30, 0, 'platform');
    b.chain(['c_bot', 'c_c', 'c_w'], PAID);
    b.walk('c_bot', 'c_evd', PAID);
    b.walk('c_evd', 'c_c', PAID);
  }

  /* ═════════════════════════ Vertical circulation ═════════════════════════ */
  const flight = (x0: number, y0: number, lo: LevelKey, x1: number, y1: number, hi: LevelKey) => ({
    from: [x0, y0, Z[lo]] as [number, number, number],
    to: [x1, y1, Z[hi]] as [number, number, number],
  });

  // ST-1 — the showcase multi-flight U-turn stair, concourse → Aoba Line platform
  b.ramp(
    {
      id: 'ST-1',
      kind: 'stairs',
      levels: [LEVEL['1F'], LEVEL['2F']],
      widthM: 2.6,
      flights: [
        { from: [-30, -2.2, 0], to: [-18, -2.2, 4] },
        { from: [-18, 2.2, 4], to: [-30, 2.2, 8] },
      ],
      landings: [{ rect: [-18, -3.5, -15, 3.5], z: 4 }],
    },
    'p_st1',
    'q_st1',
    { uturn: true, paid: true },
  );
  b.ramp(
    { id: 'ES-1', kind: 'escalator', levels: [LEVEL['1F'], LEVEL['2F']], widthM: 1.3, flights: [flight(-8, -1, '1F', 8, -1, '2F')], landings: [] },
    'p_es',
    'q_es',
    { direction: 'up', paid: true },
  );
  b.ramp(
    { id: 'ES-2', kind: 'escalator', levels: [LEVEL['1F'], LEVEL['2F']], widthM: 1.3, flights: [flight(-8, 0.6, '1F', 8, 0.6, '2F')], landings: [] },
    'p_es',
    'q_es',
    { direction: 'down', paid: true },
  );
  b.lift('EV-A', [16.5, -1.5, 19.5, 1.5], 's', [
    { level: '1F', node: 'p_ev_a' },
    { level: 'M2F', node: 'm_ev_a' },
    { level: '2F', node: 'q_ev_a' },
  ], true);
  b.lift('EV-B', [48.5, -1.5, 51.5, 1.5], 's', [
    { level: '1F', node: 'p_ev_b' },
    { level: 'M2F', node: 'm_ev_b' },
    { level: '2F', node: 'q_ev_b' },
  ], true);

  // concourse → mezzanine
  b.ramp(
    { id: 'ST-2', kind: 'stairs', levels: [LEVEL['1F'], LEVEL.M2F], widthM: 2.4, flights: [flight(0, -11.5, '1F', 8, -11.5, 'M2F')], landings: [] },
    'p_st2',
    'm_st2',
    { paid: true },
  );
  b.ramp(
    { id: 'ES-3', kind: 'escalator', levels: [LEVEL['1F'], LEVEL.M2F], widthM: 1.3, flights: [flight(0, -8.9, '1F', 8, -8.9, 'M2F')], landings: [] },
    'p_st2',
    'm_st2',
    { direction: 'up', paid: true },
  );
  b.ramp(
    { id: 'ES-4', kind: 'escalator', levels: [LEVEL['1F'], LEVEL.M2F], widthM: 1.3, flights: [flight(0, -7.5, '1F', 8, -7.5, 'M2F')], landings: [] },
    'p_st2',
    'm_st2',
    { direction: 'down', paid: true },
  );

  // mezzanine (Express side) → Express platform
  b.ramp(
    { id: 'ST-3', kind: 'stairs', levels: [LEVEL.M2F, LEVEL['2F']], widthM: 2.4, flights: [flight(36, -24.2, 'M2F', 44, -24.2, '2F')], landings: [] },
    'x_st',
    'e_top',
    { paid: true },
  );
  b.ramp(
    { id: 'ES-5', kind: 'escalator', levels: [LEVEL.M2F, LEVEL['2F']], widthM: 1.3, flights: [flight(36, -21.7, 'M2F', 44, -21.7, '2F')], landings: [] },
    'x_st',
    'e_top',
    { direction: 'up', paid: true },
  );
  b.ramp(
    { id: 'ES-6', kind: 'escalator', levels: [LEVEL.M2F, LEVEL['2F']], widthM: 1.3, flights: [flight(36, -20.3, 'M2F', 44, -20.3, '2F')], landings: [] },
    'x_st',
    'e_top',
    { direction: 'down', paid: true },
  );
  b.lift('EV-E', [22.5, -23.5, 25.5, -20.5], 'e', [
    { level: 'M2F', node: 'x_ev' },
    { level: '2F', node: 'e_ev' },
  ], true);

  // free concourse (west leg) → B1F
  b.ramp(
    { id: 'ST-4', kind: 'stairs', levels: [LEVEL.B1F, LEVEL['1F']], widthM: 2.4, flights: [flight(-56.7, -18, 'B1F', -56.7, -6, '1F')], landings: [] },
    'b_sw',
    'l_top',
  );
  b.ramp(
    { id: 'ES-7', kind: 'escalator', levels: [LEVEL.B1F, LEVEL['1F']], widthM: 1.3, flights: [flight(-54.3, -18, 'B1F', -54.3, -6, '1F')], landings: [] },
    'b_sw',
    'l_top',
    { direction: 'down' },
  );
  b.ramp(
    { id: 'ES-8', kind: 'escalator', levels: [LEVEL.B1F, LEVEL['1F']], widthM: 1.3, flights: [flight(-52.9, -18, 'B1F', -52.9, -6, '1F')], landings: [] },
    'b_sw',
    'l_top',
    { direction: 'up' },
  );
  b.lift('EV-C', [-59.5, 3, -56.5, 6], 'e', [
    { level: 'B1F', node: 'b_evc' },
    { level: '1F', node: 'l_evc' },
  ], false);

  // free concourse (east) → B1F, the covered way to the annex
  b.ramp(
    { id: 'ST-7', kind: 'stairs', levels: [LEVEL.B1F, LEVEL['1F']], widthM: 2.4, flights: [flight(15, 15.5, 'B1F', 26, 15.5, '1F')], landings: [] },
    'b_st7',
    'f_st7',
  );
  b.ramp(
    { id: 'ST-6', kind: 'stairs', levels: [LEVEL.B1F, LEVEL['1F']], widthM: 2.4, flights: [flight(30, 48.5, 'B1F', 30, 57.5, '1F')], landings: [] },
    'b_p2',
    'a_top',
  );

  // B1F paid → subway platform
  b.ramp(
    { id: 'ST-5', kind: 'stairs', levels: [LEVEL.B2F, LEVEL.B1F], widthM: 2.4, flights: [flight(25, -2.6, 'B2F', 36, -2.6, 'B1F')], landings: [] },
    'c_bot',
    'b_top',
    { paid: true },
  );
  b.ramp(
    { id: 'ES-9', kind: 'escalator', levels: [LEVEL.B2F, LEVEL.B1F], widthM: 1.3, flights: [flight(25, 0.1, 'B2F', 36, 0.1, 'B1F')], landings: [] },
    'c_bot',
    'b_top',
    { direction: 'down', paid: true },
  );
  b.ramp(
    { id: 'ES-10', kind: 'escalator', levels: [LEVEL.B2F, LEVEL.B1F], widthM: 1.3, flights: [flight(25, 1.5, 'B2F', 36, 1.5, 'B1F')], landings: [] },
    'c_bot',
    'b_top',
    { direction: 'up', paid: true },
  );
  b.lift('EV-D', [18.5, 2.6, 21.5, 5.6], 's', [
    { level: 'B2F', node: 'c_evd' },
    { level: 'B1F', node: 'b_evd' },
  ], true);

  /* ══════════════════════════════ POI index ═══════════════════════════════ */
  const allDay: Hours = { open: '05:00', close: '24:30', allDay: true };
  const h = (open: string, close: string, note?: L10n): Hours => ({ open, close, note });
  const KIND = {
    cafe: l('カフェ', 'Cafe'),
    bento: l('弁当・駅弁', 'Bento'),
    bakery: l('ベーカリー', 'Bakery'),
    noodle: l('そば・ラーメン', 'Noodles'),
    deli: l('惣菜・おむすび', 'Deli'),
    kiosk: l('売店・コンビニ', 'Station shop'),
    books: l('書店', 'Bookstore'),
    drug: l('ドラッグストア', 'Pharmacy'),
    sweets: l('和菓子・おみやげ', 'Sweets & gifts'),
    wc: l('トイレ', 'Restroom'),
    wcmp: l('多機能トイレ', 'Multipurpose restroom'),
    locker: l('コインロッカー', 'Coin lockers'),
    ev: l('エレベーター', 'Elevator'),
    gate: l('改札', 'Ticket gate'),
    exit: l('出口', 'Exit'),
    platform: l('のりば', 'Platform'),
    info: l('案内・きっぷ', 'Info & tickets'),
  };
  const TAG = {
    takeout: l('テイクアウト', 'Takeout'),
    cashless: l('キャッシュレス', 'Cashless'),
    wifi: l('Wi-Fi', 'Wi-Fi'),
    outlet: l('電源あり', 'Power outlets'),
    early: l('早朝営業', 'Opens early'),
    stroller: l('ベビーカー可', 'Stroller friendly'),
    counter: l('カウンター席', 'Counter seats'),
    gift: l('おみやげ', 'Gifts'),
    veg: l('ベジ対応', 'Vegetarian options'),
    wheelchair: l('車いす対応', 'Wheelchair accessible'),
    large: l('大型対応', 'Fits large luggage'),
    ic: l('ICカード決済', 'IC card payment'),
  };

  // — food & shops —
  b.poi({
    key: 'cafe-todaisha', unit: 'cafe-todaisha', attach: 'f_b', category: 'food', kind: KIND.cafe, zone: 'unpaid',
    name: l('珈琲 灯台舎', 'Todaisha Coffee'),
    search: ['こーひーとうだいしゃ', 'todaisha', 'coffee', 'cafe', 'かふぇ', '喫茶'],
    hours: h('06:30', '21:30'), crowd: 1, seats: 42, tags: [TAG.outlet, TAG.wifi, TAG.early, TAG.cashless],
    description: l(
      '北口コンコースの自家焙煎コーヒースタンド。電源つきのカウンターと、ベビーカーのまま入れる広めのテーブル席があります。',
      'A house-roast coffee bar on the north concourse, with powered counter seats and tables roomy enough for strollers.',
    ),
    priority: 6,
  });
  b.poi({
    key: 'bento-orizume', unit: 'bento-orizume', attach: 'f_e', category: 'food', kind: KIND.bento, zone: 'unpaid',
    name: l('駅弁 桜町折詰堂', 'Orizumedo Ekiben'),
    search: ['えきべんさくらまちおりづめどう', 'orizumedo', 'bento', 'べんとう', '弁当', 'ekiben'],
    hours: h('06:00', '21:00', l('売り切れ次第終了', 'Closes early when sold out')), crowd: 1,
    tags: [TAG.takeout, TAG.early, TAG.cashless],
    description: l('地元食材の折詰弁当が毎朝30種ならぶ駅弁専門店。', 'Thirty kinds of boxed lunches made with local produce, fresh every morning.'),
    priority: 5,
  });
  b.poi({
    key: 'bakery-muginowa', unit: 'bakery-muginowa', attach: 'f_g', category: 'food', kind: KIND.bakery, zone: 'unpaid',
    name: l('ベーカリー 麦の輪', 'Muginowa Bakery'),
    search: ['べーかりーむぎのわ', 'muginowa', 'bakery', 'pan', 'ぱん', 'パン'],
    hours: h('07:00', '20:00'), crowd: 0, seats: 12, tags: [TAG.takeout, TAG.veg],
    priority: 4,
  });
  b.poi({
    key: 'kiosk-1f', unit: 'kiosk-1f', attach: 'f_w', category: 'shop', kind: KIND.kiosk, zone: 'unpaid',
    name: l('構内商店 みちくさ屋', 'Michikusaya Station Store'),
    search: ['こうないしょうてんみちくさや', 'michikusaya', 'kiosk', 'convenience', 'こんびに', 'コンビニ', '売店'],
    hours: h('05:30', '23:30'), tags: [TAG.cashless, TAG.early],
    priority: 4,
  });
  b.poi({
    key: 'books', unit: 'books', attach: 'l_c', category: 'shop', kind: KIND.books, zone: 'unpaid',
    name: l('ほんのまち書房', 'Honnomachi Books'),
    search: ['ほんのまちしょぼう', 'honnomachi', 'book', 'ほんや', '本屋'],
    hours: h('09:00', '21:00'), tags: [TAG.cashless],
    priority: 3,
  });
  b.poi({
    key: 'soba-kazami', unit: 'soba-kazami', attach: 'p_sw', category: 'food', kind: KIND.noodle, zone: 'paid',
    name: l('立ちそば 風見', 'Kazami Soba Stand'),
    search: ['たちそばかざみ', 'kazami', 'soba', 'そば', '蕎麦', 'noodle'],
    hours: h('06:00', '22:00'), crowd: 2, seats: 14, tags: [TAG.counter, TAG.early, TAG.ic],
    description: l('改札内で3分。注文から1分で出る、だしの効いた立ち食いそば。', 'Three minutes inside the gates: standing soba served a minute after you order.'),
    priority: 5,
  });
  b.poi({
    key: 'drug-aobado', unit: 'drug-aobado', attach: 'p_s1', category: 'shop', kind: KIND.drug, zone: 'paid',
    name: l('くすりの青葉堂', 'Aobado Pharmacy'),
    search: ['くすりのあおばどう', 'aobado', 'drug', 'pharmacy', 'くすり', '薬'],
    hours: h('08:00', '21:00'), tags: [TAG.cashless],
    priority: 3,
  });
  b.poi({
    key: 'kiosk-tsumugi', unit: 'kiosk-tsumugi', attach: 'p_s2', category: 'shop', kind: KIND.kiosk, zone: 'paid',
    name: l('売店 つむぎ屋', 'Tsumugiya Station Shop'),
    search: ['ばいてんつむぎや', 'tsumugiya', 'kiosk', '売店', 'こんびに'],
    hours: h('06:00', '22:30'), tags: [TAG.ic, TAG.early],
    priority: 3,
  });
  b.poi({
    key: 'onigiri-musubiha', unit: 'onigiri-musubiha', attach: 'p_s3', category: 'food', kind: KIND.deli, zone: 'paid',
    name: l('おむすび 結び葉', 'Musubiha Onigiri'),
    search: ['おむすびむすびは', 'musubiha', 'onigiri', 'おにぎり', 'rice ball'],
    hours: h('06:30', '20:30'), crowd: 1, tags: [TAG.takeout, TAG.veg, TAG.ic],
    priority: 4,
  });
  b.poi({
    key: 'cafe-harunire', unit: 'cafe-harunire', attach: 'm_c2', category: 'food', kind: KIND.cafe, zone: 'paid',
    name: l('ユキヤナギ喫茶室 桜町中央ステーションラウンジ店', 'Yukiyanagi Tea Room — Sakuramachi Central Station Lounge'),
    search: ['ゆきやなぎきっさしつ', 'yukiyanagi', 'tea', 'cafe', 'かふぇ', '喫茶', 'lounge'],
    hours: h('07:00', '21:00', l('ラストオーダー 20:30', 'Last order 20:30')), crowd: 0, seats: 58,
    tags: [TAG.outlet, TAG.wifi, TAG.stroller],
    description: l(
      '特急線のりかえ改札の手前、ホームを見下ろす中2階のティールーム。発車15分前から席でお知らせします。',
      'A mezzanine tea room overlooking the platforms, just before the Express transfer gate. Staff will call your train 15 minutes before departure.',
    ),
    priority: 5,
  });
  b.poi({
    key: 'ekiben', unit: 'ekiben', attach: 'x_b', category: 'food', kind: KIND.bento, zone: 'paid',
    name: l('駅弁 旅のしおり', 'Tabi no Shiori Ekiben'),
    search: ['えきべんたびのしおり', 'tabinoshiori', 'bento', 'ekiben', 'べんとう', '弁当'],
    hours: h('06:00', '21:30'), crowd: 1, tags: [TAG.takeout, TAG.ic],
    priority: 4,
  });
  b.poi({
    key: 'deli-koganeya', unit: 'deli-koganeya', attach: 'b_r2', category: 'food', kind: KIND.deli, zone: 'unpaid',
    name: l('惣菜 ひなた菜', 'Hinatana Deli'),
    search: ['そうざいひなたな', 'hinatana', 'deli', 'そうざい', 'bento', 'べんとう'],
    hours: h('10:00', '21:00'), crowd: 1, tags: [TAG.takeout, TAG.cashless],
    priority: 4,
  });
  b.poi({
    key: 'wagashi-tsukino', unit: 'wagashi-tsukino', attach: 'b_r3', category: 'shop', kind: KIND.sweets, zone: 'unpaid',
    name: l('和菓子 月乃兎', 'Tsukino-Usagi Wagashi'),
    search: ['わがしつきのうさぎ', 'tsukinousagi', 'wagashi', 'sweets', 'おみやげ', 'gift'],
    hours: h('09:30', '20:30'), tags: [TAG.gift, TAG.cashless],
    priority: 3,
  });
  b.poi({
    key: 'ramen-shiomi', unit: 'ramen-shiomi', attach: 'b_r4', category: 'food', kind: KIND.noodle, zone: 'unpaid',
    name: l('中華そば 汐見軒', 'Shiomiken Ramen'),
    search: ['ちゅうかそばしおみけん', 'shiomiken', 'ramen', 'らーめん', 'ラーメン', 'noodle'],
    hours: h('11:00', '22:30', l('ラストオーダー 22:00', 'Last order 22:00')), crowd: 2, seats: 22, tags: [TAG.counter],
    description: l('煮干しと鶏の澄んだスープ。昼どきは行列になります。', 'Clear niboshi-and-chicken broth. Expect a queue at lunch.'),
    priority: 5,
  });
  b.poi({
    key: 'miyage', unit: 'miyage', attach: 'b_s2', category: 'shop', kind: KIND.sweets, zone: 'unpaid',
    name: l('桜町みやげ処', 'Sakuramachi Gift Hall'),
    search: ['さくらまちみやげどころ', 'miyage', 'souvenir', 'gift', 'おみやげ', 'お土産'],
    hours: h('08:00', '21:00'), crowd: 1, tags: [TAG.gift, TAG.cashless],
    priority: 4,
  });

  // — restrooms —
  // `has` lists what the block offers, in sign order: men, women, barrier-free, diaper, ostomate.
  const amenities = (has: string): RestroomAmenities => ({
    men: has.includes('M'),
    women: has.includes('W'),
    accessible: has.includes('A'),
    diaper: has.includes('D'),
    ostomate: has.includes('O'),
  });
  const wc = (key: string, attach: string, ja: string, en: string, zone: FareZone, has: string, crowd: CrowdLevel) => {
    const restroom = amenities(has);
    const mp = restroom.accessible && restroom.ostomate;
    return b.poi({
      key, unit: key, attach, zone, category: 'restroom', kind: mp ? KIND.wcmp : KIND.wc, name: l(ja, en),
      search: [
        'といれ', 'toilet', 'restroom', 'wc', 'お手洗い', 'おてあらい', '化粧室', 'bathroom',
        ...(restroom.accessible ? ['たきのう', 'accessible', 'wheelchair', '車いす', 'バリアフリー'] : []),
        ...(restroom.diaper ? ['おむつ', 'おむつ替え', 'baby', 'diaper'] : []),
        ...(restroom.ostomate ? ['おすとめいと', 'オストメイト', 'ostomate'] : []),
      ],
      hours: allDay, accessible: restroom.accessible, restroom, crowd,
      priority: mp ? 6 : 7,
    });
  };
  wc('wc-1f-free', 'f_a', 'トイレ（北口コンコース）', 'Restrooms — North Concourse', 'unpaid', 'MWD', 1);
  wc('wc-1f-free-mp', 'f_a', '多機能トイレ（北口コンコース）', 'Multipurpose Restroom — North Concourse', 'unpaid', 'MWADO', 0);
  wc('wc-1f-paid', 'p_s4', 'トイレ（改札内 南）', 'Restrooms — Inside Gates, South', 'paid', 'MWD', 0);
  wc('wc-1f-paid-mp', 'p_s4', '多機能トイレ（改札内 南）', 'Multipurpose Restroom — Inside Gates', 'paid', 'MWADO', 2);
  wc('wc-m2f', 'm_c3', 'トイレ（中2階）', 'Restrooms — Mezzanine', 'paid', 'MWAD', 0);
  wc('wc-b1', 'b_s1', 'トイレ（地下1階）', 'Restrooms — B1 Concourse', 'unpaid', 'MW', 1);

  // — coin lockers —
  const ic = l('交通系IC・現金', 'IC card or cash');
  b.poi({
    key: 'locker-b1-north', unit: 'locker-b1-north', attach: 'b_r1', category: 'locker', kind: KIND.locker, zone: 'unpaid',
    name: l('コインロッカー 地下1階 北', 'Coin Lockers — B1 North'),
    search: ['こいんろっかー', 'locker', 'ろっかー', 'luggage', '荷物', 'にもつ', 'baggage'],
    hours: allDay, tags: [TAG.large, TAG.ic],
    locker: {
      reservable: true, payment: ic,
      rows: [
        { size: 'SS', priceYen: 400, free: 23, total: 40, dimsCm: '20×34×57' },
        { size: 'S', priceYen: 500, free: 12, total: 36, dimsCm: '32×34×57' },
        { size: 'M', priceYen: 700, free: null, total: 20, dimsCm: '55×34×57' },
        { size: 'L', priceYen: 900, free: 0, total: 8, dimsCm: '84×34×57' },
        { size: 'LW', priceYen: 1100, free: 1, total: 4, dimsCm: '84×64×57' },
      ],
    },
    priority: 7,
  });
  b.poi({
    key: 'cloak-b1', unit: 'cloak-b1', attach: 'b_ne', category: 'locker', zone: 'unpaid',
    kind: l('手荷物預かり所（クローク）', 'Staffed luggage counter'),
    name: l('手荷物預かり クローク 地下1階', 'Luggage Counter (Cloak) — B1 East'),
    search: ['てにもつあずかり', 'くろーく', 'クローク', 'cloak', 'luggage', 'baggage', '荷物', 'にもつ', '手荷物', 'あずかり', 'suitcase', 'スーツケース'],
    hours: h('08:00', '20:00', l('当日中のお引き取り', 'Same-day collection only')), crowd: 0,
    counter: {
      priceYen: 800,
      unit: l('1個・1日', 'per item, per day'),
      note: l('ロッカーに入らない大きさの荷物もお預かりします。', 'Takes bags too large for any locker.'),
    },
    tags: [TAG.large, TAG.cashless],
    description: l(
      '係員がお預かりする有人カウンター。スーツケース、ベビーカー、楽器など大きな荷物に対応します。',
      'A staffed counter that looks after suitcases, strollers, instruments and other oversized bags.',
    ),
    priority: 5,
  });
  b.poi({
    key: 'locker-1f-east', unit: 'locker-1f-east', attach: 'f_g', category: 'locker', kind: KIND.locker, zone: 'unpaid',
    name: l('コインロッカー 東口', 'Coin Lockers — East Exit'),
    search: ['こいんろっかー', 'locker', 'ろっかー', 'luggage', '荷物', 'にもつ'],
    hours: allDay, tags: [TAG.ic],
    locker: {
      reservable: false, payment: ic,
      rows: [
        { size: 'S', priceYen: 500, free: 6, total: 24, dimsCm: '32×34×57' },
        { size: 'M', priceYen: 700, free: 4, total: 12, dimsCm: '55×34×57' },
        { size: 'L', priceYen: 900, free: null, total: 6, dimsCm: '84×34×57' },
      ],
    },
    priority: 6,
  });
  b.poi({
    key: 'locker-1f-paid', unit: 'locker-1f-paid', attach: 'p_w2', category: 'locker', kind: KIND.locker, zone: 'paid',
    name: l('コインロッカー 改札内', 'Coin Lockers — Inside Gates'),
    search: ['こいんろっかー', 'locker', 'ろっかー', 'luggage', '荷物', 'にもつ'],
    hours: allDay, tags: [TAG.ic],
    locker: {
      reservable: false, payment: l('交通系ICのみ', 'IC card only'),
      rows: [
        { size: 'SS', priceYen: 300, free: 9, total: 16, dimsCm: '20×34×57' },
        { size: 'S', priceYen: 500, free: 3, total: 12, dimsCm: '32×34×57' },
      ],
    },
    priority: 5,
  });
  b.poi({
    key: 'locker-annex', unit: 'locker-annex', attach: 'a_hub', category: 'locker', kind: KIND.locker, zone: 'unpaid',
    name: l('コインロッカー バスターミナル', 'Coin Lockers — Bus Terminal'),
    search: ['こいんろっかー', 'locker', 'ろっかー', 'luggage', '荷物', 'にもつ', 'bus'],
    hours: h('05:00', '24:00'), tags: [TAG.large], outsideStation: true,
    locker: {
      reservable: true, payment: ic,
      rows: [
        { size: 'S', priceYen: 500, free: 0, total: 18, dimsCm: '32×34×57' },
        { size: 'M', priceYen: 700, free: 7, total: 14, dimsCm: '55×34×57' },
        { size: 'L', priceYen: 900, free: 5, total: 10, dimsCm: '84×34×57' },
      ],
    },
    priority: 4,
  });

  // — info & tickets —
  b.poi({
    key: 'ticket-office', unit: 'ticket-office', attach: 'f_b', category: 'info', kind: KIND.info, zone: 'unpaid',
    name: l('きっぷうりば', 'Ticket Office'),
    search: ['きっぷうりば', 'ticket', 'きっぷ', '切符', '定期', 'teiki', 'pass'],
    hours: h('05:30', '23:00'), crowd: 1, priority: 6,
  });
  b.poi({
    key: 'tourist-info', unit: 'tourist-info', attach: 'f_d', category: 'info', kind: KIND.info, zone: 'unpaid',
    name: l('観光案内所', 'Tourist Information'),
    search: ['かんこうあんないじょ', 'information', 'tourist', 'あんない', '案内', 'info'],
    hours: h('09:00', '19:00'), tags: [l('多言語対応', 'Multilingual staff'), TAG.wifi], priority: 5,
  });
  b.poi({
    key: 'lounge', unit: 'lounge', attach: 'm_c2', category: 'info', kind: l('待合室', 'Waiting room'), zone: 'paid',
    name: l('待合ラウンジ', 'Waiting Lounge'),
    search: ['まちあいらうんじ', 'waiting', 'lounge', '待合', 'まちあい'],
    hours: allDay, crowd: 0, seats: 64, tags: [TAG.outlet, TAG.wifi, TAG.wheelchair], priority: 4,
  });
  b.poi({
    key: 'express-tickets', unit: 'express-tickets', attach: 'm_c3', category: 'info', kind: KIND.info, zone: 'paid',
    name: l('特急線きっぷうりば', 'Express Ticket Counter'),
    search: ['とっきゅうせんきっぷうりば', 'express', 'ticket', 'きっぷ', 'とっきゅう', '特急'],
    hours: h('05:30', '22:30'), crowd: 1, priority: 4,
  });
  b.poi({
    key: 'bus-office', unit: 'bus-office', attach: 'a_e', category: 'info', kind: l('バス案内・待合室', 'Bus tickets & waiting room'), zone: 'unpaid',
    name: l('バスターミナル 案内所', 'Bus Terminal Information'),
    search: ['ばすたーみなるあんないじょ', 'bus', 'ばす', 'バス', 'terminal', 'highway bus'],
    hours: h('06:00', '23:00'), crowd: 1, seats: 36, tags: [TAG.wifi, TAG.outlet], outsideStation: true,
    description: l('高速バス・空港連絡バスのきっぷと待合室。駅前広場の向かい、地下通路でも直結しています。', 'Tickets and a waiting room for highway and airport buses — across the station plaza, also linked by the underground passage.'),
    priority: 5,
  });

  // — ticket gates —
  const gate = (key: string, level: LevelKey, x: number, y: number, at: string, ja: string, en: string, icOnly = false) =>
    b.poi({
      key, level, x, y, at, zone: 'unpaid', category: 'gate', kind: KIND.gate, name: l(ja, en), icOnly,
      search: ['かいさつ', 'gate', 'ticket gate', '改札', 'kaisatsu', ...(icOnly ? ['ic'] : [])],
      hours: allDay, priority: 8,
    });
  gate('gate-central', '1F', -4, 12, 'g_c_out', '中央改札', 'Central Gate');
  gate('gate-east', '1F', 38, 12, 'g_e_out', '東改札', 'East Gate', true);
  gate('gate-express', 'M2F', 32, -14, 'm_gx_out', '特急線のりかえ改札', 'Express Transfer Gate');
  gate('gate-midorigaoka', 'B1F', 14, -3, 'b_g_out', '緑ヶ丘線改札', 'Midorigaoka Line Gate');

  // — elevators —
  const ev = (id: string, level: LevelKey, at: string, x: number, y: number, zone: FareZone, serves: LevelKey[], ja: string, en: string) =>
    b.poi({
      key: `ev-${id}`, level, x, y, at, zone, category: 'elevator', kind: KIND.ev,
      name: l(`エレベーター ${id}（${ja}）`, `Elevator ${id} — ${en}`),
      search: ['えれべーたー', 'elevator', 'lift', 'ev', id.toLowerCase(), 'バリアフリー', 'step free', 'wheelchair'],
      hours: allDay, connectorId: id, serves, accessible: true, tags: [TAG.wheelchair, TAG.stroller], priority: 6,
    });
  ev('EV-A', '1F', 'p_ev_a', 18, -1.5, 'paid', ['1F', 'M2F', '2F'], '青葉線ホーム 中央', 'Aoba Line platform, centre');
  ev('EV-B', '1F', 'p_ev_b', 50, -1.5, 'paid', ['1F', 'M2F', '2F'], '青葉線ホーム 東', 'Aoba Line platform, east');
  ev('EV-C', '1F', 'l_evc', -56.5, 4.5, 'unpaid', ['B1F', '1F'], '西口・地下1階', 'West Exit & B1');
  ev('EV-D', 'B1F', 'b_evd', 20, 2.6, 'paid', ['B2F', 'B1F'], '緑ヶ丘線ホーム', 'Midorigaoka Line platform');
  ev('EV-E', 'M2F', 'x_ev', 25.5, -22, 'paid', ['M2F', '2F'], '特急線ホーム', 'Express platform');

  // — platforms —
  const plat = (key: string, level: LevelKey, x: number, y: number, at: string, lineId: string, ja: string, en: string) =>
    b.poi({
      key, level, x, y, at, zone: 'paid', category: 'platform', kind: KIND.platform, name: l(ja, en), lineId,
      search: ['のりば', 'ほーむ', 'platform', 'track', 'ホーム', 'home', 'ばんせん', '番線'],
      hours: allDay, priority: 9,
    });
  plat('track-1', '2F', 30, 4.2, 'q_d', 'aoba', '青葉線 1番線（星見ヶ原方面）', 'Aoba Line Track 1 — for Hoshimigahara');
  plat('track-2', '2F', -12, -4.4, 'q_c', 'aoba', '青葉線 2番線（潮風浜方面）', 'Aoba Line Track 2 — for Shiokazehama');
  plat('track-3', 'B2F', -4, 4.2, 'c_c', 'midorigaoka', '緑ヶ丘線 3番線（若葉の森方面）', 'Midorigaoka Line Track 3 — for Wakabanomori');
  plat('track-4', 'B2F', -30, -4.2, 'c_w', 'midorigaoka', '緑ヶ丘線 4番線（空見台方面）', 'Midorigaoka Line Track 4 — for Soramidai');
  plat('track-11', '2F', 9, -17.8, 'e_c', 'express', '特急線 11番線（上り）', 'Express Track 11 — Inbound');
  plat('track-12', '2F', -22, -26.4, 'e_w', 'express', '特急線 12番線（下り）', 'Express Track 12 — Outbound');

  // — exits —
  const exit = (key: string, x: number, y: number, at: string, ja: string, en: string, extra: string[] = []) =>
    b.poi({
      key, level: '1F', x, y, at, zone: 'unpaid', category: 'exit', kind: KIND.exit, name: l(ja, en),
      search: ['でぐち', 'exit', '出口', 'deguchi', ...extra], hours: allDay, outsideStation: true, priority: 8,
    });
  exit('exit-north', 0, 32, 'f_nexit', '北口（駅前広場・バスターミナル）', 'North Exit — Station Plaza & Bus Terminal', ['きたぐち', 'north', 'bus', 'taxi', 'たくしー']);
  exit('exit-west', -60, 22, 'f_wexit', '西口', 'West Exit', ['にしぐち', 'west']);
  exit('exit-east', 60, 22, 'f_eexit', '東口', 'East Exit', ['ひがしぐち', 'east']);
  exit('exit-south', -50, -32, 'l_sexit', '南口', 'South Exit', ['みなみぐち', 'south']);

  // — wheelchair boarding points: one marked door position per platform edge —
  b.boardingPoint('track-1', '2F', 40, 5.55, 'aoba');
  b.boardingPoint('track-2', '2F', 24, -5.55, 'aoba');
  b.boardingPoint('track-11', '2F', 24, -16.45, 'express');
  b.boardingPoint('track-12', '2F', 14, -27.55, 'express');
  b.boardingPoint('track-3', 'B2F', 14, 5.55, 'midorigaoka');
  b.boardingPoint('track-4', 'B2F', -16, -5.55, 'midorigaoka');

  return b;
}

const FLOORS: Floor[] = [
  { levelId: LEVEL.B2F, ordinal: -2, shortName: 'B2F', name: l('地下2階 緑ヶ丘線ホーム', 'B2 · Midorigaoka Line platform'), zM: Z.B2F },
  { levelId: LEVEL.B1F, ordinal: -1, shortName: 'B1F', name: l('地下1階 地下コンコース', 'B1 · Underground concourse'), zM: Z.B1F },
  { levelId: LEVEL['1F'], ordinal: 0, shortName: '1F', name: l('1階 コンコース', '1F · Main concourse'), zM: Z['1F'] },
  { levelId: LEVEL.M2F, ordinal: 1, shortName: 'M2F', name: l('中2階 のりかえ通路', 'M2F · Transfer mezzanine'), zM: Z.M2F },
  { levelId: LEVEL['2F'], ordinal: 2, shortName: '2F', name: l('2階 青葉線・特急線ホーム', '2F · Aoba Line & Express platforms'), zM: Z['2F'] },
];

const LINES: Line[] = [
  { id: 'aoba', name: l('青葉線', 'Aoba Line'), color: LINE_COLORS.aoba, symbol: 'A' },
  { id: 'midorigaoka', name: l('緑ヶ丘線', 'Midorigaoka Line'), color: LINE_COLORS.midorigaoka, symbol: 'M' },
  { id: 'express', name: l('特急線', 'Express'), color: LINE_COLORS.express, symbol: 'E' },
];

export interface SyntheticStation {
  station: Station;
  plan: StationPlan;
}

let cached: SyntheticStation | null = null;

export function sakuramachiCentral(): SyntheticStation {
  if (cached) return cached;
  const b = build();
  const station: Station = {
    meta: {
      id: 'sakuramachi-central',
      name: l('桜町中央', 'Sakuramachi Central'),
      source: 'synthetic',
      credits: ['Synthetic fixture — no real station, operator or tenant data'],
    },
    floors: FLOORS,
    graph: { nodes: b.nodes, edges: b.edges },
    pois: b.pois,
    lines: LINES,
    edgeMarkers: b.edgeMarkers,
    hereNodeId: b.id('f_here'),
    defaultLevelId: LEVEL['1F'],
  };
  const plan: StationPlan = {
    floors: [b.floors.B2F, b.floors.B1F, b.floors['1F'], b.floors.M2F, b.floors['2F']],
    connectors: b.connectors,
    bounds: [-60, -32, 60, 60],
  };
  cached = { station, plan };
  return cached;
}

export const SAKURAMACHI_LEVELS = LEVEL;
