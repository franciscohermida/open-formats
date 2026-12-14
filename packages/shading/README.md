# @open-formats/shading

Shading functions over three.js's shading language (TSL), node in and node out, each also described as data.

```ts
import { bumpFromHeight, fractalNoise3d, strandVeins } from "@open-formats/shading";
import { attribute, mix, vec3, vertexColor } from "three/tsl";

const veins = strandVeins({ across: attribute("across", "float"), along: attribute("along", "float") });
material.colorNode = mix(vertexColor(), vec3(0.1, 0.12, 0.08), veins.mul(0.75));
material.normalNode = bumpFromHeight((p) => fractalNoise3d("perlin", p.mul(42), 3, 0.5, 1).mul(0.0015));
```

| Module | Functions | What for |
| --- | --- | --- |
| `noise.ts` | `valueNoise3d`, `perlinNoise3d`, `cellularNoise3d`, `noise3d`, `fractalNoise3d`, `pcgHash3` | Seeded noise that can tile (a period), the same as the TypeScript reference and the Rust kernel |
| `strand.ts` | `strandVeins`, `veinLanes` | Veins along a swept strand, from geo's `sweep({ coordinates: true })` |
| `time.ts` | `heartbeat`, `pulseAlong` | A double beat's shape; a pulse running out along a distance |
| `surface.ts` | `bumpFromHeight`, `bumpScreenSpace`, `detailFade` | Bump without screen-space derivatives; detail faded before it aliases |
| `volume.ts` | `bakeNoiseVolume`, `noiseVolumeTexture`, `sampleNoiseVolume`, `noiseVolumeNode`, `bumpFromVolume`, `triplanar` | Noise baked once into a tiling 3D texture; a 2D map on a surface with no UVs |
| `catalogue.ts` | `CATALOGUE` | Every function as data: inputs, types, defaults, ranges, attributes, MaterialX names |
| `reference/` | `pcg3d`, `value`, `perlin`, `cellular`, `noise`, `fractal`, `noiseVolume` | The plain TypeScript twins (no three.js), in 32-bit arithmetic |
| `kernels.ts` | `useShadingKernels` | Hands in the Rust kernel: `useShadingKernels(shadingKernels())` from `@open-formats/three-modifiers` after `loadModifiers()` |

`three` is a peer dependency (r186 or later).

## Checks

```sh
pnpm --filter @open-formats/shading type-check
```

The TypeScript reference gives the Rust kernel's bits, the kernel's volumes match the reference texel for texel, and
every catalogue entry compiles to WGSL and to GLSL.

| Bake (a 64³ Perlin volume, 3 octaves) | Time |
| --- | --- |
| TypeScript reference | about 420 ms |
| Rust kernel through wasm | about 150 ms |
