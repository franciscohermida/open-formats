// Things that happen over time: a beat's shape over one cycle, and a pulse travelling along a distance (a heartbeat
// running out along a growth, the capillaries last): `beatAt`, `wave`, `squeeze`.

import { exp, float, fract } from "three/tsl";
import type { Node } from "three/webgpu";
import { type FloatIn, asFloat } from "./nodes.ts";

export interface HeartbeatOptions {
  /** Where in the cycle the second, weaker beat falls (0 to 1). Default 0.2. */
  gap?: FloatIn;
  /** How strong the second beat is against the first. Default 0.55. */
  second?: FloatIn;
  /** How long the first beat lasts (a Gaussian's width, in cycles). Default 0.06. */
  width?: FloatIn;
  /** How long the second lasts. Default 0.07. */
  secondWidth?: FloatIn;
}

/**
 * A heartbeat's shape over one cycle (`x` 0 to 1): a strong beat at 0, a weaker one `gap` later, peaking at 1, and
 * the next cycle's first beat rising toward 1, so the shape loops without a step.
 */
export function heartbeat(x: FloatIn, options: HeartbeatOptions = {}): Node<"float"> {
  const t = asFloat(x);
  const w1 = asFloat(options.width ?? 0.06);
  const w2 = asFloat(options.secondWidth ?? 0.07);
  const bump = (at: Node<"float">, w: Node<"float">) => {
    const d = t.sub(at).div(w);
    return exp(d.mul(d).negate());
  };
  return bump(float(0), w1).add(bump(asFloat(options.gap ?? 0.2), w2).mul(asFloat(options.second ?? 0.55))).add(bump(float(1), w1));
}

export interface PulseAlongOptions extends HeartbeatOptions {
  /** How far along the point is: a distance from where the pulse starts (metres, or a 0 to 1 age). */
  distance: FloatIn;
  /** The clock, seconds (TSL's `time`). */
  time: FloatIn;
  /** Beats a second. Default 0.42 (about 25 a minute). */
  rate?: FloatIn;
  /** How many cycles late the pulse arrives per unit of `distance`. Default 1.4. */
  delay?: FloatIn;
  /** A per-point offset in cycles (a strand's own phase, so nothing moves in step). Default 0. */
  phase?: FloatIn;
}

/** A heartbeat travelling along a distance: 0 between beats, up to about 1 as one passes. */
export function pulseAlong(options: PulseAlongOptions): Node<"float"> {
  const cycle = asFloat(options.time).mul(asFloat(options.rate ?? 0.42)).sub(asFloat(options.distance).mul(asFloat(options.delay ?? 1.4))).add(asFloat(options.phase ?? 0));
  return heartbeat(fract(cycle), options);
}
