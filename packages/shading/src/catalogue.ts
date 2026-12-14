// Every function as data: the one place a function's inputs are written. Code
// calls the functions directly; an editor generates its map types and its node palette's rows from this table;
// a check holds it to the code (every export in it, every entry built with its defaults and compiled).

import { normalWorld, positionWorld, time } from "three/tsl";
import type { Node } from "three/webgpu";
import { cellularNoise3d, fractalNoise3d, perlinNoise3d, valueNoise3d } from "./noise.ts";
import { NOISE_KINDS, type NoiseKind, cellular, fractal, perlin, value } from "./reference/noise.ts";
import { strandVeins } from "./strand.ts";
import { bumpFromHeight, bumpScreenSpace, detailFade, type HeightField } from "./surface.ts";
import { heartbeat, pulseAlong } from "./time.ts";
import type { Data3DTexture } from "three";
import { bumpFromVolume, noiseVolumeNode, sampleNoiseVolume, triplanar, type PlanarMap } from "./volume.ts";

/**
 * An input's type. `heightField` is a function from a position (vec3) to a height in metres (float); `planarMap` one
 * from a UV (vec2) to a value (float): both are required, and a node editor passes a subgraph.
 */
export type InputType = "float" | "int" | "bool" | "vec2" | "vec3" | "vec4" | "color" | "enum" | "texture3d" | "heightField" | "planarMap";
export type OutputType = "float" | "vec2" | "vec3" | "vec4" | "color" | "normal";
export type Group = "noise" | "strand" | "time" | "surface" | "volume";

export interface InputSpec {
  name: string;
  label: string;
  type: InputType;
  /** What it is when not given: a number, a list, a boolean, an enum option, or a TSL node's name (`"positionWorld"`, `"time"`). */
  default?: number | readonly number[] | string | boolean;
  /** The range a palette offers (the function may take more). */
  min?: number;
  max?: number;
  /** An enum's options. */
  options?: readonly string[];
  /** The geometry attribute it usually reads, by its standard name (`across`, `along`): a node editor wires it so. */
  attribute?: string;
  /** Built into the shader (or a baked texture): a number only, and changing it compiles (or bakes) anew. */
  static?: boolean;
  /** Has no default: the function can't be built without it. */
  required?: boolean;
  description: string;
}

export interface FunctionSpec {
  id: string;
  label: string;
  group: Group;
  description: string;
  /** The MaterialX node it maps to, or null. `character` when ours draws another pattern of the same kind (another hash). */
  materialx: { node: string; match: "exact" | "character" } | null;
  inputs: readonly InputSpec[];
  output: OutputType;
  /** The plain TypeScript twin, by its export name in `@open-formats/shading/reference`, when there is one. */
  reference?: string;
  /** Builds the node from inputs by name; inputs not given take their defaults. */
  build: (inputs: Record<string, unknown>) => Node;
  /**
   * Its CPU twin, when it has one: the same function evaluated in TypeScript at a position, every other input a number
   * (or an enum's name). A number for a float, a list for a vector. For a bake, a CPU renderer, or a check against the GPU.
   */
  cpu?: (inputs: Record<string, unknown>, position: readonly [number, number, number]) => number | readonly number[];
}

/** The input's value, or its default when not given (a TSL node's name resolved to the node). */
const DEFAULT_NODES: Record<string, unknown> = { positionWorld, normalWorld, time };
const get = <T>(inputs: Record<string, unknown>, spec: readonly InputSpec[], name: string): T => {
  if (inputs[name] !== undefined) return inputs[name] as T;
  if (spec.find((s) => s.name === name)?.required) throw new Error(`the input "${name}" is required`);
  const d = spec.find((s) => s.name === name)?.default;
  return (typeof d === "string" && d in DEFAULT_NODES ? DEFAULT_NODES[d] : d) as T;
};

const position = (description = "Where, metres (world space unless the caller passes another)."): InputSpec => ({ name: "position", label: "Position", type: "vec3", default: "positionWorld", description });
const seed: InputSpec = { name: "seed", label: "Seed", type: "int", default: 0, min: 0, description: "Picks the pattern; the same seed gives the same pattern baked, in a shader and in geo." };
const period: InputSpec = { name: "period", label: "Period", type: "int", default: 0, min: 0, description: "Lattice cells before it repeats (0: never), so a baked volume tiles." };
const noiseInputs = [position(), seed, period];

const specs: FunctionSpec[] = [];
const define = (spec: FunctionSpec) => specs.push(spec);

define({
  id: "valueNoise3d", label: "Value Noise", group: "noise", materialx: null, reference: "value", output: "float", inputs: noiseInputs,
  description: "A random value at each lattice point, smoothly blended: soft blobs, 0 to 1.",
  build: (i) => valueNoise3d(get(i, noiseInputs, "position"), get(i, noiseInputs, "seed"), get(i, noiseInputs, "period")),
  cpu: (i, p) => value(p, get(i, noiseInputs, "seed"), get(i, noiseInputs, "period")),
});
define({
  id: "perlinNoise3d", label: "Perlin Noise", group: "noise", materialx: { node: "noise3d", match: "character" }, reference: "perlin", output: "float", inputs: noiseInputs,
  description: "Gradient noise: smooth hills and valleys, about 0 to 1, 0.5 on average.",
  build: (i) => perlinNoise3d(get(i, noiseInputs, "position"), get(i, noiseInputs, "seed"), get(i, noiseInputs, "period")),
  cpu: (i, p) => perlin(p, get(i, noiseInputs, "seed"), get(i, noiseInputs, "period")),
});
define({
  id: "cellularNoise3d", label: "Cellular Noise", group: "noise", materialx: { node: "worleynoise3d", match: "character" }, reference: "cellular", output: "vec3", inputs: noiseInputs,
  description: "Distances to the nearest and second-nearest feature points (x, y) and the nearest's cell id (z): cells, blisters, cracks.",
  build: (i) => cellularNoise3d(get(i, noiseInputs, "position"), get(i, noiseInputs, "seed"), get(i, noiseInputs, "period")),
  cpu: (i, p) => cellular(p, get(i, noiseInputs, "seed"), get(i, noiseInputs, "period")),
});
const kind: InputSpec = { name: "kind", label: "Kind", type: "enum", options: NOISE_KINDS, default: "perlin", static: true, description: "value, perlin, worley (nearest distance), worleyEdge (0 on the walls between cells: veins, cracks), cell (a flat value a cell)." };
const fractalInputs: InputSpec[] = [
  kind, position(),
  { name: "octaves", label: "Octaves", type: "int", default: 3, min: 1, max: 12, static: true, description: "Layers, each twice as fine." },
  { name: "gain", label: "Gain", type: "float", default: 0.5, min: 0, max: 1, description: "Each layer's strength against the one before." },
  seed, period,
];
define({
  id: "fractalNoise3d", label: "Fractal Noise", group: "noise", materialx: { node: "fractal3d", match: "character" }, reference: "fractal", output: "float", inputs: fractalInputs,
  description: "Octaves of a noise summed, each twice as fine and `gain` as strong, normalised to the noise's range.",
  build: (i) => fractalNoise3d(get<NoiseKind>(i, fractalInputs, "kind"), get(i, fractalInputs, "position"), get(i, fractalInputs, "octaves"), get(i, fractalInputs, "gain"), get(i, fractalInputs, "seed"), get(i, fractalInputs, "period")),
  cpu: (i, p) => fractal(get<NoiseKind>(i, fractalInputs, "kind"), p, get(i, fractalInputs, "octaves"), get(i, fractalInputs, "gain"), get(i, fractalInputs, "seed"), get(i, fractalInputs, "period")),
});

const veinInputs: InputSpec[] = [
  { name: "across", label: "Across", type: "float", attribute: "across", default: 0, min: -1, max: 1, description: "Where round the strand (sweep's `across`, −1 to 1)." },
  { name: "along", label: "Along", type: "float", attribute: "along", default: 0, description: "How far along it, metres (sweep's `along`)." },
  { name: "phase", label: "Phase", type: "float", attribute: "phase", default: 0, min: 0, max: 1, description: "A per-strand random value, so no two strands' veins run alike." },
  { name: "wobble", label: "Wobble", type: "float", default: 0, description: "Added to `across`: a small noise makes the lines irregular." },
  { name: "count", label: "Lanes", type: "int", default: 2, min: 1, max: 8, static: true, description: "How many veins run along it." },
  { name: "spread", label: "Spread", type: "float", default: 0.31, min: 0, max: 1, static: true, description: "The lanes' middles, evenly from −spread to spread." },
  { name: "wander", label: "Wander", type: "float", default: 0.21, min: 0, max: 1, static: true, description: "How far each wanders across the strand." },
  { name: "frequency", label: "Frequency", type: "float", default: 1.5, min: 0, static: true, description: "About how often they wander, cycles a metre." },
  { name: "frequencySpread", label: "Frequency spread", type: "float", default: 0.25, min: 0, max: 1, static: true, description: "How far each lane's frequency strays from Frequency, either way, as a share of it." },
  { name: "phaseResponse", label: "Phase response", type: "vec2", default: [20, 45], static: true, description: "How far the strand's phase moves a lane's wander, radians a unit, from and to (each lane its own)." },
  { ...seed, static: true, description: "Picks each lane's frequency, start and phase response." },
  { name: "closed", label: "Closed profile", type: "bool", default: false, static: true, description: "The profile is a loop: a lane near the seam is measured both ways round." },
  { name: "width", label: "Width", type: "float", default: 0.03, min: 0, max: 1, description: "Half a vein's solid core, in `across` units." },
  { name: "softness", label: "Softness", type: "float", default: 0.07, min: 0, max: 1, description: "How far past the core it fades." },
];
define({
  id: "strandVeins", label: "Strand Veins", group: "strand", materialx: null, output: "float", inputs: veinInputs,
  description: "Veins running along a swept strand, wandering slowly across it: a mask, 1 on a vein's core.",
  build: (i) => strandVeins(Object.fromEntries(veinInputs.map((s) => [s.name, get(i, veinInputs, s.name)])) as unknown as Parameters<typeof strandVeins>[0]),
});

const beatInputs: InputSpec[] = [
  { name: "gap", label: "Gap", type: "float", default: 0.2, min: 0, max: 1, description: "Where in the cycle the second, weaker beat falls." },
  { name: "second", label: "Second beat", type: "float", default: 0.55, min: 0, max: 1, description: "How strong the second beat is." },
  { name: "width", label: "Width", type: "float", default: 0.06, min: 0.001, max: 0.5, description: "How long the first beat lasts, in cycles." },
  { name: "secondWidth", label: "Second width", type: "float", default: 0.07, min: 0.001, max: 0.5, description: "How long the second lasts." },
];
const heartbeatInputs: InputSpec[] = [{ name: "x", label: "Cycle", type: "float", default: 0, min: 0, max: 1, description: "Where in the cycle, 0 to 1." }, ...beatInputs];
define({
  id: "heartbeat", label: "Heartbeat", group: "time", materialx: null, output: "float", inputs: heartbeatInputs,
  description: "A double beat's shape over one cycle: strong at 0, weaker a little after.",
  build: (i) => heartbeat(get(i, heartbeatInputs, "x"), Object.fromEntries(beatInputs.map((s) => [s.name, get(i, beatInputs, s.name)]))),
});
const pulseInputs: InputSpec[] = [
  { name: "distance", label: "Distance", type: "float", attribute: "age", default: 0, description: "How far along the point is from where the pulse starts (metres, or a 0 to 1 age)." },
  { name: "time", label: "Time", type: "float", default: "time", description: "The clock, seconds." },
  { name: "rate", label: "Rate", type: "float", default: 0.42, min: 0, description: "Beats a second." },
  { name: "delay", label: "Delay", type: "float", default: 1.4, description: "Cycles late per unit of distance." },
  { name: "phase", label: "Phase", type: "float", attribute: "phase", default: 0, description: "A per-point offset, in cycles." },
  ...beatInputs,
];
define({
  id: "pulseAlong", label: "Pulse Along", group: "time", materialx: null, output: "float", inputs: pulseInputs,
  description: "A heartbeat travelling out along a distance, arriving later the further it is.",
  build: (i) => pulseAlong(Object.fromEntries(pulseInputs.map((s) => [s.name, get(i, pulseInputs, s.name)])) as unknown as Parameters<typeof pulseAlong>[0]),
});

const bumpInputs: InputSpec[] = [
  { name: "height", label: "Height", type: "heightField", required: true, description: "The height in metres as a function of position, evaluated three times." },
  position(),
  { name: "normal", label: "Normal", type: "vec3", default: "normalWorld", description: "The surface's normal in the same space." },
  { name: "step", label: "Step", type: "float", default: 0.0005, min: 0, description: "The distance the slope is measured over, metres." },
];
define({
  id: "bumpFromHeight", label: "Bump", group: "surface", materialx: null, output: "normal", inputs: bumpInputs,
  description: "A normal tilted by a height measured in the world, not between pixels: holds on features thinner than a pixel.",
  build: (i) => bumpFromHeight(get<HeightField>(i, bumpInputs, "height"), { position: get(i, bumpInputs, "position"), normal: get(i, bumpInputs, "normal"), step: get(i, bumpInputs, "step") }),
});
const bumpSSInputs: InputSpec[] = [{ name: "height", label: "Height", type: "float", default: 0, description: "The height, metres, as a node." }];
define({
  id: "bumpScreenSpace", label: "Bump (screen space)", group: "surface", materialx: { node: "heighttonormal", match: "character" }, output: "normal", inputs: bumpSSInputs,
  description: "A normal bumped by a height's screen-space slope (Mikkelsen 2010): for a height given only as a node; aliases on features about a pixel wide.",
  build: (i) => bumpScreenSpace(get(i, bumpSSInputs, "height")),
});
const fadeInputs: InputSpec[] = [
  position(),
  { name: "frequency", label: "Frequency", type: "float", default: 100, min: 0, description: "How fine the detail is, cycles a metre." },
  { name: "band", label: "Fade band", type: "vec2", default: [0.25, 0.5], static: true, description: "Where it starts and finishes fading, in cycles a pixel (past 0.5 a pattern aliases)." },
  { name: "near", label: "Near", type: "float", default: 0, min: 0, description: "Distance fade starts, metres." },
  { name: "far", label: "Far", type: "float", default: 0, min: 0, description: "Distance fade ends (0: none)." },
];
define({
  id: "detailFade", label: "Detail Fade", group: "surface", materialx: null, output: "float", inputs: fadeInputs,
  description: "How much of a detail to keep, 1 to 0: less as it grows finer than the pixels can show, and with distance. Multiply a detail's strength by it.",
  build: (i) => detailFade({ position: get(i, fadeInputs, "position"), frequency: get(i, fadeInputs, "frequency"), band: get(i, fadeInputs, "band"), near: get(i, fadeInputs, "near"), far: get(i, fadeInputs, "far") }),
});

const volumeInputs: InputSpec[] = [
  position(),
  { name: "frequency", label: "Frequency", type: "float", default: 1, min: 0, description: "How many times the volume repeats a metre." },
  { ...kind },
  { name: "size", label: "Texels", type: "int", default: 64, min: 8, max: 256, static: true, description: "Texels a side." },
  { name: "period", label: "Cells", type: "int", default: 4, min: 1, max: 64, static: true, description: "Lattice cells the volume spans, a side." },
  { name: "octaves", label: "Octaves", type: "int", default: 3, min: 1, max: 12, static: true, description: "Layers, each twice as fine." },
  { name: "gain", label: "Gain", type: "float", default: 0.5, min: 0, max: 1, static: true, description: "Each layer's strength against the one before." },
  { ...seed, static: true },
  { name: "precision", label: "Precision", type: "enum", options: ["byte", "half", "float"], default: "half", static: true, description: "How texels are stored: 8 bits, 16-bit floats, or 32-bit floats (not filterable on every device)." },
];
define({
  id: "noiseVolumeNode", label: "Noise Volume", group: "volume", materialx: null, reference: "noiseVolume", output: "float", inputs: volumeInputs,
  description: "Fractal noise baked once into a tiling 3D texture and read at the position: one fetch where the noise would be dozens of hashes. Needs no UVs.",
  build: (i) => noiseVolumeNode(Object.fromEntries(volumeInputs.map((s) => [s.name, get(i, volumeInputs, s.name)]))),
});
const triInputs: InputSpec[] = [
  { name: "map", label: "Map", type: "planarMap", required: true, description: "A 2D map read at a UV." },
  position(),
  { name: "normal", label: "Normal", type: "vec3", default: "normalWorld", description: "The surface's normal in the same space." },
  { name: "frequency", label: "Frequency", type: "float", default: 1, min: 0, description: "How many times the map repeats a metre." },
  { name: "sharpness", label: "Sharpness", type: "float", default: 4, min: 1, max: 64, description: "How narrowly the three projections hand over." },
  { name: "offset", label: "Offset", type: "vec2", default: [0, 0], description: "Shifts the map's UV in every projection." },
];
define({
  id: "triplanar", label: "Triplanar", group: "volume", materialx: { node: "triplanarprojection", match: "character" }, output: "float", inputs: triInputs,
  description: "A 2D map on a surface with no UVs: three projections blended by how squarely the surface faces each.",
  build: (i) => triplanar(get<PlanarMap>(i, triInputs, "map"), { position: get(i, triInputs, "position"), normal: get(i, triInputs, "normal"), frequency: get(i, triInputs, "frequency"), sharpness: get(i, triInputs, "sharpness"), offset: get(i, triInputs, "offset") }),
});

const texture: InputSpec = { name: "texture", label: "Volume", type: "texture3d", required: true, description: "A baked noise volume (noiseVolumeTexture of bakeNoiseVolume)." };
const sampleInputs: InputSpec[] = [
  texture,
  position(),
  { name: "frequency", label: "Frequency", type: "float", default: 1, min: 0, description: "How many times the volume repeats a metre." },
];
define({
  id: "sampleNoiseVolume", label: "Sample Volume", group: "volume", materialx: null, output: "float", inputs: sampleInputs,
  description: "A baked volume read at a position: one texture fetch.",
  build: (i) => sampleNoiseVolume(get<Data3DTexture>(i, sampleInputs, "texture"), { position: get(i, sampleInputs, "position"), frequency: get(i, sampleInputs, "frequency") }),
});
const volumeBumpInputs: InputSpec[] = [
  texture,
  { name: "size", label: "Texels", type: "int", required: true, min: 1, max: 256, static: true, description: "The volume's texels a side: the slope is measured over one." },
  position(),
  { name: "normal", label: "Normal", type: "vec3", default: "normalWorld", description: "The surface's normal in the same space." },
  { name: "frequency", label: "Frequency", type: "float", default: 1, min: 0, static: true, description: "How many times the volume repeats a metre." },
  { name: "amplitude", label: "Height", type: "float", default: 0.001, min: 0, description: "How high the volume's 0 to 1 is, metres." },
];
define({
  id: "bumpFromVolume", label: "Bump from Volume", group: "surface", materialx: null, output: "normal", inputs: volumeBumpInputs,
  description: "A normal bumped by a baked volume, its slope measured over one texel in the world.",
  build: (i) => bumpFromVolume(get<Data3DTexture>(i, volumeBumpInputs, "texture"), { size: get(i, volumeBumpInputs, "size"), position: get(i, volumeBumpInputs, "position"), normal: get(i, volumeBumpInputs, "normal"), frequency: get(i, volumeBumpInputs, "frequency"), amplitude: get(i, volumeBumpInputs, "amplitude") }),
});

/** Every function, as data, in the order a palette shows them. */
export const CATALOGUE: readonly FunctionSpec[] = specs;
