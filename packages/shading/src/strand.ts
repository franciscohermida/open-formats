// Patterns drawn along a strand in its own coordinates (geo's `sweep({ coordinates: true })`: `across`, −1 to 1 round
// the profile, and `along`, metres from the curve's start): veins drawn on a strand cost no triangles, where vein tubes
// were four triangles in ten.

import { abs, float, max, min, sin, smoothstep } from "three/tsl";
import type { Node } from "three/webgpu";
import { type FloatIn, type IntIn, asFloat } from "./nodes.ts";
import { pcg3d, unit } from "./reference/noise.ts";

/** One vein lane: where it runs across the strand and how it wanders as it goes. */
export interface VeinLane {
  /** Its middle, −1 to 1 across. */
  centre: number;
  /** How far it wanders either side of the middle, in `across` units. */
  wander: number;
  /** How often it wanders, cycles a metre along. */
  frequency: number;
  /** Where its wander starts, radians. */
  offset: number;
  /** How far a strand's `phase` (0 to 1) moves its wander, radians a unit: strands with different phases differ. */
  phaseScale: number;
}

export interface StrandVeinsOptions {
  /** The strand's `across` (−1 to 1 round the profile). */
  across: FloatIn;
  /** The strand's `along` (metres from its start). */
  along: FloatIn;
  /** A per-strand random value, 0 to 1, so no two strands' veins run alike. Default 0. */
  phase?: FloatIn;
  /** Added to `across` before the lanes are drawn: a small noise makes the lines a little irregular. Default 0. */
  wobble?: FloatIn;
  /** How many lanes. Default 2. Ignored with `lanes`. */
  count?: number;
  /** The lanes' middles spread evenly from −spread to spread. Default 0.31. */
  spread?: number;
  /** How far each wanders. Default 0.21. */
  wander?: number;
  /** About how often they wander, cycles a metre (each lane its own, 0.75 to 1.25 times this). Default 1.5. */
  frequency?: number;
  /** How far each lane's frequency strays from `frequency`, either way, as a share of it. Default 0.25 (0.75 to 1.25 times). */
  frequencySpread?: number;
  /** How far a strand's `phase` moves a lane's wander, radians a unit: from, to (each lane its own). Default [20, 45]. */
  phaseResponse?: readonly [number, number];
  /** Picks each lane's frequency, start and phase response. Default 0. */
  seed?: IntIn;
  /**
   * The profile is a loop (sweep's `closed`): `across` runs from −1 to 1 round it and meets itself, so a lane near the
   * seam is measured both ways round. Default false.
   */
  closed?: boolean;
  /** Half a lane's solid core, in `across` units. Default 0.03. */
  width?: FloatIn;
  /** How far past the core it fades to nothing. Default 0.07. */
  softness?: FloatIn;
  /** The lanes themselves, instead of `count` and the rest. */
  lanes?: readonly VeinLane[];
}

/** The lanes `count`, `spread`, `wander`, `frequency` and `seed` describe (CPU side: they become shader constants). */
export function veinLanes(options: { count?: number; spread?: number; wander?: number; frequency?: number; frequencySpread?: number; phaseResponse?: readonly [number, number]; seed?: number } = {}): VeinLane[] {
  const count = Math.max(1, Math.round(options.count ?? 2));
  const spread = options.spread ?? 0.31;
  const wander = options.wander ?? 0.21;
  const frequency = options.frequency ?? 1.5;
  const seed = options.seed ?? 0;
  if (!Number.isInteger(seed)) throw new Error(`a seed is a whole number, not ${seed}`);
  const strays = options.frequencySpread ?? 0.25;
  const [r0, r1] = options.phaseResponse ?? [20, 45];
  return Array.from({ length: count }, (_, l) => {
    // Three random numbers a lane, from the seed and the lane (the third word a fixed salt, so lanes don't share the noise's).
    const h = pcg3d(seed >>> 0, l, 0x5eed);
    return {
      centre: count === 1 ? 0 : -spread + (2 * spread * l) / (count - 1),
      wander,
      frequency: frequency * (1 - strays + 2 * strays * unit(h[0])),
      offset: 2 * Math.PI * unit(h[1]),
      phaseScale: r0 + (r1 - r0) * unit(h[2]),
    };
  });
}

/**
 * Veins along a strand: a few lanes running its length, each wandering slowly across it, drawn as a mask (1 on a vein's
 * core, fading to 0 past its edge). Use it to darken the colour and raise the height. A seed only shapes the lanes
 * (`veinLanes`), so it may be a number only; a node seed would need the lanes in the shader.
 */
export function strandVeins(options: StrandVeinsOptions): Node<"float"> {
  const across = asFloat(options.across).add(asFloat(options.wobble ?? 0));
  const along = asFloat(options.along);
  const phase = asFloat(options.phase ?? 0);
  const width = asFloat(options.width ?? 0.03);
  const soft = asFloat(options.softness ?? 0.07);
  if (typeof options.seed === "object") throw new Error("strandVeins: the seed shapes the lanes on the CPU; give it as a number");
  const lanes = options.lanes ?? veinLanes({ ...options, seed: options.seed as number | undefined });
  let mask: Node<"float"> = float(0);
  for (const lane of lanes) {
    const centre = sin(along.mul(2 * Math.PI * lane.frequency).add(lane.offset).add(phase.mul(lane.phaseScale))).mul(lane.wander).add(lane.centre);
    const gap = abs(across.sub(centre));
    // Round a loop the other way too: `across` spans 2 from end to end.
    const d = options.closed ? min(gap, float(2).sub(gap)) : gap;
    mask = max(mask, float(1).sub(smoothstep(width, width.add(soft), d)));
  }
  return mask;
}
