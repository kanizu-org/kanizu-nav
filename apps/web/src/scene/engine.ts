import * as THREE from 'three';
import type { ConnectorNode, FloorNode, SceneContent } from './content.ts';
import { PAPER, SCENE } from './palette.ts';
import { RouteRibbon, type RibbonPoint } from './routeRibbon.ts';

/**
 * One continuous viewport for both 2D and 3D.
 *
 * There is no "2D map" and "3D viewer": a single perspective camera looks at
 * the same scene. "2D" is that camera straight overhead with a very long lens
 * (≈ orthographic); "3D" tilts it and widens the lens while the distance is
 * recomputed so the subject keeps its size — a dolly-zoom. Because nothing is
 * swapped, selection, route, floor focus and markers stay live through the
 * transition.
 */

export type ViewMode = '2d' | '3d';

/** A route vertex; `la`/`lb` are the levels joined by the hop that ends at it. */
export type RoutePt = RibbonPoint & { la?: string; lb?: string };

export interface PickResult {
  unitId?: string;
  levelId?: string;
  /** ENU position of the hit. */
  x: number;
  y: number;
}

export interface EngineCallbacks {
  onPick(hit: PickResult | null): void;
  /** The user grabbed the map (cancels follow modes). */
  onUserMove?(): void;
  /** Heading changed enough to matter for the compass. */
  onBearing?(azimuthRad: number): void;
}

interface Rig {
  x: number; // east
  n: number; // north
  zM: number; // focus elevation in real metres (pre-explode)
  span: number; // metres visible across the viewport height
  az: number;
  tilt: number;
  fov: number; // degrees
}

export interface FrameOpts {
  minSpan?: number;
  margin?: number;
  /** Keep the camera looking at the active floor instead of the middle of the framed points. */
  followLevel?: boolean;
}

const VIEW = {
  '2d': { tilt: 0, fov: 9 },
  '3d': { tilt: 0.94, fov: 34 },
} as const;
const MAX_TILT = 1.25;
const MIN_SPAN = 14;
const GLIDE = 5.2; // 1/s — exponential approach used for every programmatic camera move
const FADE = 9;

interface Fader {
  cur: number;
  goal: number;
}

export class StationEngine {
  readonly canvas: HTMLCanvasElement;
  private renderer: THREE.WebGLRenderer;
  private scene = new THREE.Scene();
  private camera = new THREE.PerspectiveCamera(30, 1, 1, 2000);
  private sun: THREE.DirectionalLight;
  private catcher: THREE.Mesh;
  private ribbon = new RouteRibbon();
  private raycaster = new THREE.Raycaster();

  private content: SceneContent | null = null;
  private floorFade = new Map<FloorNode, Fader>();
  private connFade = new Map<ConnectorNode, Fader>();
  private levelZ = new Map<string, number>();

  private mode: ViewMode = '2d';
  private activeLevel: string | null = null;
  /** When non-null in 3D, restricts visible floors to this explicit set (e.g. full-route overview). */
  private visibleFloors: Set<string> | null = null;
  private explode: Fader = { cur: 1, goal: 1 };
  private cur: Rig = { x: 0, n: 0, zM: 0, span: 120, az: 0, tilt: 0, fov: 9 };
  private goal: Rig = { ...this.cur };
  private pad = { cur: 0, goal: 0 };
  private padX = { cur: 0, goal: 0 };
  private padTop = 0;
  private padBottom = 0;
  private padLeft = 0;
  private padRight = 0;
  /** The last `frame3` request, re-applied when the chrome around the map changes size. */
  private framed: { points: { x: number; y: number; z: number }[]; opts: FrameOpts } | null = null;
  private maxSpan = 400;

  private width = 1;
  private height = 1;
  private raf = 0;
  private last = 0;
  private clock = 0;
  private dirty = true;
  private shadowDirty = true;
  private skipFrame = false;
  private reducedMotion = false;
  private routePoints: RoutePt[] | null = null;
  private blocked = new Set<string>();

  private viewListeners = new Set<() => void>();
  private cb: EngineCallbacks;
  private resizeObserver: ResizeObserver;

  // gesture state
  private pointers = new Map<number, { x: number; y: number }>();
  private gesture: {
    startX: number;
    startY: number;
    startT: number;
    moved: boolean;
    orbit: boolean;
    pinch?: { dist: number; angle: number; cx: number; cy: number; rotating: boolean; tilting: boolean | null; accAngle: number; accDist: number; accY: number };
  } | null = null;
  private inertia = { vx: 0, vn: 0, active: false };
  private panSamples: { t: number; x: number; n: number }[] = [];

  constructor(container: HTMLElement, cb: EngineCallbacks) {
    this.cb = cb;
    this.renderer = new THREE.WebGLRenderer({ antialias: true, alpha: false, powerPreference: 'high-performance' });
    this.renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
    this.renderer.shadowMap.enabled = true;
    this.renderer.shadowMap.type = THREE.PCFShadowMap;
    this.renderer.shadowMap.autoUpdate = false;
    this.renderer.toneMapping = THREE.NoToneMapping;
    this.canvas = this.renderer.domElement;
    this.canvas.style.cssText = 'display:block;width:100%;height:100%;touch-action:none;outline:none;';
    this.canvas.setAttribute('role', 'application');
    container.appendChild(this.canvas);

    this.scene.background = new THREE.Color(PAPER);

    // Sunlit maquette rig. The sun leads and the sky only fills, so every wall, tenant block
    // and stair throws a crisp shadow onto its slab; together they add up to 1.0 on a
    // horizontal surface, which keeps the ivory and rose-beige at their authored values.
    this.scene.add(new THREE.HemisphereLight(0xffffff, 0xe9e2d6, SKY_FILL));
    this.sun = new THREE.DirectionalLight(0xfff3df, SUN);
    this.sun.position.copy(SUN_OFFSET);
    this.sun.castShadow = true;
    const coarse = window.matchMedia('(pointer: coarse)').matches;
    this.sun.shadow.mapSize.set(coarse ? 2048 : 4096, coarse ? 2048 : 4096);
    const sc = this.sun.shadow.camera;
    sc.left = -105;
    sc.right = 105;
    sc.top = 105;
    sc.bottom = -105;
    sc.near = 50;
    sc.far = 700;
    this.sun.shadow.bias = -0.0004;
    this.sun.shadow.normalBias = 0.35;
    this.sun.shadow.radius = 1.5;
    this.sun.shadow.intensity = 0.82;
    this.sun.target.position.set(0, 0, -14);
    this.scene.add(this.sun, this.sun.target);

    // The alabaster studio ground only ever shows the model's contact shadow.
    this.catcher = new THREE.Mesh(new THREE.PlaneGeometry(900, 900), new THREE.ShadowMaterial({ opacity: 0.24 }));
    this.catcher.rotation.x = -Math.PI / 2;
    this.catcher.receiveShadow = true;
    this.scene.add(this.catcher);

    this.scene.add(this.ribbon.group);

    this.resizeObserver = new ResizeObserver(() => this.resize());
    this.resizeObserver.observe(container);
    this.resize();

    const c = this.canvas;
    c.addEventListener('pointerdown', this.onPointerDown);
    c.addEventListener('pointermove', this.onPointerMove);
    c.addEventListener('pointerup', this.onPointerUp);
    c.addEventListener('pointercancel', this.onPointerUp);
    c.addEventListener('wheel', this.onWheel, { passive: false });
    c.addEventListener('contextmenu', (e) => e.preventDefault());

    this.last = performance.now();
    this.raf = requestAnimationFrame(this.frame);
  }

  /* ───────────────────────────── public API ───────────────────────────── */

  setReducedMotion(v: boolean) {
    this.reducedMotion = v;
    this.dirty = true;
  }

  setContent(content: SceneContent, floors: { levelId: string; zM: number }[], activeLevel: string) {
    if (this.content) {
      this.scene.remove(this.content.root);
      this.content.dispose();
    }
    this.content = content;
    this.visibleFloors = null;
    this.floorFade.clear();
    this.connFade.clear();
    this.levelZ.clear();
    floors.forEach((f) => this.levelZ.set(f.levelId, f.zM));
    content.floors.forEach((f) => this.floorFade.set(f, { cur: 0, goal: 0 }));
    content.connectors.forEach((c) => this.connFade.set(c, { cur: 0, goal: 0 }));
    this.scene.add(content.root);
    this.activeLevel = activeLevel;

    const [x0, n0, x1, n1] = content.bounds;
    const cx = (x0 + x1) / 2;
    const cn = (n0 + n1) / 2;
    const r = Math.hypot(x1 - x0, n1 - n0) / 2 + 30;
    const sunScale = Math.max(1, r / 200);
    const sunX = SUN_OFFSET.x * sunScale;
    const sunY = SUN_OFFSET.y * sunScale;
    const sunZ = SUN_OFFSET.z * sunScale;
    const sunDist = Math.hypot(sunX, sunY, sunZ);
    const sc = this.sun.shadow.camera;
    sc.left = sc.bottom = -r;
    sc.right = sc.top = r;
    sc.near = Math.max(10, Math.min(50, sunDist - r * 1.5));
    sc.far = Math.max(700, sunDist + r * 2);
    sc.updateProjectionMatrix();
    this.sun.target.position.set(cx, 0, -cn);
    this.sun.position.set(cx + sunX, sunY, -cn + sunZ);
    this.catcher.position.x = cx;
    this.catcher.position.z = -cn;
    const catcherScale = Math.max(1, (r * 2.5) / 900);
    this.catcher.scale.set(catcherScale, catcherScale, 1);
    this.maxSpan = Math.max(400, Math.max(x1 - x0, n1 - n0) * 2.4);

    this.applyVisibilityGoals();
    // Start already faded-in on the active level rather than popping.
    this.floorFade.forEach((f) => (f.cur = f.goal > 0.5 ? 0.001 : f.goal));
    this.updateConnectorStatus();
    this.layout(true);
    this.dirty = this.shadowDirty = true;
  }

  getBounds() {
    return this.content?.bounds ?? ([-50, -50, 50, 50] as [number, number, number, number]);
  }

  setMode(mode: ViewMode) {
    if (this.mode === mode) return;
    this.mode = mode;
    this.goal.tilt = VIEW[mode].tilt;
    this.goal.fov = VIEW[mode].fov;
    // 3D gets a three-quarter view; 2D returns to north-up, the way plans are read.
    this.goal.az = mode === '3d' ? (Math.abs(this.cur.az) < 0.08 ? -0.52 : this.cur.az) : 0;
    this.applyVisibilityGoals();
    this.rebuildRibbon();
    // A subject that was framed stays framed from the new angle.
    if (this.framed) this.frame3(this.framed.points, this.framed.opts);
    if (this.reducedMotion) this.snap();
    this.dirty = true;
  }

  getMode() {
    return this.mode;
  }

  setActiveLevel(levelId: string) {
    if (this.activeLevel === levelId) return;
    this.activeLevel = levelId;
    const z = this.levelZ.get(levelId);
    if (z != null) this.goal.zM = z;
    if (this.framed?.opts.followLevel) this.frame3(this.framed.points, this.framed.opts);
    this.applyVisibilityGoals();
    this.rebuildRibbon();
    if (this.reducedMotion) this.cur.zM = this.goal.zM;
    this.dirty = true;
  }

  /**
   * Show an explicit set of floors in 3D (e.g. every floor a route traverses during full-route
   * overview), or pass `null` to return to the standard active-floor cutaway.
   */
  setVisibleFloors(levelIds: Iterable<string> | null) {
    const next = levelIds ? new Set(levelIds) : null;
    const same =
      (next === null && this.visibleFloors === null) ||
      (next !== null &&
        this.visibleFloors !== null &&
        next.size === this.visibleFloors.size &&
        [...next].every((id) => this.visibleFloors!.has(id)));
    if (same) return;
    this.visibleFloors = next && next.size > 0 ? next : null;
    this.applyVisibilityGoals();
    this.rebuildRibbon();
    this.dirty = true;
  }

  setExplode(k: number) {
    this.explode.goal = k;
    if (this.reducedMotion) this.explode.cur = k;
    if (this.framed) this.frame3(this.framed.points, this.framed.opts);
    this.dirty = true;
  }

  setSelectedUnit(unitId: string | null) {
    this.content?.setSelectedUnit(unitId);
    this.dirty = true;
  }

  setBlocked(ids: Iterable<string>) {
    this.blocked = new Set(ids);
    this.updateConnectorStatus();
    this.dirty = true;
  }

  setRoute(points: RoutePt[] | null, color?: { main: number; done: number }) {
    this.routePoints = points;
    if (color) this.ribbon.setColor(color.main, color.done);
    this.rebuildRibbon();
    this.dirty = true;
  }

  setRouteProgress(metres: number) {
    this.ribbon.setProgress(metres);
    this.dirty = true;
  }

  /** Pixels of the viewport covered by chrome; the camera keeps its subject clear of them. */
  setPadding(top: number, bottom: number, left = 0, right = 0) {
    if (top === this.padTop && bottom === this.padBottom && left === this.padLeft && right === this.padRight) return;
    this.padTop = top;
    this.padBottom = bottom;
    this.padLeft = left;
    this.padRight = right;
    this.pad.goal = (bottom - top) / 2;
    this.padX.goal = (right - left) / 2;
    if (this.reducedMotion) {
      this.pad.cur = this.pad.goal;
      this.padX.cur = this.padX.goal;
    }
    if (this.framed) this.frame3(this.framed.points, this.framed.opts);
    this.dirty = true;
  }

  flyTo(t: { x?: number; y?: number; zM?: number; span?: number; az?: number; tilt?: number }) {
    this.framed = null;
    this.inertia.active = false;
    if (t.x != null) this.goal.x = t.x;
    if (t.y != null) this.goal.n = t.y;
    if (t.zM != null) this.goal.zM = t.zM;
    if (t.span != null) this.goal.span = this.clampSpan(t.span);
    if (t.az != null) this.goal.az = t.az;
    if (t.tilt != null) this.goal.tilt = t.tilt;
    if (this.reducedMotion) this.snap();
    this.dirty = true;
  }

  /** Frame a set of ENU points (any floors) inside the unobstructed part of the viewport. */
  frame3(points: { x: number; y: number; z: number }[], opts: FrameOpts = {}) {
    if (!points.length) return;
    const k = this.explode.goal;
    const az = this.goal.az;
    const tilt = this.goal.tilt;
    const cosA = Math.cos(az);
    const sinA = Math.sin(az);
    let uMin = Infinity;
    let uMax = -Infinity;
    let vMin = Infinity;
    let vMax = -Infinity;
    let xMin = Infinity;
    let xMax = -Infinity;
    let nMin = Infinity;
    let nMax = -Infinity;
    let zMin = Infinity;
    let zMax = -Infinity;
    for (const p of points) {
      const u = cosA * p.x + sinA * p.y;
      const f = -sinA * p.x + cosA * p.y;
      const v = f * Math.cos(tilt) + p.z * k * Math.sin(tilt);
      if (u < uMin) uMin = u;
      if (u > uMax) uMax = u;
      if (v < vMin) vMin = v;
      if (v > vMax) vMax = v;
      if (p.x < xMin) xMin = p.x;
      if (p.x > xMax) xMax = p.x;
      if (p.y < nMin) nMin = p.y;
      if (p.y > nMax) nMax = p.y;
      if (p.z < zMin) zMin = p.z;
      if (p.z > zMax) zMax = p.z;
    }
    // centre of the 3D bounding box
    let cx = (xMin + xMax) / 2;
    let cn = (nMin + nMax) / 2;
    let cz = (zMin + zMax) / 2;
    const levelZ = opts.followLevel && this.activeLevel ? this.levelZ.get(this.activeLevel) : undefined;
    if (levelZ != null) {
      // Look at the active floor, from the spot that still puts the subject mid-screen.
      const u = (uMin + uMax) / 2;
      const f = ((vMin + vMax) / 2 - levelZ * k * Math.sin(tilt)) / Math.cos(tilt);
      cx = cosA * u - sinA * f;
      cn = sinA * u + cosA * f;
      cz = levelZ;
    }
    const margin = opts.margin ?? 56;
    const freeH = Math.max(120, this.height - this.padTop - this.padBottom - margin * 2);
    const freeW = Math.max(120, this.width - this.padLeft - this.padRight - margin * 1.5);
    const spanV = ((vMax - vMin) / freeH) * this.height;
    const spanH = ((uMax - uMin) / freeW) * this.height;
    this.flyTo({ x: cx, y: cn, zM: cz, span: Math.max(spanV, spanH, opts.minSpan ?? 34) });
    this.framed = { points, opts };
  }

  /** Frame a full route cleanly inside the unobstructed viewport above the sheet. */
  fitRoute(points: { x: number; y: number; z: number }[], opts: FrameOpts = {}) {
    if (!points.length) return;
    if (this.mode === '3d' && Math.abs(this.goal.az) < 0.08) {
      this.goal.az = -0.52;
    }
    this.frame3(points, { minSpan: 56, margin: 48, ...opts });
  }

  resetNorth() {
    this.goal.az = this.mode === '3d' ? -0.52 : 0;
    // unwind the long way round never
    this.cur.az = wrapAngle(this.cur.az);
    if (this.reducedMotion) this.snap();
    this.dirty = true;
  }

  zoomBy(factor: number) {
    this.goal.span = this.clampSpan(this.goal.span * factor);
    if (this.reducedMotion) this.snap();
    this.dirty = true;
  }

  getSpan() {
    return this.cur.span;
  }

  getExplode() {
    return this.explode.cur;
  }

  getFloorAnchor(levelId: string): [number, number] | null {
    return this.content?.floors.find((f) => f.levelId === levelId)?.labelAnchor ?? null;
  }

  /** Whether a floor is currently visible (its visibility goal is opaque). */
  isLevelVisible(levelId: string): boolean {
    if (!this.content) return false;
    const floor = this.content.floors.find((f) => f.levelId === levelId);
    return floor ? (this.floorFade.get(floor)?.goal ?? 0) > 0.5 : false;
  }

  getAzimuth() {
    return this.cur.az;
  }

  /** Called after every frame in which the projection changed. */
  onView(fn: () => void) {
    this.viewListeners.add(fn);
    return () => {
      this.viewListeners.delete(fn);
    };
  }

  /** ENU point (z in real metres) → CSS pixel in the canvas. */
  project(x: number, n: number, zM: number, lift = 0, out = { x: 0, y: 0, visible: true }) {
    v3.set(x, zM * this.explode.cur + lift, -n).project(this.camera);
    out.x = (v3.x * 0.5 + 0.5) * this.width;
    out.y = (-v3.y * 0.5 + 0.5) * this.height;
    out.visible = v3.z > -1 && v3.z < 1;
    return out;
  }

  /**
   * True when an opaque floor above stands between the camera and this point —
   * a marker there would otherwise float on top of the slab that hides its place.
   */
  occluded(x: number, n: number, zM: number): boolean {
    if (this.mode !== '3d' || !this.content) return false;
    const k = this.explode.cur;
    const py = zM * k + 1;
    const cam = this.camera.position;
    if (cam.y <= py) return false;
    for (const f of this.content.floors) {
      if (!f.covers || f.zM <= zM + 0.01) continue;
      if ((this.floorFade.get(f)?.goal ?? 0) < 0.5) continue;
      const t = (f.zM * k - py) / (cam.y - py);
      if (t <= 0 || t >= 1) continue;
      if (f.covers(x + (cam.x - x) * t, n + (-cam.z - n) * t)) return true;
    }
    return false;
  }

  /** Metres per CSS pixel at the focus point. */
  metresPerPixel() {
    return this.cur.span / this.height;
  }

  dispose() {
    cancelAnimationFrame(this.raf);
    this.resizeObserver.disconnect();
    this.ribbon.clear();
    this.content?.dispose();
    this.renderer.dispose();
    this.canvas.remove();
  }

  /* ───────────────────────────── visibility ───────────────────────────── */

  private applyVisibilityGoals() {
    if (!this.content || !this.activeLevel) return;
    const activeZ = this.levelZ.get(this.activeLevel) ?? 0;
    const explicit = this.mode === '3d' && this.visibleFloors && this.visibleFloors.size > 0 ? this.visibleFloors : null;
    let explicitMinZ = Infinity;
    let explicitMaxZ = -Infinity;
    if (explicit) {
      for (const f of this.content.floors) {
        if (explicit.has(f.levelId) && f.zM <= activeZ + 0.01) {
          explicitMinZ = Math.min(explicitMinZ, f.zM);
          explicitMaxZ = Math.max(explicitMaxZ, f.zM);
        }
      }
      if (explicitMaxZ !== -Infinity) {
        explicitMaxZ = Math.min(explicitMaxZ, activeZ);
      }
    }
    for (const f of this.content.floors) {
      const fade = this.floorFade.get(f)!;
      const above = f.zM > activeZ + 0.01;
      // A floor is either there or not — never a haze. In plan view only the active floor
      // shows. In 3D either an explicit route-overview set is shown (cleanly cut at activeZ),
      // or the building cuts cleanly at the active floor: it and every floor below stay solid
      // while anything strictly above it is removed regardless of spread factor.
      if (this.mode === '2d') fade.goal = f.levelId === this.activeLevel ? 1 : 0;
      else if (explicit) fade.goal = explicit.has(f.levelId) && !above ? 1 : 0;
      else fade.goal = above ? 0 : 1;
    }
    for (const c of this.content.connectors) {
      const fade = this.connFade.get(c)!;
      const rawLo = c.loLevelId ? this.levelZ.get(c.loLevelId) : undefined;
      const rawHi = c.hiLevelId ? this.levelZ.get(c.hiLevelId) : undefined;
      const knownLo = rawLo != null && rawHi != null ? Math.min(rawLo, rawHi) : rawLo;
      const knownHi = rawLo != null && rawHi != null ? Math.max(rawLo, rawHi) : rawHi;
      const lo = knownLo ?? -Infinity;
      const hi = knownHi ?? Infinity;
      const touches = lo <= activeZ + 0.01 && hi >= activeZ - 0.01;
      if (this.mode === '2d') {
        // In 2D plan view, split elevators render only their active-floor stop module so
        // upper inter-floor shaft segments never hide the active floor's door or status cap.
        fade.goal = c.kind === 'elevator' && c.part === 'shaft' ? 0 : touches ? 1 : 0;
      } else if (explicit && explicitMinZ <= explicitMaxZ) {
        // Full-route 3D overview: keep connectors that connect or sit within the visible floor span.
        const withinSpan = lo <= explicitMaxZ + 0.01 && hi >= explicitMinZ - 0.01;
        const aboveTop = knownHi != null && knownHi > explicitMaxZ + 0.01 && !(c.kind === 'elevator' && !c.part && knownLo != null && knownLo < explicitMaxZ - 0.01);
        const belowBottom = knownLo != null && knownLo < explicitMinZ - 0.01 && knownHi != null && knownHi < explicitMinZ - 0.01;
        fade.goal = withinSpan && !aboveTop && !belowBottom ? 1 : 0;
      } else {
        // Split elevator stops/segments cut cleanly at activeZ; monolithic imported GLB
        // elevators spanning across activeZ (lo < activeZ < hi) stay visible so mid-floor
        // shafts never vanish on intermediate floors.
        const spansActive =
          c.kind === 'elevator' &&
          !c.part &&
          knownLo != null &&
          knownHi != null &&
          knownLo < activeZ - 0.01 &&
          knownHi > activeZ + 0.01;
        const above = knownHi != null ? knownHi > activeZ + 0.01 : lo > activeZ + 0.01;
        fade.goal = spansActive || !above ? 1 : 0;
      }
    }
    this.updateElevatorCaps();
    this.shadowDirty = true;
  }

  /** Keep each split elevator's cap visible only on its highest visible stop. */
  private updateElevatorCaps() {
    if (!this.content) return;
    const highest = new Map<string, { conn: ConnectorNode; z: number }>();
    for (const c of this.content.connectors) {
      if (!c.capGroup || !c.id) continue;
      if ((this.connFade.get(c)?.goal ?? 0) <= 0.5) continue;
      const z = c.hiLevelId ? (this.levelZ.get(c.hiLevelId) ?? -Infinity) : -Infinity;
      const prev = highest.get(c.id);
      if (!prev || z > prev.z) highest.set(c.id, { conn: c, z });
    }
    for (const c of this.content.connectors) {
      if (!c.capGroup) continue;
      c.capGroup.visible = c.id != null ? highest.get(c.id)?.conn === c : (this.connFade.get(c)?.goal ?? 0) > 0.5;
    }
  }

  private updateConnectorStatus() {
    this.content?.connectors.forEach((c) => {
      if (c.statusMaterial) c.statusMaterial.color.setHex(c.id && this.blocked.has(c.id) ? SCENE.shaftCapBlocked : SCENE.shaftCap);
    });
  }

  private applyFade(materials: THREE.Material[], group: THREE.Object3D, o: number) {
    group.visible = o > 0.01;
    for (const m of materials) {
      const base = (m.userData.baseOpacity as number | undefined) ?? 1;
      m.opacity = base * o;
      m.transparent = base * o < 0.995;
      m.depthWrite = o > 0.5;
    }
    const cast = o > 0.6;
    group.traverse((obj) => {
      if ((obj as THREE.Mesh).isMesh && obj.userData.noShadow !== true) obj.castShadow = cast;
    });
  }

  /** Place floors for the current explode factor. */
  private layout(force = false) {
    const c = this.content;
    if (!c) return;
    const k = this.explode.cur;
    for (const f of c.floors) f.group.position.y = f.local ? f.zM * k : f.zM * (k - 1);
    c.circulation.scale.y = k;
    if (force || this.routePoints) this.rebuildRibbon();
    this.shadowDirty = true;
  }

  private rebuildRibbon() {
    const k = this.explode.cur;
    const pts = this.routePoints;
    if (!pts) return this.ribbon.setPaths([]);
    const lift = (p: RoutePt): RibbonPoint => ({ x: p.x, y: p.y, z: p.z * k + 0.6, d: p.d });
    if (!this.activeLevel) return this.ribbon.setPaths([pts.map(lift)]);

    if (this.mode === '3d') {
      let maxVisibleZ = this.levelZ.get(this.activeLevel) ?? Infinity;
      if (this.content) {
        let highest = -Infinity;
        for (const f of this.content.floors) {
          if ((this.floorFade.get(f)?.goal ?? 0) > 0.5) highest = Math.max(highest, f.zM);
        }
        if (highest !== -Infinity) maxVisibleZ = highest;
      }
      // Keep the 3D ribbon up to the cutaway plane: full multi-floor path when viewing
      // the route's top floor, cleanly sliced with no floating flights when inspecting below.
      const runs: RibbonPoint[][] = [];
      let run: RibbonPoint[] | null = null;
      for (let i = 1; i < pts.length; i++) {
        const prev = pts[i - 1];
        const p = pts[i];
        const laZ = p.la != null ? this.levelZ.get(p.la) : undefined;
        const lbZ = p.lb != null ? this.levelZ.get(p.lb) : undefined;
        const hopGoesAbove = (laZ != null && laZ > maxVisibleZ + 0.01) || (lbZ != null && lbZ > maxVisibleZ + 0.01);
        let on: boolean;
        if (!hopGoesAbove) {
          on = prev.z <= maxVisibleZ + 0.01 && p.z <= maxVisibleZ + 0.01;
        } else {
          const lowerZ = Math.min(laZ ?? Infinity, lbZ ?? Infinity);
          on = lowerZ <= maxVisibleZ + 0.01 && Math.abs(prev.z - lowerZ) <= 0.05 && Math.abs(p.z - lowerZ) <= 0.05;
        }
        if (on) {
          if (!run) runs.push((run = [lift(prev)]));
          run.push(lift(p));
        } else {
          run = null;
        }
      }
      return this.ribbon.setPaths(runs);
    }

    // A plan shows one floor: keep only the stretches that touch it (including the
    // foot of any stair, escalator or lift that leaves it).
    const runs: RibbonPoint[][] = [];
    let run: RibbonPoint[] | null = null;
    for (let i = 1; i < pts.length; i++) {
      const p = pts[i];
      const on = p.la == null || p.la === this.activeLevel || p.lb === this.activeLevel;
      if (on) {
        if (!run) runs.push((run = [lift(pts[i - 1])]));
        run.push(lift(p));
      } else run = null;
    }
    this.ribbon.setPaths(runs);
  }

  /* ───────────────────────────── frame loop ───────────────────────────── */

  private frame = (now: number) => {
    this.raf = requestAnimationFrame(this.frame);
    const dt = Math.min(0.05, (now - this.last) / 1000);
    this.last = now;
    this.clock += dt;
    if (!this.content) return;

    let viewChanged = this.stepRig(dt);
    let sceneChanged = false;

    // explode
    if (Math.abs(this.explode.goal - this.explode.cur) > 0.0008) {
      this.explode.cur += (this.explode.goal - this.explode.cur) * (1 - Math.exp(-dt * 12));
      if (Math.abs(this.explode.goal - this.explode.cur) <= 0.0008) this.explode.cur = this.explode.goal;
      this.layout();
      viewChanged = sceneChanged = true;
    }

    // fades
    const a = 1 - Math.exp(-dt * FADE);
    const step = (f: Fader) => {
      if (f.cur === f.goal) return false;
      f.cur = this.reducedMotion ? f.goal : f.cur + (f.goal - f.cur) * a;
      if (Math.abs(f.goal - f.cur) < 0.004) f.cur = f.goal;
      return true;
    };
    let lowest = Infinity;
    this.floorFade.forEach((fade, floor) => {
      const changed = step(fade);
      if (changed || this.dirty) this.applyFade(floor.fadeMaterials, floor.group, fade.cur);
      if (changed) sceneChanged = true;
      if (fade.goal > 0.5) lowest = Math.min(lowest, floor.group.position.y);
    });
    this.connFade.forEach((fade, conn) => {
      if (step(fade) || this.dirty) {
        this.applyFade(conn.fadeMaterials, conn.group, fade.cur);
        sceneChanged = true;
      }
    });
    if (sceneChanged) this.shadowDirty = true;

    // contact-shadow sheet sits just under the lowest floor that is on show
    if (lowest !== Infinity) {
      const y = lowest - 1.75;
      if (Math.abs(this.catcher.position.y - y) > 0.01) {
        this.catcher.position.y += (y - this.catcher.position.y) * (this.reducedMotion ? 1 : a);
        sceneChanged = true;
        this.shadowDirty = true;
      }
    }

    const flowing = this.ribbon.visible && !this.reducedMotion;
    this.ribbon.tick(this.clock, flowing);

    if (!(viewChanged || sceneChanged || this.dirty)) {
      if (!flowing) return;
      // Nothing but the chevrons is moving: 30 fps is plenty and halves the GPU work.
      this.skipFrame = !this.skipFrame;
      if (this.skipFrame) return;
    }

    if (viewChanged || this.dirty) this.updateCamera();
    if (this.shadowDirty) {
      this.renderer.shadowMap.needsUpdate = true;
      this.shadowDirty = false;
    }
    this.renderer.render(this.scene, this.camera);
    if (viewChanged || this.dirty) this.viewListeners.forEach((fn) => fn());
    this.dirty = false;
  };

  private stepRig(dt: number): boolean {
    const c = this.cur;
    const g = this.goal;
    let changed = false;

    if (this.inertia.active) {
      const decay = Math.exp(-dt * 4.2);
      g.x += this.inertia.vx * dt;
      g.n += this.inertia.vn * dt;
      c.x = g.x;
      c.n = g.n;
      this.inertia.vx *= decay;
      this.inertia.vn *= decay;
      this.clampTarget();
      if (Math.hypot(this.inertia.vx, this.inertia.vn) < 0.4) this.inertia.active = false;
      changed = true;
    }

    const a = 1 - Math.exp(-dt * GLIDE);
    const lerp = (key: keyof Rig, eps: number) => {
      const d = g[key] - c[key];
      if (d === 0) return;
      if (Math.abs(d) < eps) c[key] = g[key];
      else c[key] += d * a;
      changed = true;
    };
    lerp('x', 0.01);
    lerp('n', 0.01);
    lerp('zM', 0.005);
    lerp('span', 0.02);
    lerp('tilt', 0.0005);
    lerp('fov', 0.01);
    // shortest way round
    const dAz = wrapAngle(g.az - c.az);
    if (dAz !== 0) {
      if (Math.abs(dAz) < 0.0005) c.az = g.az;
      else c.az += dAz * a;
      changed = true;
      this.cb.onBearing?.(c.az);
    }
    for (const pad of [this.pad, this.padX]) {
      const dPad = pad.goal - pad.cur;
      if (dPad === 0) continue;
      if (Math.abs(dPad) < 0.3) pad.cur = pad.goal;
      else pad.cur += dPad * a;
      changed = true;
    }
    return changed;
  }

  private snap() {
    Object.assign(this.cur, this.goal);
    this.pad.cur = this.pad.goal;
    this.padX.cur = this.padX.goal;
    this.dirty = true;
    this.cb.onBearing?.(this.cur.az);
  }

  private updateCamera() {
    const c = this.cur;
    const cam = this.camera;
    const d = c.span / 2 / Math.tan(THREE.MathUtils.degToRad(c.fov / 2));
    const ty = c.zM * this.explode.cur;
    const sinT = Math.sin(c.tilt);
    cam.position.set(c.x + d * sinT * Math.sin(c.az), ty + d * Math.cos(c.tilt), -c.n + d * sinT * Math.cos(c.az));
    cam.up.set(-Math.sin(c.az), 0, -Math.cos(c.az));
    cam.lookAt(c.x, ty, -c.n);
    cam.fov = c.fov;
    cam.near = Math.max(1, d - Math.max(260, c.span * 1.4));
    cam.far = d + Math.max(320, c.span * 1.5, this.maxSpan * 0.5);
    cam.aspect = this.width / this.height;
    // Shift the principal point so the focus sits in the part of the map the sheet leaves free.
    cam.setViewOffset(this.width, this.height, this.padX.cur, this.pad.cur, this.width, this.height);
    cam.updateProjectionMatrix();
    cam.updateMatrixWorld();
  }

  private resize() {
    const el = this.canvas.parentElement;
    if (!el) return;
    this.width = Math.max(1, el.clientWidth);
    this.height = Math.max(1, el.clientHeight);
    this.renderer.setSize(this.width, this.height, false);
    this.dirty = true;
  }

  private clampSpan(span: number) {
    return Math.min(this.maxSpan, Math.max(MIN_SPAN, span));
  }

  private clampTarget() {
    const [x0, n0, x1, n1] = this.getBounds();
    const m = Math.max(20, Math.max(x1 - x0, n1 - n0) * 0.1);
    this.goal.x = Math.min(x1 + m, Math.max(x0 - m, this.goal.x));
    this.goal.n = Math.min(n1 + m, Math.max(n0 - m, this.goal.n));
  }

  /* ─────────────────────────────── gestures ───────────────────────────── */

  /** Screen-space delta (px) → ground-plane delta (m), honouring bearing and tilt. */
  private panBy(dx: number, dy: number, both = true) {
    const mpp = this.cur.span / this.height;
    const az = this.cur.az;
    const fwd = (dy * mpp) / Math.max(0.35, Math.cos(this.cur.tilt));
    const right = -dx * mpp;
    const ex = right * Math.cos(az) + fwd * -Math.sin(az);
    const en = right * Math.sin(az) + fwd * Math.cos(az);
    this.goal.x += ex;
    this.goal.n += en;
    this.clampTarget();
    if (both) {
      this.cur.x = this.goal.x;
      this.cur.n = this.goal.n;
    }
    this.dirty = true;
  }

  private local(e: { clientX: number; clientY: number }) {
    const r = this.canvas.getBoundingClientRect();
    return { x: e.clientX - r.left, y: e.clientY - r.top };
  }

  private onPointerDown = (e: PointerEvent) => {
    this.framed = null;
    if (e.pointerType === 'mouse' && e.button !== 0 && e.button !== 2) return;
    this.canvas.setPointerCapture(e.pointerId);
    const p = this.local(e);
    this.pointers.set(e.pointerId, p);
    this.inertia.active = false;
    // Grabbing the map interrupts any glide exactly where it is.
    this.goal.x = this.cur.x;
    this.goal.n = this.cur.n;
    this.goal.span = this.cur.span;
    if (this.pointers.size === 1) {
      this.gesture = { startX: p.x, startY: p.y, startT: performance.now(), moved: false, orbit: e.button === 2 || e.shiftKey || e.altKey };
      this.panSamples.length = 0;
    } else if (this.pointers.size === 2 && this.gesture) {
      const [a, b] = [...this.pointers.values()];
      this.gesture.moved = true;
      this.gesture.pinch = {
        dist: Math.hypot(b.x - a.x, b.y - a.y),
        angle: Math.atan2(b.y - a.y, b.x - a.x),
        cx: (a.x + b.x) / 2,
        cy: (a.y + b.y) / 2,
        rotating: false,
        tilting: null,
        accAngle: 0,
        accDist: 0,
        accY: 0,
      };
    }
  };

  private onPointerMove = (e: PointerEvent) => {
    const prev = this.pointers.get(e.pointerId);
    const g = this.gesture;
    if (!prev || !g) return;
    const p = this.local(e);
    this.pointers.set(e.pointerId, p);

    if (this.pointers.size === 1) {
      const dx = p.x - prev.x;
      const dy = p.y - prev.y;
      if (!g.moved && Math.hypot(p.x - g.startX, p.y - g.startY) > 6) {
        g.moved = true;
        this.cb.onUserMove?.();
      }
      if (!g.moved) return;
      if (g.orbit) {
        this.goal.az = this.cur.az = this.cur.az + dx * 0.006;
        if (this.mode === '3d') this.goal.tilt = this.cur.tilt = Math.min(MAX_TILT, Math.max(0.12, this.cur.tilt - dy * 0.005));
        this.cb.onBearing?.(this.cur.az);
        this.dirty = true;
        return;
      }
      this.panBy(dx, dy);
      const now = performance.now();
      this.panSamples.push({ t: now, x: this.cur.x, n: this.cur.n });
      while (this.panSamples.length > 2 && now - this.panSamples[0].t > 100) this.panSamples.shift();
      return;
    }

    if (this.pointers.size === 2 && g.pinch) {
      const [a, b] = [...this.pointers.values()];
      const pin = g.pinch;
      const dist = Math.hypot(b.x - a.x, b.y - a.y);
      const angle = Math.atan2(b.y - a.y, b.x - a.x);
      const cx = (a.x + b.x) / 2;
      const cy = (a.y + b.y) / 2;
      const dAngle = wrapAngle(angle - pin.angle);
      pin.accAngle += dAngle;
      pin.accDist += dist - pin.dist;
      pin.accY += cy - pin.cy;

      // Decide once whether two fingers moving together mean "tilt" (3D only).
      if (pin.tilting === null && (Math.abs(pin.accY) > 14 || Math.abs(pin.accDist) > 14 || Math.abs(pin.accAngle) > 0.14)) {
        pin.tilting = this.mode === '3d' && Math.abs(pin.accY) > 14 && Math.abs(pin.accDist) < 12 && Math.abs(pin.accAngle) < 0.1;
        this.cb.onUserMove?.();
      }
      if (pin.tilting) {
        this.goal.tilt = this.cur.tilt = Math.min(MAX_TILT, Math.max(0.12, this.cur.tilt - (cy - pin.cy) * 0.006));
      } else {
        // zoom about the pinch centre
        if (dist > 0 && pin.dist > 0) this.zoomAbout(pin.dist / dist, cx, cy);
        // rotation waits for a deliberate twist so a plain pinch never spins the map
        if (!pin.rotating && Math.abs(pin.accAngle) > 0.16) pin.rotating = true;
        if (pin.rotating) {
          this.goal.az = this.cur.az = this.cur.az + dAngle;
          this.cb.onBearing?.(this.cur.az);
        }
        this.panBy(cx - pin.cx, cy - pin.cy);
      }
      pin.dist = dist;
      pin.angle = angle;
      pin.cx = cx;
      pin.cy = cy;
      this.dirty = true;
    }
  };

  private onPointerUp = (e: PointerEvent) => {
    const g = this.gesture;
    const had = this.pointers.delete(e.pointerId);
    if (!had || !g) return;
    if (this.pointers.size === 1) {
      // one finger lifted from a pinch: carry on as a pan without a jump
      g.pinch = undefined;
      return;
    }
    if (this.pointers.size > 0) return;
    this.gesture = null;

    if (!g.moved && e.type === 'pointerup' && performance.now() - g.startT < 450) {
      this.pick(g.startX, g.startY);
      return;
    }
    // momentum: the map leaves the finger at the speed it was moving
    const s = this.panSamples;
    if (!g.orbit && !this.reducedMotion && s.length >= 2) {
      const first = s[0];
      const last = s[s.length - 1];
      const dt = (last.t - first.t) / 1000;
      if (dt > 0.016 && performance.now() - last.t < 60) {
        this.inertia.vx = (last.x - first.x) / dt;
        this.inertia.vn = (last.n - first.n) / dt;
        this.inertia.active = Math.hypot(this.inertia.vx, this.inertia.vn) > 3;
      }
    }
  };

  private zoomAbout(factor: number, px: number, py: number) {
    const before = this.cur.span;
    const after = this.clampSpan(before * factor);
    if (after === before) return;
    // keep the ground point under the fingers fixed
    const ox = px - this.width / 2;
    const oy = py - (this.height / 2 - this.pad.cur);
    const k = 1 - after / before;
    this.cur.span = this.goal.span = after;
    this.panBy(-ox * k * (before / after), -oy * k * (before / after));
  }

  private onWheel = (e: WheelEvent) => {
    this.framed = null;
    e.preventDefault();
    const p = this.local(e);
    this.inertia.active = false;
    const factor = Math.exp(e.deltaY * (e.ctrlKey ? 0.01 : 0.0016));
    this.goal.x = this.cur.x;
    this.goal.n = this.cur.n;
    this.zoomAbout(factor, p.x, p.y);
    this.cb.onUserMove?.();
  };

  private pick(px: number, py: number) {
    if (!this.content) return;
    ndc.set((px / this.width) * 2 - 1, -(py / this.height) * 2 + 1);
    this.raycaster.setFromCamera(ndc, this.camera);
    const targets: THREE.Object3D[] = [];
    this.floorFade.forEach((fade, floor) => {
      if (fade.goal > 0.5) targets.push(...floor.pickables);
    });
    const hits = this.raycaster.intersectObjects(targets, true);
    for (const hit of hits) {
      let o: THREE.Object3D | null = hit.object;
      let unitId: string | undefined;
      let levelId: string | undefined;
      while (o) {
        unitId ??= (o.userData.unitId ?? o.userData.unit_id) as string | undefined;
        levelId ??= (o.userData.levelId ?? o.userData.level_id) as string | undefined;
        o = o.parent;
      }
      this.cb.onPick({ unitId, levelId, x: hit.point.x, y: -hit.point.z });
      return;
    }
    this.cb.onPick(null);
  }
}

const v3 = new THREE.Vector3();
const ndc = new THREE.Vector2();

/** Light balance: sky fill + sun × cos(elevation from zenith) ≈ π, i.e. 1.0 on level ground. */
const SKY_FILL = 1.45;
const SUN = 2.2;
const SUN_OFFSET = new THREE.Vector3(-170, 260, 150);

function wrapAngle(a: number) {
  while (a > Math.PI) a -= Math.PI * 2;
  while (a < -Math.PI) a += Math.PI * 2;
  return a;
}
