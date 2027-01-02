import type { KnzPackage, KnzSession, KnzTransit, KnzWasmGlue } from '../../../../crates/knz-ffi/web/knz-web.js';
import { clock } from '../lib/clock.ts';
import { useStationPair } from '../state/world.ts';
import { useJourney, type JourneyState, type Message, type Profile, type Side, type Snapshot, type Train } from '../state/journey.ts';
import type { RustGuidedRoute, RustPositionResponse } from './types.ts';
import type { WorldMap } from './world.ts';
import { TransitFeed, type Face } from './transitFeed.ts';

export interface Command {
  id: number;
  revision: number;
  target: 'session_a' | 'session_b' | 'map' | 'host';
  method: string;
  payload: Record<string, unknown>;
}
type Action = 'journey.start' | 'journey.event' | 'journey.restore';

/** The engine, not an async host, owns revision checks, retries and prompts. */
export async function drive(
  engine: Pick<KnzTransit, 'call'>,
  method: Action,
  input: object,
  run: (command: Command) => Promise<unknown>,
) {
  const queue: Command[] = JSON.parse(timedCall(engine, method, input));
  for (const c of queue) {
    let answer;
    try {
      answer = { reply: await run(c) };
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      const match = /^(\w+): (.*)$/.exec(message);
      answer = { error: { code: match?.[1] ?? 'host_error', message: match?.[2] ?? message } };
    }
    queue.push(...JSON.parse(timedCall(engine, 'journey.reply', { id: c.id, revision: c.revision, ...answer })));
  }
}

interface End {
  id: string;
  pkg: KnzPackage;
  session: KnzSession;
  face: Face;
  faces: Face[];
}
interface Save {
  ids: [string, string];
  snapshot: Snapshot;
  outages: string[];
  now: number;
  automatic: boolean;
}
interface Frame {
  world: { animating: boolean; trains: Train[] };
  station?: { animating: boolean; cars: { highlight: boolean }[] };
}
interface Walk {
  side: Side;
  guidance: RustGuidedRoute;
  levelId: string;
  elapsed: number;
}
const sides: Side[] = ['a', 'b'];
const entrance = { node_id: 100 }; // §12 synthetic west entrances
const update = useJourney.setState;

export function timedCall(engine: Pick<KnzTransit, 'call'>, method: Action | 'transit.offers' | 'transit.frame' | 'journey.state' | 'journey.reply', input: object = {}) {
  return engine.call(method, JSON.stringify({ ...input, ...clock.time() }));
}

/** The synthetic provider and scrubber are inputs to the same engine loop as
 * live data. Neither the clock nor an observed train can confirm boarding. */
export class Transit {
  private readonly glue: KnzWasmGlue;
  private engine: KnzTransit;
  private readonly world: WorldMap;
  private readonly wake: () => void;
  private readonly start: number;
  private readonly timer: ReturnType<typeof setInterval>;
  private feed?: TransitFeed;
  private pollTimer?: ReturnType<typeof setInterval>;
  private initialPoll?: Promise<void>;
  private railway?: string;
  private readonly ends: Partial<Record<Side, End>> = {};
  private ids?: [string, string];
  private walk?: Walk;
  private indoorSide?: Side;
  private outages: string[] = [];
  private paused = false;
  private working = false;
  private dead = false;
  private lastTick: number;
  private sample = performance.now();
  private reduced = false;
  private lastFrame = '';
  private moving = false;
  automatic = true;
  active = false;
  displayed?: Frame;

  constructor(glue: KnzWasmGlue, engine: KnzTransit, world: WorldMap, wake: () => void) {
    this.glue = glue;
    this.engine = engine;
    this.world = world;
    this.wake = wake;
    if (world.assets.transitGateway) {
      this.start = this.lastTick = clock.now();
      this.connect();
      this.timer = setInterval(() => {
        if (this.working) return;
        if (this.active && this.railway) void this.event('tick');
        else this.frame(this.reduced, true);
      }, 1000);
      return;
    }
    this.start = JSON.parse(engine.call('transit.load', '{"demo":true}')).clock_start_unix_ms;
    clock.demo(this.start);
    this.lastTick = this.start;
    update({ enabled: true, simulated: true });
    this.timer = setInterval(() => {
      if (!this.automatic || this.working) return;
      const delta = Math.floor(performance.now() - this.sample);
      if (clock.now() + delta >= this.lastTick + 1000) void this.advance(delta);
    }, 1000);
    this.wake();
  }

  private connect() {
    const feed = this.feed = new TransitFeed(this.world.assets.transitGateway!, this.engine);
    const poll = async () => {
      try {
        await feed.poll();
        if (!this.dead && this.feed === feed) this.frame(this.reduced, true);
      } catch (error) {
        if (!this.dead && this.feed === feed) console.warn('[transit] gateway unavailable:', error);
      }
    };
    this.initialPoll = poll();
    this.pollTimer = setInterval(poll, 10_000);
    update({ enabled: true, simulated: false });
  }

  /** Load the package-bound calibration without blocking an ordinary map mount. */
  async stationOpened(id: string, pkg: KnzPackage) {
    const station = this.world.assets.stations?.get(id);
    if (!this.feed || !station?.indoor || this.active) return;
    this.engine.openPackage(pkg, station.sha256);
    await this.feed.calibration(station);
  }

  private async open(side: Side, id: string) {
    const assets = this.world.assets;
    const bytes = new Uint8Array(await (await assets.load(id, { cachedOnly: !!this.feed })).arrayBuffer());
    if (this.dead) throw new Error('closed');
    const pkg = new this.glue.KnzPackage(bytes, 'full');
    try {
      let faces: Face[];
      if (this.feed) {
        const station = assets.stations?.get(id);
        if (!station?.indoor) throw new Error('Station unavailable');
        this.engine.openPackage(pkg, station.sha256);
        faces = await this.feed.calibration(station);
        if (this.dead) throw new Error('closed');
      } else {
        const doc = assets.calibration!(id);
        const calibration = JSON.parse(doc);
        this.engine.openPackage(pkg, calibration.package_sha256);
        this.engine.call('transit.load', doc);
        faces = calibration.faces;
      }
      this.ends[side] = { id, pkg, session: new this.glue.KnzSession(pkg), faces, face: faces[0] };
    } catch (e) {
      pkg.free();
      throw e;
    }
  }

  private release(side: Side) {
    const end = this.ends[side];
    delete this.ends[side];
    end?.session.free();
    end?.pkg.free();
  }

  private session(side: Side, method: string, payload: unknown) {
    const end = this.ends[side];
    if (!end) throw new Error('no_session: station not open');
    return JSON.parse(end.session.call(method, JSON.stringify(payload)));
  }

  private overlay(side: Side) {
    // A transit poll never manufactures a fresh facility observation.
    if (this.feed) return {};
    const now = clock.now();
    const outages = (side === 'a' ? [] : this.outages).map((asset_id) => ({ asset_id, status: 'out_of_service' }));
    const { fence } = this.session(side, 'overlay.apply', {
      station_id: this.ends[side]!.id,
      generated_at: new Date(now).toISOString(),
      valid_until: new Date(now + 3600000).toISOString(),
      outages,
    });
    const { generated_at_unix_ms, valid_until_unix_ms } = this.session(side, 'overlay.status', { now_unix_ms: now });
    return { fence, lift_out: !!outages.length, generated_at_unix_ms, valid_until_unix_ms };
  }

  private map(method: string, payload: unknown = {}) {
    const result = JSON.parse(this.world.map.call(method, JSON.stringify(payload)));
    this.wake();
    return result;
  }

  private doorMarker(walk: Walk) {
    const end = this.ends[walk.side];
    const door = walk.side === 'a' ? walk.guidance.points.at(-1) : walk.guidance.points[0];
    if (!door || !end) return;
    const [east_m, north_m] = door.xyz;
    this.map('map.set_markers', {
      markers: [{ id: 2, class: 'designated_point', level_id: end.face.level_id, east_m, north_m }],
    });
  }

  /** A camera eviction or cancelled descent doesn't end the indoor lease.
   * Reattaching the original session also restores its route and position bridge. */
  mountRequested(epoch: number) {
    const side = this.indoorSide;
    if (this.dead || !this.active || !side) return;
    const end = this.ends[side];
    const { request } = this.world.state;
    if (!end || !request?.can_mount || request.epoch !== epoch || request.station_id !== end.id) return;
    try {
      if (this.world.map.mountRequested(end.pkg, end.session, epoch) === undefined) return;
      const walk = this.walk?.side === side ? this.walk : undefined;
      this.map('map.set_mode', { mode: 'oblique_3d' });
      this.map('map.set_floor', { level_id: walk?.levelId ?? end.face.level_id });
      if (walk) this.doorMarker(walk);
      this.lastFrame = '';
    } catch (error) {
      console.warn('[journey] station unavailable:', error);
    }
    this.world.sync();
    this.wake();
  }

  /** Wait for the actual mount generation, not the request epoch. Only the
   * command wait is cancelled by a gesture; later requests still use indoorSide. */
  private async mount(side: Side) {
    this.indoorSide = side;
    const station_id = this.ends[side]!.id;
    const companion_id = this.ends[side === 'a' ? 'b' : 'a']?.id;
    this.map('world.set_journey', { station_id, companion_id });
    if (this.world.state.station_id === station_id) return this.world.state.mount_generation;
    this.map('world.fly_to', { station_id, span_m: 150, tilt_rad: 0.68 });
    this.world.sync();
    while (!this.dead && this.active) {
      const state = this.world.state;
      if (state.station_id === station_id) return state.mount_generation;
      if (state.retry_station_id === station_id || (!state.flying && state.target !== station_id && !state.request?.can_mount)) break;
      await new Promise(requestAnimationFrame);
    }
    throw new Error('mount_cancelled: interrupted flight');
  }

  follow() {
    this.map('world.follow_train');
    this.world.sync();
  }

  private async run({ target, method, payload }: Command) {
    if (target === 'host') {
      if (method === 'notify' && payload.kind !== 'lift_status') update({ notice: payload as unknown as Message });
      return {};
    }
    if (target === 'map') {
      const side = payload.station as Side;
      if (method === 'mount') {
        const token = await this.mount(side);
        if (payload.drop_session) {
          this.release(payload.drop_session as Side);
          this.map('world.set_journey', { station_id: this.ends[side]!.id });
        }
        return token;
      }
      if (method === 'unmount') {
        this.indoorSide = undefined;
        this.world.map.unmount();
        this.world.sync();
      } else if (method === 'follow_train') this.follow();
      else if (method === 'fly_to') this.map('world.fly_to', { station_id: this.ends[side]?.id, span_m: 120, tilt_rad: 0.68 });
      return {};
    }
    const side = target === 'session_a' ? 'a' : 'b';
    const reply = this.session(side, method, payload);
    if (method === 'nav.end') {
      this.walk = undefined;
      update({ via: [], instruction: undefined });
    }
    if (method === 'route.plan' && payload.guidance && reply.guidance) {
      const guidance: RustGuidedRoute = reply.guidance;
      const levelId = this.walk?.side === side ? this.walk.levelId : this.ends[side]!.face.level_id;
      this.walk = { side, guidance, elapsed: 0, levelId };
      const via = guidance.summary.connectors.flatMap((c) => (c.asset_id ? [c.asset_id] : []));
      update({ via, instruction: guidance.steps[0]?.instruction });
      if (this.world.state.station_id === this.ends[side]?.id) this.doorMarker(this.walk);
    }
    return reply;
  }

  private async send(method: Action, input: object) {
    await drive(this.engine, method, input, (c) => this.run(c));
  }

  private async work(action: () => Promise<void>) {
    if (this.dead || this.working) return;
    this.working = true;
    try {
      await action();
      if (this.dead) return;
      if (this.active) {
        const state: JourneyState = JSON.parse(timedCall(this.engine, 'journey.state'));
        update({ state });
      }
      this.frame(this.reduced, true);
    } catch (error) {
      if (!this.dead) {
        console.error('[journey]', error);
        update({ error: true });
      }
    } finally {
      this.working = false;
      this.sample = performance.now();
      if (!this.dead) update({ busy: false });
    }
  }

  plan(from: string, to: string, profile: Profile, saved?: Save) {
    return this.work(async () => {
      update({ busy: true, notice: undefined, error: false });
      if (!this.active) {
        this.active = true;
        this.ids = [from, to];
        this.world.enterJourney();
        await this.open('a', from);
        await this.open('b', to);
        if (!saved && !this.feed) await this.mount('a');
      }
      const a = this.ends.a!,
        b = this.ends.b!;
      const stations = { a: { station_id: a.id, ...this.overlay('a') }, b: { station_id: b.id, ...this.overlay('b') } };
      let direction = a.face?.rail_directions[0];
      if (this.feed) {
        await this.initialPoll;
        if (this.dead) return;
        const link = this.feed.connection(a.faces, b.faces);
        a.face = link.a;
        b.face = link.b;
        direction = link.direction;
      }
      if (saved) {
        await this.send('journey.restore', { snapshot: saved.snapshot, ...stations });
      } else {
        const plan = {
          profile,
          assistance_lead_ms: 0,
          railway: a.face.railway,
          direction,
          a: a.face.station,
          b: b.face.station,
          goal: this.feed ? this.indexedExit(to) : entrance,
        };
        await this.send('journey.start', { plan, from: this.feed ? this.indexedExit(from) : entrance, ...stations });
      }
      this.railway = a.face.railway;
    });
  }

  private indexedExit(id: string) {
    const exit = this.world.info(id)?.exits[0];
    if (!exit) throw new Error('Station has no indexed entrance');
    return { node_id: exit.node_id };
  }

  event(kind: string, data: object = {}) {
    return this.work(() => this.send('journey.event', { kind, ...data }));
  }

  outage(assets: string[]) {
    if (this.feed) return;
    return this.work(async () => {
      this.outages = assets;
      await this.send('journey.event', { kind: 'overlay', side: 'b', ...this.overlay('b') });
    });
  }

  pause() {
    this.paused = !this.paused;
    update({ paused: this.paused });
  }

  /** Synthetic walking samples follow the session's guided distance and duration.
   * Each second is delivered, including when the demo is sped up. */
  advance(ms: number) {
    if (this.feed) return;
    return this.work(async () => {
      const until = clock.now() + ms;
      while (this.lastTick + 1000 <= until) {
        this.lastTick += 1000;
        clock.advance(this.lastTick - clock.now());
        if (!this.active) continue;
        if ((this.lastTick - this.start) % 60000 === 0) {
          for (const side of sides)
            if (this.ends[side]) await this.send('journey.event', { kind: 'overlay', side, ...this.overlay(side) });
        }
        const walk = this.walk;
        if (walk) {
          if (!this.paused) walk.elapsed += 1000;
          const { side, guidance } = walk;
          const progress_m = guidance.summary.distance_m * Math.min(1, walk.elapsed / (1000 * guidance.summary.duration_s));
          const reply: RustPositionResponse = this.session(side, 'position.scrub', { progress_m, timestamp_ms: clock.now() });
          const step = reply.nav && guidance.steps[reply.nav.step_index];
          if (step) {
            walk.levelId = step.level_id;
            if (this.world.state.station_id === this.ends[side]?.id) this.map('map.set_floor', { level_id: step.level_id });
            update({ instruction: step.instruction });
          }
          await this.send('journey.event', { kind: 'walk', side, reply });
        }
        await this.send('journey.event', { kind: 'tick' });
      }
      clock.advance(until - clock.now());
    });
  }

  get animating() {
    return this.moving && !this.dead;
  }

  frame(reduced: boolean, poll = false) {
    if (this.dead) return;
    this.reduced = reduced;
    const { station_id, level } = this.world.state;
    // Sample the same virtual clock between one-second journey events. Never
    // run ahead of a pending walk or overlay update, even after a hidden tab.
    if (!this.feed && this.automatic && this.moving && !this.working && !poll) {
      const delta = Math.min(this.lastTick + 999 - clock.now(), Math.floor(performance.now() - this.sample));
      if (delta > 0) {
        clock.advance(delta);
        this.sample += delta;
      }
    }
    if (!poll && !this.moving && this.displayed && this.lastFrame === `${station_id}:${level}`) return;
    this.lastFrame = `${station_id}:${level}`;
    const raw = timedCall(this.engine, 'transit.frame', { station_id: station_id ?? undefined, reduced_motion: reduced });
    const frame: Frame = JSON.parse(raw);
    this.displayed = frame;
    this.moving = this.automatic && (station_id ? !!frame.station?.animating : level === 1 && frame.world.animating);
    if (this.world.map.setRailFrame(raw)) this.wake();
    if (poll) update({
      trains: frame.world.trains,
      needsStationClockCheck: clock.needsStationClockCheck,
      attributionId: this.railway && this.feed?.attribution(this.railway),
    });
  }

  save(): Save | undefined {
    const snapshot = useJourney.getState().state?.snapshot;
    if (this.ids && snapshot) return { snapshot, ids: this.ids, now: clock.now(), outages: this.outages, automatic: this.automatic };
  }

  restore(saved: Save) {
    // Remote mode previews a timetable, not a simulated walking session.
    if (this.feed) return this.plan(...saved.ids, saved.snapshot.plan.profile);
    clock.demo(saved.now);
    // Rendering can be between whole seconds when the device is lost. Keep
    // the original tick grid so the 60-second overlay refresh still runs.
    this.lastTick = saved.now - ((saved.now - this.start) % 1000);
    this.outages = saved.outages;
    this.automatic = saved.automatic;
    return this.plan(...saved.ids, saved.snapshot.plan.profile, saved);
  }

  end() {
    if (this.working) return;
    this.world.map.unmount();
    this.map('world.set_journey');
    for (const side of sides) this.release(side);
    this.ids = this.walk = this.indoorSide = undefined;
    this.outages = [];
    // Drop retained packages, the old service highlight and pending commands.
    this.railway = undefined;
    this.feed?.dispose();
    clearInterval(this.pollTimer);
    this.engine.free();
    if (this.feed) {
      this.engine = new this.glue.KnzTransit!();
      this.connect();
    } else {
      this.engine = this.glue.KnzTransit!.newDemo!();
      this.engine.call('transit.load', '{"demo":true}');
      clock.demo(this.start);
    }
    this.lastTick = this.start;
    this.sample = performance.now();
    this.displayed = undefined;
    this.paused = this.active = false;
    update({ ...useJourney.getInitialState(), enabled: true, simulated: !this.feed, notice: undefined, instruction: undefined, attributionId: undefined });
    useStationPair.setState({ from: null, to: null });
    this.world.sync();
  }

  dispose() {
    this.dead = true;
    this.feed?.dispose();
    clearInterval(this.pollTimer);
    if (!this.feed) clock.live();
    update({ enabled: false, simulated: false });
    clearInterval(this.timer);
    for (const side of sides) this.release(side);
    this.engine.free();
  }
}
