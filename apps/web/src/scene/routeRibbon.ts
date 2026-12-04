import * as THREE from 'three';
import { mergeGeometries } from 'three/addons/utils/BufferGeometryUtils.js';

/**
 * The route as a rounded tube that follows the path's real 3D polyline —
 * up stair flights, around U-turn landings, straight up lift shafts — with
 * chevrons that flow in the direction of travel.
 *
 * Three passes share one geometry:
 *   casing  white inverted hull, so the line stays legible on any floor tint
 *   body    the ribbon itself
 *   x-ray   a faint copy drawn only where the body is hidden behind massing
 */

const VERT = /* glsl */ `
  attribute float aDist;
  attribute float aAcross;
  uniform float uInflate;
  varying float vDist;
  varying float vAcross;
  void main() {
    vDist = aDist;
    vAcross = aAcross;
    vec3 p = position + normal * uInflate;
    gl_Position = projectionMatrix * modelViewMatrix * vec4(p, 1.0);
  }
`;

const FRAG = /* glsl */ `
  precision highp float;
  uniform vec3 uColor;
  uniform vec3 uDone;
  uniform float uTime;
  uniform float uProgress;
  uniform float uOpacity;
  uniform float uFlow;
  uniform float uSolid;
  varying float vDist;
  varying float vAcross;
  void main() {
    vec3 col = uColor;
    if (uSolid < 0.5) {
      // Chevrons: the centre leads, the edges trail — reads as ">>>" from any angle.
      float s = vDist + abs(vAcross) * 0.75;
      float f = fract((s - uTime * uFlow) / 3.2);
      float chev = smoothstep(0.0, 0.06, f) * (1.0 - smoothstep(0.26, 0.32, f));
      col = mix(col, vec3(1.0), chev * 0.62);
      // Walked part settles to a quiet tint.
      float done = 1.0 - smoothstep(uProgress - 0.4, uProgress + 0.4, vDist);
      col = mix(col, uDone, done);
    }
    gl_FragColor = vec4(col, uOpacity);
    #include <colorspace_fragment>
  }
`;

export interface RibbonPoint {
  x: number;
  y: number;
  z: number;
  /** Real walked distance at this vertex (unaffected by floor explode). */
  d: number;
}

const RADIUS = 0.46;
const SEGMENTS = 10;
const FILLET = 0.9;

/** Round every corner so the tube never pinches; works for vertical turns too. */
function fillet(pts: RibbonPoint[]): RibbonPoint[] {
  if (pts.length < 3) return pts;
  const out: RibbonPoint[] = [pts[0]];
  for (let i = 1; i < pts.length - 1; i++) {
    const p = pts[i];
    const a = pts[i - 1];
    const b = pts[i + 1];
    const la = Math.hypot(p.x - a.x, p.y - a.y, p.z - a.z);
    const lb = Math.hypot(b.x - p.x, b.y - p.y, b.z - p.z);
    if (la < 1e-3 || lb < 1e-3) continue;
    const r = Math.min(FILLET, la * 0.45, lb * 0.45);
    const ta = r / la;
    const tb = r / lb;
    const p0 = { x: p.x + (a.x - p.x) * ta, y: p.y + (a.y - p.y) * ta, z: p.z + (a.z - p.z) * ta, d: p.d + (a.d - p.d) * ta };
    const p2 = { x: p.x + (b.x - p.x) * tb, y: p.y + (b.y - p.y) * tb, z: p.z + (b.z - p.z) * tb, d: p.d + (b.d - p.d) * tb };
    const steps = 5;
    for (let s = 0; s <= steps; s++) {
      const t = s / steps;
      const u = 1 - t;
      out.push({
        x: u * u * p0.x + 2 * u * t * p.x + t * t * p2.x,
        y: u * u * p0.y + 2 * u * t * p.y + t * t * p2.y,
        z: u * u * p0.z + 2 * u * t * p.z + t * t * p2.z,
        d: p0.d + (p2.d - p0.d) * t,
      });
    }
  }
  out.push(pts[pts.length - 1]);
  return out;
}

function buildTube(input: RibbonPoint[]): THREE.BufferGeometry {
  const pts = fillet(input);
  const n = pts.length;
  const positions = new Float32Array(n * (SEGMENTS + 1) * 3);
  const normals = new Float32Array(n * (SEGMENTS + 1) * 3);
  const dist = new Float32Array(n * (SEGMENTS + 1));
  const across = new Float32Array(n * (SEGMENTS + 1));
  const indices: number[] = [];

  const tangent = new THREE.Vector3();
  const normal = new THREE.Vector3(0, 1, 0);
  const binormal = new THREE.Vector3();
  const prevTangent = new THREE.Vector3();
  const axis = new THREE.Vector3();
  const v = new THREE.Vector3();
  const world = (p: RibbonPoint, target: THREE.Vector3) => target.set(p.x, p.z, -p.y);
  const a = new THREE.Vector3();
  const b = new THREE.Vector3();

  for (let i = 0; i < n; i++) {
    world(pts[Math.max(0, i - 1)], a);
    world(pts[Math.min(n - 1, i + 1)], b);
    tangent.subVectors(b, a);
    if (tangent.lengthSq() < 1e-8) tangent.set(1, 0, 0);
    tangent.normalize();
    if (i === 0) {
      // Start with "up" as the frame normal so chevrons face the sky on flat runs.
      normal.set(0, 1, 0);
      if (Math.abs(tangent.y) > 0.9) normal.set(0, 0, -1);
      binormal.crossVectors(tangent, normal).normalize();
      normal.crossVectors(binormal, tangent).normalize();
    } else {
      // Parallel transport keeps the frame from twisting through turns.
      axis.crossVectors(prevTangent, tangent);
      const s = axis.length();
      if (s > 1e-6) {
        axis.divideScalar(s);
        normal.applyAxisAngle(axis, Math.acos(Math.min(1, Math.max(-1, prevTangent.dot(tangent)))));
      }
      binormal.crossVectors(tangent, normal).normalize();
      normal.crossVectors(binormal, tangent).normalize();
    }
    prevTangent.copy(tangent);
    world(pts[i], a);
    for (let j = 0; j <= SEGMENTS; j++) {
      const theta = (j / SEGMENTS) * Math.PI * 2;
      const cos = Math.cos(theta);
      const sin = Math.sin(theta);
      v.set(0, 0, 0).addScaledVector(normal, cos).addScaledVector(binormal, sin);
      const k = i * (SEGMENTS + 1) + j;
      positions[k * 3] = a.x + v.x * RADIUS;
      positions[k * 3 + 1] = a.y + v.y * RADIUS;
      positions[k * 3 + 2] = a.z + v.z * RADIUS;
      normals[k * 3] = v.x;
      normals[k * 3 + 1] = v.y;
      normals[k * 3 + 2] = v.z;
      dist[k] = pts[i].d;
      across[k] = sin;
    }
  }
  for (let i = 0; i < n - 1; i++) {
    for (let j = 0; j < SEGMENTS; j++) {
      const p0 = i * (SEGMENTS + 1) + j;
      const p1 = p0 + SEGMENTS + 1;
      // counter-clockwise seen from outside, so FrontSide is the visible skin
      indices.push(p0, p0 + 1, p1, p1, p0 + 1, p1 + 1);
    }
  }
  const g = new THREE.BufferGeometry();
  g.setAttribute('position', new THREE.BufferAttribute(positions, 3));
  g.setAttribute('normal', new THREE.BufferAttribute(normals, 3));
  g.setAttribute('aDist', new THREE.BufferAttribute(dist, 1));
  g.setAttribute('aAcross', new THREE.BufferAttribute(across, 1));
  g.setIndex(indices);
  return g;
}

export class RouteRibbon {
  readonly group = new THREE.Group();
  private body: THREE.Mesh | null = null;
  private casing: THREE.Mesh | null = null;
  private xray: THREE.Mesh | null = null;
  private uniforms = {
    uColor: { value: new THREE.Color(0x1d5fe0) },
    uDone: { value: new THREE.Color(0x9db6e8) },
    uTime: { value: 0 },
    uProgress: { value: -1 },
    uFlow: { value: 2.6 },
  };

  constructor() {
    this.group.name = 'route';
    this.group.renderOrder = 5;
  }

  get visible() {
    return this.body != null;
  }

  private material(extra: { inflate: number; solid: boolean; opacity: number; color?: number } & THREE.ShaderMaterialParameters) {
    const { inflate, solid, opacity, color, ...params } = extra;
    return new THREE.ShaderMaterial({
      vertexShader: VERT,
      fragmentShader: FRAG,
      uniforms: {
        ...this.uniforms,
        uColor: color != null ? { value: new THREE.Color(color) } : this.uniforms.uColor,
        uInflate: { value: inflate },
        uSolid: { value: solid ? 1 : 0 },
        uOpacity: { value: opacity },
      },
      ...params,
    });
  }

  /** One tube per run; a plan view passes several disjoint stretches of the same route. */
  setPaths(runs: RibbonPoint[][]) {
    this.clear();
    const tubes = runs.filter((r) => r.length >= 2).map(buildTube);
    if (!tubes.length) return;
    const geo = tubes.length === 1 ? tubes[0] : mergeGeometries(tubes);
    if (tubes.length > 1) tubes.forEach((t) => t.dispose());
    this.casing = new THREE.Mesh(geo, this.material({ inflate: 0.17, solid: true, opacity: 1, color: 0xffffff, side: THREE.BackSide }));
    this.body = new THREE.Mesh(geo, this.material({ inflate: 0, solid: false, opacity: 1 }));
    this.xray = new THREE.Mesh(
      geo,
      this.material({ inflate: 0, solid: false, opacity: 0.3, transparent: true, depthWrite: false, depthFunc: THREE.GreaterDepth }),
    );
    this.xray.renderOrder = 6;
    for (const m of [this.casing, this.body, this.xray]) {
      m.frustumCulled = false;
      this.group.add(m);
    }
  }

  setProgress(metres: number) {
    this.uniforms.uProgress.value = metres;
  }

  setColor(hex: number, done: number) {
    this.uniforms.uColor.value.setHex(hex);
    this.uniforms.uDone.value.setHex(done);
  }

  /** `flow = false` freezes the chevrons (prefers-reduced-motion). */
  tick(seconds: number, flow: boolean) {
    this.uniforms.uTime.value = flow ? seconds : 0;
  }

  clear() {
    if (this.body) {
      this.body.geometry.dispose();
      for (const m of [this.casing, this.body, this.xray]) {
        if (!m) continue;
        (m.material as THREE.Material).dispose();
        this.group.remove(m);
      }
    }
    this.body = this.casing = this.xray = null;
  }
}
