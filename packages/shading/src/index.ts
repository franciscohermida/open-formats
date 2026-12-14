// @open-formats/shading: shading functions over three.js's TSL, node in and node out. Every function is also described
// as data in CATALOGUE.

export * from "./noise.ts";
export * from "./strand.ts";
export * from "./time.ts";
export * from "./surface.ts";
export * from "./volume.ts";
export * from "./kernels.ts";
export * from "./catalogue.ts";
export type { FloatIn, IntIn, Vec2In, Vec3In } from "./nodes.ts";
export { NOISE_KINDS, type NoiseKind } from "./reference/noise.ts";
