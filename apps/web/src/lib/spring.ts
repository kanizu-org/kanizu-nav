/**
 * A tiny velocity-aware spring, parameterised the way Apple describes them:
 * `response` (seconds to get there) and `dampingRatio` (1 = no overshoot).
 *
 * It exists so gesture releases can hand their velocity to the animation and so
 * any animation can be caught and re-targeted mid-flight without a jump — the
 * two things a CSS transition cannot do.
 */
export interface SpringConfig {
  response: number;
  dampingRatio: number;
}

export const SPRING = {
  /** Default: critically damped, graceful, never draws attention. */
  settle: { response: 0.36, dampingRatio: 1 },
  /** Only after a flick — the gesture supplied momentum, so a little overshoot reads as physical. */
  flick: { response: 0.4, dampingRatio: 0.82 },
  /** Reduced motion: near-instant, no overshoot. */
  reduced: { response: 0.12, dampingRatio: 1 },
} satisfies Record<string, SpringConfig>;

export class Spring {
  value: number;
  target: number;
  velocity = 0;
  private raf = 0;
  private last = 0;
  private config: SpringConfig = SPRING.settle;
  private onUpdate: (v: number) => void;
  private onRest?: () => void;

  constructor(initial: number, onUpdate: (v: number) => void) {
    this.value = initial;
    this.target = initial;
    this.onUpdate = onUpdate;
  }

  get animating() {
    return this.raf !== 0;
  }

  /** Jump without animating (track phase: the element *is* the finger). */
  set(v: number) {
    this.stop();
    this.value = v;
    this.target = v;
    this.velocity = 0;
    this.onUpdate(v);
  }

  /** Stop where we are, keeping the presentation value — the start of an interruption. */
  stop() {
    if (this.raf) cancelAnimationFrame(this.raf);
    this.raf = 0;
  }

  to(target: number, opts: { velocity?: number; config?: SpringConfig; onRest?: () => void } = {}) {
    this.target = target;
    if (opts.velocity != null) this.velocity = opts.velocity;
    this.config = opts.config ?? SPRING.settle;
    this.onRest = opts.onRest;
    if (!this.raf) {
      this.last = performance.now();
      this.raf = requestAnimationFrame(this.tick);
    }
  }

  private tick = (now: number) => {
    // Sub-step so a dropped frame can never blow the integration up.
    let dt = Math.min(0.064, (now - this.last) / 1000);
    this.last = now;
    const omega = (2 * Math.PI) / this.config.response;
    const k = omega * omega;
    const c = 2 * this.config.dampingRatio * omega;
    while (dt > 0) {
      const h = Math.min(dt, 1 / 240);
      const a = -k * (this.value - this.target) - c * this.velocity;
      this.velocity += a * h;
      this.value += this.velocity * h;
      dt -= h;
    }
    if (Math.abs(this.value - this.target) < 0.4 && Math.abs(this.velocity) < 8) {
      this.value = this.target;
      this.velocity = 0;
      this.raf = 0;
      this.onUpdate(this.value);
      const done = this.onRest;
      this.onRest = undefined;
      done?.();
      return;
    }
    this.onUpdate(this.value);
    this.raf = requestAnimationFrame(this.tick);
  };
}

/** Apple's momentum projection: where a flick at `velocity` px/s would come to rest. */
export function project(velocity: number, decelerationRate = 0.998): number {
  return ((velocity / 1000) * decelerationRate) / (1 - decelerationRate);
}

/** Progressive resistance past a boundary — the further you pull, the less it follows. */
export function rubberband(overshoot: number, dimension: number, constant = 0.55): number {
  return (overshoot * dimension * constant) / (dimension + constant * Math.abs(overshoot));
}

/** Velocity (px/s) from the last ~100 ms of pointer samples. */
export class VelocityTracker {
  private samples: { t: number; v: number }[] = [];
  reset() {
    this.samples.length = 0;
  }
  add(v: number, t = performance.now()) {
    this.samples.push({ t, v });
    while (this.samples.length > 2 && t - this.samples[0].t > 100) this.samples.shift();
  }
  get(): number {
    const s = this.samples;
    if (s.length < 2) return 0;
    const a = s[0];
    const b = s[s.length - 1];
    const dt = b.t - a.t;
    if (dt <= 0 || performance.now() - b.t > 80) return 0; // finger paused before lifting
    return ((b.v - a.v) / dt) * 1000;
  }
}
