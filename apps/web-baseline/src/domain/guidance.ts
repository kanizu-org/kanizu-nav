import type { ConnectorKind, L10n, LevelId, Station } from './types.ts';
import { WALK_SPEED_MPS } from './types.ts';
import { edgeLengthM, pathPolyline, type RouteHop, type RoutePath, type RoutePoint } from './routing.ts';

/**
 * Turns a raw path into the bilingual step list the guidance UI renders.
 * Mirrors what the native router will emit, so the UI only ever consumes `RouteStep[]`.
 */

export type StepKind = 'start' | 'walk' | 'gate' | 'stairs' | 'escalator' | 'elevator' | 'ramp' | 'moving_walkway' | 'arrive';
export type Turn = 'straight' | 'left' | 'right' | 'back';

export interface RouteStep {
  kind: StepKind;
  levelId: LevelId;
  /** Set only when the step changes floor. A connector that stays on its floor leaves it unset. */
  toLevelId?: LevelId;
  title: L10n;
  detail?: L10n;
  distanceM: number;
  /** Distance walked from the origin once this step is complete. */
  cumulativeM: number;
  seconds: number;
  /** Inclusive polyline vertex range this step covers. */
  ptRange: [number, number];
  /** Graph node the traveller stands on when this step begins — the reroute origin. */
  fromNodeId: number;
  /** Display name of the gate or connector this step uses, when it has one. */
  name?: L10n;
  connectorId?: string;
  icOnly?: boolean;
  direction?: 'up' | 'down';
  uturn?: boolean;
  gateDirection?: 'enter' | 'exit';
  turn?: Turn;
  outdoor?: boolean;
}

export interface RouteSummary {
  levels: LevelId[];
  connectors: { kind: ConnectorKind; connectorId?: string; from: LevelId; to: LevelId }[];
  gates: number;
  outdoorM: number;
  stepFree: boolean;
}

export interface GuidedRoute {
  path: RoutePath;
  points: RoutePoint[];
  steps: RouteStep[];
  summary: RouteSummary;
  /** Cumulative 3D length at each polyline vertex. */
  cumulative: number[];
}

const TURN_SPLIT_DEG = 50;
const MIN_LEG_M = 7;

function headingDeg(ax: number, ay: number, bx: number, by: number) {
  return (Math.atan2(by - ay, bx - ax) * 180) / Math.PI;
}

function turnFrom(prevDeg: number | null, nextDeg: number | null): Turn | undefined {
  if (prevDeg == null || nextDeg == null) return undefined;
  let d = nextDeg - prevDeg;
  while (d > 180) d -= 360;
  while (d < -180) d += 360;
  if (Math.abs(d) < 35) return 'straight';
  if (Math.abs(d) > 150) return 'back';
  // ENU: counter-clockwise (positive) is a left turn.
  return d > 0 ? 'left' : 'right';
}

const connectorNoun: Record<ConnectorKind, L10n> = {
  stairs: { ja: '階段', en: 'the stairs' },
  escalator: { ja: 'エスカレーター', en: 'the escalator' },
  elevator: { ja: 'エレベーター', en: 'the elevator' },
  ramp: { ja: 'スロープ', en: 'the ramp' },
  moving_walkway: { ja: '動く歩道', en: 'the moving walkway' },
};

export function buildGuidance(station: Station, path: RoutePath, destName: L10n, originName: L10n): GuidedRoute {
  const points = pathPolyline(path);
  const floorName = (id: LevelId) => station.floors.find((f) => f.levelId === id)?.shortName ?? id;

  const cumulative: number[] = [0];
  for (let i = 1; i < points.length; i++) {
    const a = points[i - 1];
    const b = points[i];
    cumulative.push(cumulative[i - 1] + Math.hypot(b.x - a.x, b.y - a.y, b.z - a.z));
  }

  // last polyline vertex of each hop
  const hopEnd: number[] = new Array(path.hops.length).fill(0);
  points.forEach((p, i) => {
    hopEnd[p.hop] = i;
  });
  const hopStart = (i: number) => (i === 0 ? 0 : hopEnd[i - 1]);

  type Group = { type: 'walk' | 'gate' | 'connector'; hops: number[] };
  const groups: Group[] = [];
  path.hops.forEach((hop, i) => {
    const e = hop.edge;
    const type: Group['type'] = e.connector ? 'connector' : e.fareGate ? 'gate' : 'walk';
    const last = groups[groups.length - 1];
    const sameConnector =
      type === 'connector' &&
      last?.type === 'connector' &&
      path.hops[last.hops[0]].edge.connector === e.connector &&
      path.hops[last.hops[0]].edge.connectorId === e.connectorId &&
      e.connectorId != null;
    if (last && ((type === 'walk' && last.type === 'walk') || sameConnector)) last.hops.push(i);
    else groups.push({ type, hops: [i] });
  });

  const maneuverName = (g: Group | undefined): L10n => {
    if (!g) return destName;
    const hop = path.hops[g.hops[0]];
    const e = hop.edge;
    if (g.type === 'gate') return e.name ?? { ja: '改札', en: 'the ticket gate' };
    if (g.type === 'connector') {
      if (e.connector === 'elevator' && e.connectorId)
        return { ja: `エレベーター ${e.connectorId}`, en: `elevator ${e.connectorId}` };
      return e.name ?? connectorNoun[e.connector!];
    }
    return destName;
  };

  const steps: RouteStep[] = [];
  const first = path.hops[0];
  steps.push({
    kind: 'start',
    levelId: first ? first.from.levelId : station.defaultLevelId,
    title: originName,
    distanceM: 0,
    cumulativeM: 0,
    seconds: 0,
    ptRange: [0, 0],
    fromNodeId: first ? first.from.id : station.hereNodeId,
  });

  let lastHeading: number | null = null;
  const secondsOf = (hops: RouteHop[]) => hops.reduce((s, h) => s + h.edge.costM, 0) / WALK_SPEED_MPS;

  groups.forEach((g, gi) => {
    const hops = g.hops.map((i) => path.hops[i]);
    const a = hopStart(g.hops[0]);
    const b = hopEnd[g.hops[g.hops.length - 1]];
    const firstHop = hops[0];
    const lastHop = hops[hops.length - 1];

    if (g.type === 'walk') {
      const target = maneuverName(groups[gi + 1]);
      const isLastWalk = gi === groups.length - 1;
      // Split the run at real corners so each card is one decision.
      const cuts: number[] = [a];
      let legStart = a;
      for (let i = a + 1; i < b; i++) {
        const p0 = points[i - 1];
        const p1 = points[i];
        const p2 = points[i + 1];
        const inLen = Math.hypot(p1.x - p0.x, p1.y - p0.y);
        const outLen = Math.hypot(p2.x - p1.x, p2.y - p1.y);
        if (inLen < 0.5 || outLen < 0.5) continue;
        const t = turnFrom(headingDeg(p0.x, p0.y, p1.x, p1.y), headingDeg(p1.x, p1.y, p2.x, p2.y));
        const sinceCut = cumulative[i] - cumulative[legStart];
        const remaining = cumulative[b] - cumulative[i];
        let d = headingDeg(p1.x, p1.y, p2.x, p2.y) - headingDeg(p0.x, p0.y, p1.x, p1.y);
        while (d > 180) d -= 360;
        while (d < -180) d += 360;
        if (t !== 'straight' && Math.abs(d) >= TURN_SPLIT_DEG && sinceCut >= MIN_LEG_M && remaining >= MIN_LEG_M) {
          cuts.push(i);
          legStart = i;
        }
      }
      cuts.push(b);
      const outdoor = hops.some((h) => h.edge.outdoor);
      for (let c = 0; c < cuts.length - 1; c++) {
        const s = cuts[c];
        const e = cuts[c + 1];
        if (e <= s) continue;
        const firstSeg = points[s + 1];
        const heading = headingDeg(points[s].x, points[s].y, firstSeg.x, firstSeg.y);
        const turn = turnFrom(lastHeading, heading);
        const finalLeg = c === cuts.length - 2;
        const dist = cumulative[e] - cumulative[s];
        let title: L10n;
        if (finalLeg) {
          title = isLastWalk
            ? { ja: `${target.ja}へ`, en: `Continue to ${target.en}` }
            : { ja: `${target.ja}へ進む`, en: `Head to ${target.en}` };
        } else {
          const next = turnFrom(
            headingDeg(points[e - 1].x, points[e - 1].y, points[e].x, points[e].y),
            headingDeg(points[e].x, points[e].y, points[e + 1].x, points[e + 1].y),
          );
          title =
            next === 'left'
              ? { ja: 'この先、左へ', en: 'Ahead, turn left' }
              : next === 'right'
                ? { ja: 'この先、右へ', en: 'Ahead, turn right' }
                : { ja: '直進する', en: 'Go straight' };
        }
        const detail: L10n = outdoor
          ? { ja: `${target.ja}方面 · 屋外`, en: `Toward ${target.en} · outdoors` }
          : { ja: `${target.ja}方面`, en: `Toward ${target.en}` };
        steps.push({
          kind: 'walk',
          levelId: firstHop.from.levelId,
          title,
          detail: finalLeg ? (outdoor ? { ja: '屋外を通ります', en: 'Outdoors' } : undefined) : detail,
          distanceM: dist,
          cumulativeM: cumulative[e],
          seconds: dist / WALK_SPEED_MPS,
          ptRange: [s, e],
          fromNodeId: s === a ? firstHop.from.id : path.hops[points[s].hop].to.id,
          turn,
          outdoor,
        });
        const pe0 = points[e - 1];
        lastHeading = headingDeg(pe0.x, pe0.y, points[e].x, points[e].y);
      }
      return;
    }

    if (g.type === 'gate') {
      const e = firstHop.edge;
      const nextHop = path.hops[g.hops[g.hops.length - 1] + 1];
      const prevHop = path.hops[g.hops[0] - 1];
      let gateDirection: RouteStep['gateDirection'];
      if (nextHop?.edge.paidZone != null) gateDirection = nextHop.edge.paidZone ? 'enter' : 'exit';
      else if (prevHop?.edge.paidZone != null) gateDirection = prevHop.edge.paidZone ? 'exit' : 'enter';
      const name = e.name ?? { ja: '改札', en: 'the ticket gate' };
      steps.push({
        kind: 'gate',
        levelId: firstHop.from.levelId,
        title: { ja: `${name.ja}を通る`, en: `Pass through ${name.en}` },
        detail:
          gateDirection === 'enter'
            ? { ja: '改札内へ入場', en: 'Enter the paid area' }
            : gateDirection === 'exit'
              ? { ja: '改札外へ出場', en: 'Exit the paid area' }
              : undefined,
        distanceM: cumulative[b] - cumulative[a],
        cumulativeM: cumulative[b],
        seconds: secondsOf(hops),
        ptRange: [a, b],
        fromNodeId: firstHop.from.id,
        name: e.name,
        icOnly: e.icOnly,
        gateDirection,
      });
      lastHeading = headingDeg(firstHop.from.x, firstHop.from.y, lastHop.to.x, lastHop.to.y);
      return;
    }

    const e = firstHop.edge;
    const kind = e.connector!;
    const from = firstHop.from.levelId;
    const to = lastHop.to.levelId;
    const up = lastHop.to.z > firstHop.from.z;
    const toName = floorName(to);
    const changesFloor = from !== to;
    let title: L10n;
    if (!changesFloor) {
      // A moving walkway or a level ramp: you ride or cross it, and stay on this floor.
      const noun = e.name ?? connectorNoun[kind];
      title =
        kind === 'moving_walkway'
          ? { ja: `${noun.ja}に乗る`, en: `Ride ${noun.en}` }
          : { ja: `${noun.ja}を進む`, en: `Take ${noun.en}` };
    } else if (kind === 'elevator') {
      const id = e.connectorId ?? '';
      title = {
        ja: `エレベーター${id ? ` ${id}` : ''}で${toName}へ`,
        en: `Take elevator${id ? ` ${id}` : ''} to ${toName}`,
      };
    } else {
      const noun = connectorNoun[kind];
      title = {
        ja: `${noun.ja}で${toName}へ${up ? '上がる' : '下りる'}`,
        en: `Take ${noun.en} ${up ? 'up' : 'down'} to ${toName}`,
      };
    }
    const uturn = hops.some((h) => h.edge.uturn);
    steps.push({
      kind,
      levelId: from,
      toLevelId: changesFloor ? to : undefined,
      title,
      detail: uturn
        ? { ja: '途中の踊り場で折り返します', en: 'U-turn at the mid-landing' }
        : !changesFloor
          ? { ja: '同じ階を進みます', en: 'Stays on this floor' }
          : kind === 'elevator'
            ? { ja: `${floorName(from)} → ${toName}`, en: `${floorName(from)} → ${toName}` }
            : undefined,
      distanceM: hops.reduce((s, h) => s + edgeLengthM(h.edge, h.from, h.to), 0),
      cumulativeM: cumulative[b],
      seconds: secondsOf(hops),
      ptRange: [a, b],
      fromNodeId: firstHop.from.id,
      connectorId: e.connectorId,
      direction: changesFloor ? (up ? 'up' : 'down') : undefined,
      uturn,
    });
    // A connector's exit heading: last horizontal segment, if any.
    lastHeading = null;
    for (let i = b; i > a; i--) {
      const p0 = points[i - 1];
      const p1 = points[i];
      if (Math.hypot(p1.x - p0.x, p1.y - p0.y) > 0.6) {
        lastHeading = headingDeg(p0.x, p0.y, p1.x, p1.y);
        break;
      }
    }
  });

  const lastPt = points.length - 1;
  const lastLevel = path.hops.length ? path.hops[path.hops.length - 1].to.levelId : steps[0].levelId;
  steps.push({
    kind: 'arrive',
    levelId: lastLevel,
    title: destName,
    detail: { ja: '目的地に到着', en: 'You have arrived' },
    distanceM: 0,
    cumulativeM: cumulative[lastPt] ?? 0,
    seconds: 0,
    ptRange: [Math.max(0, lastPt), Math.max(0, lastPt)],
    fromNodeId: path.hops.length ? path.hops[path.hops.length - 1].to.id : station.hereNodeId,
  });

  const levels: LevelId[] = [];
  const pushLevel = (id: LevelId) => {
    if (levels[levels.length - 1] !== id) levels.push(id);
  };
  if (first) pushLevel(first.from.levelId);
  for (const h of path.hops) pushLevel(h.to.levelId);

  const summary: RouteSummary = {
    levels,
    connectors: steps
      .filter((s) => s.toLevelId)
      .map((s) => ({ kind: s.kind as ConnectorKind, connectorId: s.connectorId, from: s.levelId, to: s.toLevelId! })),
    gates: steps.filter((s) => s.kind === 'gate').length,
    outdoorM: path.hops.filter((h) => h.edge.outdoor).reduce((s, h) => s + edgeLengthM(h.edge, h.from, h.to), 0),
    stepFree: path.hops.every((h) => h.edge.stepFree),
  };

  return { path, points, steps, summary, cumulative };
}
