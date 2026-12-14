// Kernels in Rust, handed in rather than loaded: as geo's `useKernels`, this package loads no WebAssembly. A caller that
// has @open-formats/three-modifiers loaded gives its `shadingKernels()`; without, the TypeScript reference does the work
// and gives the same values (crates/geometry/src/noise.rs and src/reference/noise.ts are held to the same golden bits).

import type { NoiseKind } from "./reference/noise.ts";

export interface ShadingKernels {
  /** noise.rs's `volume`: `size`³ texels, x fastest. */
  noiseVolume?: (size: number, period: number, kind: NoiseKind, octaves: number, gain: number, seed: number) => Float32Array;
}

let current: ShadingKernels = {};

/** Uses these kernels from now on (`{}` to go back to the TypeScript reference). */
export function useShadingKernels(k: ShadingKernels): void {
  current = k;
}

/** The kernels in use. */
export const kernels = (): ShadingKernels => current;
