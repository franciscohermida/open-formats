// Baked noise volumes and projections: the noise baked once into a tiling 3D
// texture and sampled in the shader instead of summing octaves a pixel, a bump read off one, and triplanar projection
// for 2D maps on surfaces with no UVs. A volume needs no projection: it is sampled at the 3D position itself.

import { ClampToEdgeWrapping, Data3DTexture, DataUtils, FloatType, HalfFloatType, LinearFilter, RedFormat, RepeatWrapping, UnsignedByteType } from "three";
import { abs, float, normalWorld, positionWorld, pow, texture3D, vec2, vec3 } from "three/tsl";
import type { Node } from "three/webgpu";
import { kernels } from "./kernels.ts";
import { type FloatIn, type Vec2In, type Vec3In, asFloat, asVec3 } from "./nodes.ts";
import { MAX_OCTAVES, type NoiseKind, noiseVolume } from "./reference/noise.ts";
import { type BumpFromHeightOptions, bumpFromHeight } from "./surface.ts";

export interface NoiseVolumeOptions {
  /** Texels a side, a whole number, 1 to 256. Default 64. */
  size?: number;
  /** Lattice cells the volume spans, a side: how many features it holds before it repeats. Default 4. */
  period?: number;
  kind?: NoiseKind;
  /** Default 3. */
  octaves?: number;
  /** Default 0.5. */
  gain?: number;
  seed?: number;
}

/** A baked volume: its texels (x fastest, 0 to 1) and how it was made. */
export interface NoiseVolume extends Required<NoiseVolumeOptions> {
  data: Float32Array;
}

/**
 * The noise baked into a tiling volume (`size`³ texels spanning `period` cells; the noise has the same period, so it
 * repeats without a seam): in the Rust kernel when `useShadingKernels` gave one, else in the TypeScript reference, the
 * same values either way.
 */
export function bakeNoiseVolume(options: NoiseVolumeOptions = {}): NoiseVolume {
  const o: Required<NoiseVolumeOptions> = { size: 64, period: 4, kind: "perlin", octaves: 3, gain: 0.5, seed: 0, ...options };
  if (!(Number.isInteger(o.size) && o.size >= 1 && o.size <= 256)) throw new Error("bakeNoiseVolume: the size is a whole number of texels, 1 to 256");
  if (!(Number.isInteger(o.period) && o.period >= 1)) throw new Error("bakeNoiseVolume: the period is a whole number of cells, at least 1");
  if (!(Number.isInteger(o.seed) && o.seed >= 0)) throw new Error("bakeNoiseVolume: the seed is a whole number, 0 or more");
  // Octaves rounded and held to 1..12 here, so the kernel (a u32 that truncates) and the reference take the same.
  o.octaves = Math.min(MAX_OCTAVES, Math.max(1, Math.round(o.octaves)));
  const k = kernels();
  const data = k.noiseVolume ? k.noiseVolume(o.size, o.period, o.kind, o.octaves, o.gain, o.seed) : noiseVolume(o.size, o.period, o.kind, o.octaves, o.gain, o.seed);
  return { ...o, data };
}

/** How a volume's texels are stored on the GPU: 8 bits (filterable everywhere), 16-bit floats, or 32-bit floats (not filterable on every device). */
export type VolumePrecision = "byte" | "half" | "float";

/** A baked volume as a three.js texture: one channel, repeating on every axis, linearly filtered. Default half floats. */
export function noiseVolumeTexture(volume: NoiseVolume, precision: VolumePrecision = "half"): Data3DTexture {
  const { data, size } = volume;
  const texels =
    precision === "byte"
      ? Uint8Array.from(data, (v) => Math.round(Math.min(1, Math.max(0, v)) * 255))
      : precision === "half"
        ? Uint16Array.from(data, (v) => DataUtils.toHalfFloat(v))
        : data;
  const t = new Data3DTexture(texels, size, size, size);
  t.format = RedFormat;
  t.type = precision === "byte" ? UnsignedByteType : precision === "half" ? HalfFloatType : FloatType;
  t.wrapS = t.wrapT = t.wrapR = RepeatWrapping;
  t.minFilter = t.magFilter = LinearFilter;
  t.unpackAlignment = 1;
  t.needsUpdate = true;
  return t;
}

/** Repeating (the default) or clamped, for a volume read past its edge on purpose. */
export const volumeWrap = { repeat: RepeatWrapping, clamp: ClampToEdgeWrapping } as const;

export interface SampleNoiseVolumeOptions {
  /** Where (metres). Default `positionWorld`. */
  position?: Vec3In;
  /** How many times the volume repeats a metre. Default 1. */
  frequency?: FloatIn;
}

/** A baked volume read at a position: one texture fetch where the fractal noise would be dozens of hashes. */
export function sampleNoiseVolume(texture: Data3DTexture, options: SampleNoiseVolumeOptions = {}): Node<"float"> {
  const p = asVec3(options.position ?? positionWorld).mul(asFloat(options.frequency ?? 1));
  return texture3D(texture, p).r;
}

export interface BumpFromVolumeOptions extends Omit<BumpFromHeightOptions, "step"> {
  /** The volume's size, texels a side: the slope is measured over one texel. */
  size: number;
  /** How many times the volume repeats a metre. Default 1. */
  frequency?: number;
  /** How high its 0 to 1 is, metres. Default 0.001. */
  amplitude?: FloatIn;
}

/** A normal bumped by a baked volume (`bumpFromHeight` over it, the step one texel). View space, for `normalNode`. */
export function bumpFromVolume(texture: Data3DTexture, options: BumpFromVolumeOptions): Node<"vec3"> {
  const frequency = options.frequency ?? 1;
  const amplitude = asFloat(options.amplitude ?? 0.001);
  return bumpFromHeight((p) => texture3D(texture, p.mul(frequency)).r.mul(amplitude), { ...options, step: 1 / (options.size * frequency) });
}

/** A 2D map read at a UV: the caller's (a texture, a pattern), for `triplanar` to read three times. */
export type PlanarMap = (uv: Node<"vec2">) => Node<"float">;

export interface TriplanarOptions {
  /** Where (metres). Default `positionWorld`. */
  position?: Vec3In;
  /** The normal, in the same space. Default `normalWorld`. */
  normal?: Vec3In;
  /** How many times the map repeats a metre. Default 1. */
  frequency?: FloatIn;
  /** How sharply the three projections hand over as the surface turns: higher is a narrower blend. Default 4. */
  sharpness?: FloatIn;
  /** Shifts the map's UV (for a 2D offset in every projection). Default none. */
  offset?: Vec2In;
}

/**
 * A 2D map on a surface with no UVs: read in three projections (along x, y and z, the map's UV the position's other two
 * coordinates) and blended by how squarely the surface faces each. MaterialX: `triplanarprojection` (over images; this
 * takes any map). A noise volume needs none of this: `sampleNoiseVolume` reads it at the position itself.
 */
export function triplanar(map: PlanarMap, options: TriplanarOptions = {}): Node<"float"> {
  const p = asVec3(options.position ?? positionWorld).mul(asFloat(options.frequency ?? 1));
  const n = asVec3(options.normal ?? normalWorld);
  const k = asFloat(options.sharpness ?? 4);
  const off = options.offset === undefined ? vec2(0, 0) : Array.isArray(options.offset) ? vec2(options.offset[0], options.offset[1]) : (options.offset as Node<"vec2">);
  const w = pow(abs(n), vec3(k, k, k));
  const sum = w.x.add(w.y).add(w.z).max(float(1e-6));
  const x = map(vec2(p.z, p.y).add(off)), y = map(vec2(p.x, p.z).add(off)), z = map(vec2(p.x, p.y).add(off));
  return x.mul(w.x).add(y.mul(w.y)).add(z.mul(w.z)).div(sum);
}

export interface NoiseVolumeNodeOptions extends NoiseVolumeOptions, SampleNoiseVolumeOptions {
  precision?: VolumePrecision;
}

const baked = new Map<string, Data3DTexture>();

/**
 * A noise volume as one node: baked once for each set of bake settings (kept, so every material asking for the same
 * volume shares one texture) and sampled at the position. The node form of `bakeNoiseVolume`, `noiseVolumeTexture` and
 * `sampleNoiseVolume`, for a node editor; changing a bake setting bakes a new volume.
 */
export function noiseVolumeNode(options: NoiseVolumeNodeOptions = {}): Node<"float"> {
  const { position, frequency, precision = "half", ...bake } = options;
  const v = { size: 64, period: 4, kind: "perlin" as NoiseKind, octaves: 3, gain: 0.5, seed: 0, ...bake };
  const key = JSON.stringify([v.size, v.period, v.kind, v.octaves, v.gain, v.seed, precision]);
  let texture = baked.get(key);
  if (!texture) baked.set(key, (texture = noiseVolumeTexture(bakeNoiseVolume(v), precision)));
  return sampleNoiseVolume(texture, { position, frequency });
}

/** Frees every volume `noiseVolumeNode` baked (their textures' GPU memory with them). */
export function disposeNoiseVolumes(): void {
  for (const t of baked.values()) t.dispose();
  baked.clear();
}
