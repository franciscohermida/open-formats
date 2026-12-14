// The surface: normals bumped by a height, and detail faded before it aliases. Results meant for a material's
// `normalNode` are in view space, as three's are.

import { abs, cameraPosition, cameraViewMatrix, cross, float, length, max, min, normalView, normalWorld, normalize, positionView, positionWorld, select, smoothstep, vec3, vec4 } from "three/tsl";
import type { Node } from "three/webgpu";
import { type FloatIn, type Vec3In, asFloat, asVec3 } from "./nodes.ts";

/** A height, metres, as a function of a position: the caller's, evaluated where the bump needs it. */
export type HeightField = (position: Node<"vec3">) => Node<"float">;

export interface BumpFromHeightOptions {
  /** Where the surface is (world space). Default `positionWorld`. */
  position?: Vec3In;
  /** Its normal there, unit length, in the same space. Default `normalWorld`. */
  normal?: Vec3In;
  /** The step the height's slope is measured over, metres. Default 0.0005 (half a millimetre). */
  step?: FloatIn;
}

/**
 * A normal tilted by a height given as a function of position (metres): the height read at the point and a `step`
 * away along two directions in the surface, so the slope is measured in the world, not between pixels, and holds on
 * features thinner than a pixel. Three reads of the height. Position and normal are world space; the result is view
 * space, for the material's `normalNode`.
 */
export function bumpFromHeight(height: HeightField, options: BumpFromHeightOptions = {}): Node<"vec3"> {
  const p = asVec3(options.position ?? positionWorld);
  const n = normalize(asVec3(options.normal ?? normalWorld));
  const e = asFloat(options.step ?? 0.0005);
  // Two directions in the surface: across the normal from whichever axis it is furthest from.
  const axis = select(abs(n.y).lessThan(0.9), vec3(0, 1, 0), vec3(1, 0, 0));
  const t1 = normalize(cross(axis, n));
  const t2 = cross(n, t1);
  const h0 = height(p);
  const slope = t1.mul(height(p.add(t1.mul(e))).sub(h0)).add(t2.mul(height(p.add(t2.mul(e))).sub(h0))).div(e);
  // World to view by the camera alone: `transformNormalToView` takes an object-space normal and would apply the model's
  // rotation a second time.
  return normalize(cameraViewMatrix.mul(vec4(normalize(n.sub(slope)), 0)).xyz);
}

/**
 * A normal bumped by a height from its screen-space derivatives (Mikkelsen, "Bump Mapping Unparametrized Surfaces on
 * the GPU", 2010): for a height given only as a node. Aliases on features near a pixel wide, where
 * `bumpFromHeight` does not. View space. MaterialX's `heighttonormal` is the same idea over a UV map.
 */
export function bumpScreenSpace(height: FloatIn): Node<"vec3"> {
  const h = asFloat(height);
  const n = normalView;
  const dpx = positionView.dFdx();
  const dpy = positionView.dFdy();
  const dhx = h.dFdx();
  const dhy = h.dFdy();
  const r1 = dpy.cross(n);
  const r2 = n.cross(dpx);
  const det = dpx.dot(r1);
  const grad = det.sign().mul(r1.mul(dhx).add(r2.mul(dhy)));
  return det.abs().mul(n).sub(grad).normalize();
}

export interface DetailFadeOptions {
  /** Where, metres, in world space (the distance fade measures from the camera there). Default `positionWorld`. */
  position?: Vec3In;
  /** How fine the detail is: cycles a metre. Default 100 (a detail a centimetre across). */
  frequency?: FloatIn;
  /**
   * Where it starts and finishes fading, in cycles a pixel: past half a cycle a pixel (Nyquist) a pattern aliases.
   * Default [0.25, 0.5].
   */
  band?: readonly [number, number];
  /** Also fade by distance from the camera, metres: from this … */
  near?: FloatIn;
  /** … to this (0: no distance fade). Default 0. */
  far?: FloatIn;
}

/**
 * How much of a detail to keep, 1 to 0: faded as it grows finer than the pixels can show (`fwidth` of the position,
 * times its frequency), and optionally with distance. Multiply a detail's strength by it (a bump's height, a vein's
 * darkening) so it thins out instead of shimmering.
 */
export function detailFade(options: DetailFadeOptions): Node<"float"> {
  const p = asVec3(options.position ?? positionWorld);
  const [lo, hi] = options.band ?? [0.25, 0.5];
  // How far a pixel spans: the longer of its two screen steps (`fwidth` sums them, which reads up to twice too fine).
  const cyclesAPixel = max(length(p.dFdx()), length(p.dFdy())).mul(asFloat(options.frequency ?? 100));
  const byPixels = float(1).sub(smoothstep(float(lo), float(hi), cyclesAPixel));
  const far = asFloat(options.far ?? 0);
  const byDistance = select(far.greaterThan(0), float(1).sub(smoothstep(asFloat(options.near ?? 0), far, length(p.sub(cameraPosition)))), float(1));
  return max(float(0), min(byPixels, byDistance));
}
