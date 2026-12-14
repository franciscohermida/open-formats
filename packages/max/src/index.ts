// Typed access to open-formats-max, compiled to WebAssembly (run `pnpm build` first).
import init, { MaxDocument, maxSun as maxSunWasm } from "../pkg/open_formats_max_wasm.js";

// In Node, where fetch cannot read a local file, the WebAssembly is read from disk instead; in
// browsers, init() fetches it beside this module. A runtime that offers node:fs without the file
// (a Worker with Node compatibility) falls back to fetching. Workers are not a supported target.
function nodeWasm(path: string): { module_or_path: Uint8Array } | undefined {
  const process = (globalThis as { process?: { getBuiltinModule?: (id: string) => unknown } }).process;
  const fs = process?.getBuiltinModule?.("node:fs") as { readFileSync(path: URL): Uint8Array } | undefined;
  if (!fs) return undefined;
  try {
    return { module_or_path: fs.readFileSync(new URL(path, import.meta.url)) };
  } catch {
    return undefined;
  }
}

export { type ArchiveEntry, readArchive } from "./archive.ts";

export type Compression = "none" | "gzip" | "zstd";

export interface StreamInfo {
  /** Path in the compound file, such as `/Scene`, without a `_Compressed` suffix. */
  path: string;
  compression: Compression;
  /** Bytes in the container, before decompression. */
  storedSize: number;
  /** Bytes after decompression. */
  size: number;
  /** Whether the stream parses as a chunk tree. */
  chunked: boolean;
}

/** An external file the scene uses, from its asset table. */
export interface AssetInfo {
  /** What Max calls it: "Bitmap" for an image. */
  kind: string;
  /** The path as stored in the scene, usually absolute on the machine that saved it. */
  path: string;
  /** Where Max found the file when the scene was saved; empty when it was missing then. */
  resolved: string;
}

/**
 * An object's named properties, as MAXScript gives them: angles in degrees, percentages as
 * percentages, colours 0 to 1. A VRayMtl's `refraction_ior` and `texmap_bump_multiplier`, a
 * VRayMtlWrapper's `matteSurface` and `matte_shadows`, a VRayLight's `invisible`,
 * `lightDistribution` and `normalizeColor`, a Physical camera's `horizontal_shift`.
 */
export interface ObjectProperties {
  index: number;
  class: string;
  superClass: number;
  name: string | null;
  values: Record<string, number | boolean | [number, number, number]>;
  /** The maps in its map slots, by property name, as object numbers for `properties`. */
  maps: Record<string, number>;
  /** A map's file (a Bitmap's), as stored and as Max found it. */
  file: { path: string; resolved: string } | null;
  /** A map's placement object (its StandardUVGen: tiling, offset, angle, `mapChannel`). */
  coords: number | null;
  /**
   * A Composite map's layers, bottom first: map and mask as object numbers, whether each is on,
   * the blend mode (MAXScript's `blendMode`: 0 Normal, 5 Multiply, …), opacity 0 to 100, name.
   */
  layers: { map: number | null; mask: number | null; enabled: boolean; maskEnabled: boolean; blendMode: number; opacity: number; name: string | null }[];
}

/**
 * A material (or map) as the graph Max holds, not flattened: every material, texture map and placement under it, each
 * its own class with its properties by MAXScript name, its slots wired to other nodes by position, an object shared in
 * Max listed once. The root is `nodes[0]`. `MaterialInfo.openpbr` stays the flattened reading.
 */
export interface MaterialGraph {
  nodes: MaterialGraphNode[];
}

export interface MaterialGraphNode {
  /** Object number in the Scene stream (for `properties`). */
  index: number;
  /** The class as Max's class directory names it, the interface's name ("Physical Material", "Tiles"); empty for an object outside the directory. */
  class: string;
  /** The class as MAXScript names it (`classOf`: "PhysicalMaterial", "Bricks", "ColorCorrection"), when known. */
  scriptClass: string | null;
  /** The class id: with `superClass`, what tells classes apart (two may share a name, as "Placement" and "Output" do). */
  classId: [number, number];
  superClass: number;
  name: string | null;
  /**
   * Values by MAXScript property name, keys spelt as MAXScript spells them (`Mask`, `Diffuse`: compare without case
   * where it matters): angles in degrees, percentages as percentages, choices as the integer Max stores (a number, as
   * floats are), colours 0 to 1 as the file stores them (MAXScript shows them times 255; no colour space is applied).
   */
  params: Record<string, number | boolean | [number, number, number]>;
  /** Filled slots (maps, and sub-materials such as VRay2SidedMtl's frontMtl or VRayBlendMtl's coatMtl[1]) by property name, as positions in `nodes`. */
  maps: Record<string, number>;
  /** A Bitmap's or VRayBitmap's file, as stored and as Max found it. */
  file: { path: string; resolved: string } | null;
  /** Its placement, as a position in `nodes`: a StandardUVGen (tiling, offset, angle, `mapChannel`), or for a 3D map a StandardXYZGen. */
  coords: number | null;
  /** Its output settings (a StandardTextureOutput: `output_amount`, `rgb_level`, `RGB_Offset`, `Bump_Amount`), as a position in `nodes`. */
  output: number | null;
  /** A Composite map's layers, bottom first; map and mask as positions in `nodes`. */
  layers: { map: number | null; mask: number | null; enabled: boolean; maskEnabled: boolean; blendMode: number; opacity: number; name: string | null }[];
  /** A Multi/Sub-Object's slots in order: material id (0-based), name, on, material as a position in `nodes`. */
  slots: { id: number; name: string | null; enabled: boolean; material: number | null }[];
  /** What was not read: property names the oracle met on this class that the reader can't place or the file lacks, or a note (the class not known, an object outside the class directory). */
  unread: string[];
}

export interface ClassInfo {
  /** Position in ClassDirectory3: the chunk id of this class's objects in `Scene`. */
  index: number;
  name: string;
  classId: [number, number];
  superClassId: number;
  /** The DLL file that defines it, or null for classes built into Max. */
  dll: string | null;
  /** How many `Scene` objects belong to it. */
  objects: number;
}

export interface MaxSummary {
  streams: StreamInfo[];
  /** The `Scene` root chunk id; it varies by Max version. */
  sceneRootId: number | null;
  objectCount: number;
  objectsOutsideDirectory: number;
  classes: ClassInfo[];
  dlls: { description: string; file: string }[];
}

export interface ChunkNode {
  id: number;
  /** Offset of the header in the decompressed stream. */
  offset: number;
  headerLength: number;
  /** Total length, header included. */
  length: number;
  /** Present on containers. */
  children?: ChunkNode[];
}

export type Vec3 = [number, number, number];

export interface SceneNode {
  /** Object number in the `Scene` stream. */
  index: number;
  name: string;
  /** Object number of the parent node, or null for a top-level node. */
  parent: number | null;
  /** The node's layer, display and render settings, and its place in a group. */
  display: NodeDisplay;
  /** Euler XYZ rotation in radians. Null when the controllers are not ones we evaluate yet. */
  /** `matrix` is the whole transform: rows for the local x, y and z axes, then the position (row vectors, as Max). */
  transform: { position: Vec3; rotation: Vec3; scale: Vec3; matrix: [Vec3, Vec3, Vec3, Vec3] } | null;
  /**
   * Where the geometry sits relative to the node (its pivot offset). The rotation is a quaternion
   * x y z w as Max stores it, which turns the other way from three.js's: negate x, y and z.
   */
  objectOffset: { position: Vec3; rotation: [number, number, number, number]; scale: Vec3 };
  /**
   * When the base object is a Box, Sphere, Cylinder or Plane: its settings, in the shape
   * `@open-formats/three-modifiers`' `Primitive` takes (`ModifierStack.fromPrimitive` builds the
   * same mesh the reader does).
   */
  primitive: { type: "box" | "sphere" | "cylinder" | "plane"; [setting: string]: number | boolean | string } | null;
  /** What the node shows before modifiers: its object, or the base of its modifier stack. */
  object: { index: number; class: string | null } | null;
  /**
   * The modifier stack, top first, and whether each is applied to the geometry. `reason` says why
   * one was not applied, or, for one that was, what it left out (a UVW Map passes the geometry
   * through without rebuilding its UVs).
   */
  modifiers: { index: number; class: string | null; applied: boolean; reason: string | null }[];
  /** The node's material. `read` is false for material classes not read yet. */
  material: MaterialInfo | null;
  /** Present when the node is a light the reader knows. It shines along its local −Z axis. */
  light: LightInfo | null;
  /** Present when the node is a camera the reader knows. It looks along its local −Z axis, Y up. */
  camera: CameraInfo | null;
  /** Present when the node is a Sun Positioner. */
  sun: SunInfo | null;
  /** Present when the reader can decode the node's geometry. `kind` is "Editable Poly", "Editable Mesh" or a primitive's class. */
  geometry: { kind: string; source: number; vertices: number; polygons: number } | null;
  /** For a shape that makes no mesh: each spline stepped into points (x, y, z, … in the object's space). */
  lines: { closed: boolean; points: number[] }[] | null;
}

/** Max's Object Properties > Rendering Control, on a node or a layer. */
export interface RenderFlags {
  renderable: boolean;
  visibleToCamera: boolean;
  /** Visible to reflection and refraction. */
  visibleToReflections: boolean;
  castShadows: boolean;
  receiveShadows: boolean;
}

/**
 * A node's organisation. The values are the node's own; `byLayer` says which follow its layer
 * (Object Properties' "By Layer" buttons), and `resolved` is what Max shows once the layer is
 * taken into account: a hidden or frozen layer, or one inside such a layer, hides or freezes its
 * nodes whatever their own settings.
 */
export interface NodeDisplay {
  /** Object number of the node's layer, as `organisation().layers` lists it. */
  layer: number | null;
  hidden: boolean;
  frozen: boolean;
  /** Wire colour, 0 to 255. */
  wireColor: Vec3;
  /** X-Ray. */
  seeThrough: boolean;
  /** Display as Box. */
  boxMode: boolean;
  render: RenderFlags;
  byLayer: { display: boolean; render: boolean; color: boolean };
  /**
   * A group is a Dummy node, the head, with its members as children. `open` when the group is
   * opened, so its members are picked one by one. A group inside another is a head whose parent
   * is the outer head.
   */
  group: { role: "head" | "member"; open: boolean } | null;
  resolved: { hidden: boolean; frozen: boolean; wireColor: Vec3; render: RenderFlags };
}

export interface LayerInfo {
  /** Object number in the `Scene` stream. */
  index: number;
  name: string;
  /** Object number of the parent layer. */
  parent: number | null;
  hidden: boolean;
  frozen: boolean;
  wireColor: Vec3;
  render: RenderFlags;
}

/** A file's System Unit Setup (`MaxFile.units()`). */
export interface SystemUnit {
  type: "in" | "ft" | "mi" | "mm" | "cm" | "m" | "km";
  scale: number;
  metres: number;
}

/** From `MaxFile.organisation()`. */
export interface SceneOrganisation {
  /** In the Layer Explorer's order, the default layer "0" first. */
  layers: LayerInfo[];
  /** The layer new objects go on. */
  currentLayer: number | null;
  /** Named selection sets, with their nodes' object numbers. */
  selectionSets: { name: string; nodes: number[] }[];
}

/** A node's modifier stack, from `MaxFile.stack()`. */
export interface NodeStack<M = { type: string }> {
  /**
   * The geometry under the editable part of the stack, whole (smoothing groups, material ids,
   * every map channel), as bytes three-modifiers' `ModifierStack.fromMesh` reads: the object, or,
   * when the stack holds a modifier that has no settings form (Edit Poly, a shape's Extrude or
   * Lathe), the result of the topmost such one.
   */
  base: Uint8Array;
  /** Top of the stack first, as Max lists it. */
  modifiers: StackModifier<M>[];
  /**
   * The sub-object selection the base passes up (an Edit Poly left at a level), as three-modifiers'
   * `ModifierStack.setBaseSelection` takes it; `null` at object level. The modifiers above act on it.
   */
  selection: {
    level: "vertex" | "edge" | "border" | "polygon" | "element";
    vertex?: number[];
    edge?: number[];
    polygon?: number[];
    soft?: { falloff: number; pinch: number; bubble: number; edgeDistance?: number | null } | null;
  } | null;
}

export interface StackModifier<M = { type: string }> {
  /** Object number of the modifier, for `properties()`. */
  index: number;
  class: string;
  /** Whether the reader applies it; `reason` says why not, or what an applied one leaves out. */
  applied: boolean;
  reason: string | null;
  /**
   * Its settings in three-modifiers' shape, every one written out, angles in degrees. Null when it
   * is in the base, leaves the geometry alone here (Unwrap UVW, Smooth), or cannot be read.
   */
  modifier: M | null;
  /** Already part of `base`. */
  inBase: boolean;
}

export interface LightInfo {
  class: string;
  kind: "point" | "spot" | "directional" | "rect" | "disc" | "dome" | "mesh" | "ies";
  on: boolean;
  /** Linear 0 to 1. */
  color: Vec3;
  /** The light's own multiplier, in its own units. */
  intensity: number;
  /**
   * A VRayLight's units for `intensity` (its `normalizeColor`): 0 image, 1 luminous power (lm), 2
   * luminance (lm/m²/sr), 3 radiant power (W), 4 radiance (W/m²/sr). Null for other lights.
   * A photometric light's: 5 lumens, 6 candelas, 7 lux at a distance.
   */
  units: number | null;
  /** For a photometric light in lux at a distance (units 7), the distance. */
  distance: number | null;
  /** A rectangle's full length (local Y) and width (local X); a disc's or sphere's radius twice. */
  size: [number, number] | null;
  /** A spot's hotspot and falloff, full cone angles in radians. */
  cone: [number, number] | null;
}

/** A place, a date and a local time, as a Sun Positioner keeps them (and as `maxSun` takes them). */
export interface SunTime {
  /** Degrees, north positive. */
  latitude: number;
  /** Degrees, east positive. */
  longitude: number;
  /** Hours from UTC, east positive. */
  timeZone: number;
  /** Off, on all year, or on between two dates (each [month, day]; a range may wrap the year). */
  daylightSaving: { kind: "off" } | { kind: "always" } | { kind: "between"; start: [number, number]; end: [number, number] };
  /** [year, month, day]. */
  date: [number, number, number];
  /** [hours, minutes], local. */
  time: [number, number];
}

/**
 * A Sun Positioner: where Max puts the sun. `direction` points toward the sun in the positioner's own space (Max's,
 * Z up), a unit vector: worked out from `time` as Max works it out (`maxSun`; over dates through 2026, 0.28° from
 * Max at the median and 0.40° at worst), or from `manualPosition` when `manual`
 * (overhead when that is the compass itself, 0, 0, 0).
 * North is +Y turned `north` degrees clockwise; `azimuth` is clockwise from north, `altitude` above the horizon,
 * both in degrees, as Max shows them.
 */
export interface SunInfo {
  manual: boolean;
  time: SunTime;
  manualPosition: Vec3;
  north: number;
  /** How far from the compass the sun is drawn, and the compass's radius, in scene units. */
  distance: number;
  compassRadius: number;
  direction: Vec3;
  azimuth: number;
  altitude: number;
}

/** The Physical Sun & Sky environment's settings, as Max keeps them. */
export interface PhysicalSunSkyInfo {
  /** The node index of the Sun Positioner it takes its sun from, when one is picked. */
  sunNode: number | null;
  globalIntensity: number;
  haze: number;
  sunEnabled: boolean;
  sunDiscIntensity: number;
  sunGlowIntensity: number;
  /** The sun disc's size, 1 for the real sun's. */
  sunDiscScale: number;
  skyIntensity: number;
  /** Linear 0 to 1, as Max keeps them. */
  nightColor: Vec3;
  nightIntensity: number;
  /** Degrees. */
  horizonHeight: number;
  horizonBlur: number;
  groundColor: Vec3;
  saturation: number;
  tint: Vec3;
  /** 0 automatic, 1 Perez all-weather (with the two illuminances, lux), 2 CIE. */
  illuminanceModel: number;
  perezDiffuseHorizontal: number;
  perezDirectNormal: number;
}

/** The scene's environment. */
export interface EnvironmentInfo {
  /** When the environment map is a Physical Sun & Sky (whether Environment's Use Map is on is not read yet). */
  physicalSunSky: PhysicalSunSkyInfo | null;
}

/**
 * Where Max's Sun Positioner puts the sun for a place, date and time, and a north in degrees: its azimuth and
 * altitude in degrees, and the direction toward it in the positioner's own space (Z up; the world's when it is not
 * turned). Max's sun, not the real one: see `SunInfo`. A field out of range throws. Call after `loadMax()`.
 */
export function maxSun(time: SunTime, north = 0): { azimuth: number; altitude: number; direction: Vec3 } {
  return JSON.parse(maxSunWasm(JSON.stringify(time), north)) as { azimuth: number; altitude: number; direction: Vec3 };
}

export interface CameraInfo {
  class: string;
  /** Horizontal field of view, radians. */
  fov: number;
  focalLengthMm: number | null;
  filmWidthMm: number | null;
  /** Near and far clipping planes, when the camera clips. */
  clip: [number, number] | null;
}

/** A texture map wired into a material: its file and placement. */
export interface TextureInfo {
  name: string | null;
  class: string;
  path: string | null;
  resolved: string | null;
  tiling: [number, number];
  offset: [number, number];
  angle: number;
  channel: number;
  /** How strongly the material uses it, 1 at full strength (V-Ray's map multiplier, a Physical Material's bump amount). */
  amount: number;
}

/**
 * A material as OpenPBR 1.1's inputs, under the names MuTracer's `OpenPBRMaterial` gives them. Max's OpenPBR
 * Material reads one for one; Physical Material, VRayMtl and Standard are mapped onto it. Colours are as Max shows
 * them; `emissionLuminance` is in nits with Max's weight folded in;
 * `thinFilmThickness` in micrometres. `maps` holds what is wired in, by OpenPBR's input name in snake case
 * (`base_color`, `specular_roughness`, `geometry_normal`), plus `geometry_bump`, `geometry_coat_bump`,
 * `displacement`, and `specular_glossiness` for a map of one minus roughness (V-Ray's glossiness, a Physical
 * Material's inverted roughness). A normal map in a bump slot is under `geometry_normal`.
 */
export interface OpenPbrInfo {
  baseWeight: number;
  baseColor: Vec3;
  baseMetalness: number;
  baseDiffuseRoughness: number;
  specularWeight: number;
  specularColor: Vec3;
  specularRoughness: number;
  specularRoughnessAnisotropy: number;
  specularIor: number;
  transmissionWeight: number;
  transmissionColor: Vec3;
  transmissionDepth: number;
  transmissionScatter: Vec3;
  transmissionScatterAnisotropy: number;
  transmissionDispersionScale: number;
  transmissionDispersionAbbeNumber: number;
  subsurfaceWeight: number;
  subsurfaceColor: Vec3;
  subsurfaceRadius: number;
  subsurfaceRadiusScale: Vec3;
  subsurfaceScatterAnisotropy: number;
  coatWeight: number;
  coatColor: Vec3;
  coatRoughness: number;
  coatRoughnessAnisotropy: number;
  coatIor: number;
  coatDarkening: number;
  fuzzWeight: number;
  fuzzColor: Vec3;
  fuzzRoughness: number;
  emissionColor: Vec3;
  emissionLuminance: number;
  thinFilmWeight: number;
  thinFilmThickness: number;
  thinFilmIor: number;
  geometryOpacity: number;
  geometryThinWalled: boolean;
  maps: Record<string, TextureInfo>;
}

export interface MaterialInfo {
  /** The whole material as OpenPBR's inputs, for a class the reader reads. */
  openpbr: OpenPbrInfo | null;
  /** Object number in the Scene stream; nodes sharing a material share this. */
  index: number;
  name: string | null;
  class: string;
  read: boolean;
  /** For a material that shows another (VRay2SidedMtl, VRayBlendMtl…), that one's class; the values are its. */
  shownAs: string | null;
  /** Base colour times base weight, linear 0 to 1. */
  color: Vec3;
  roughness: number;
  metalness: number;
  opacity: number;
  emissive: Vec3;
  /**
   * The base colour map and its file: as the scene names it, and where Max found it when saving
   * (null if it did not). The file may come from a Bitmap under the map (a Color Correction over a
   * Bitmap names the Bitmap's file).
   */
  colorMap: {
    name: string | null;
    class: string;
    path: string | null;
    resolved: string | null;
    /** How often the image repeats across U and V, how far it is moved, and its turn in radians. */
    tiling: [number, number];
    offset: [number, number];
    angle: number;
    /** The map channel it reads (1 the UVs; others are in `mesh().channels`). */
    channel: number;
  } | null;
  /**
   * A Multi/Sub-Object's slots. A face takes the slot whose `id` is its material id; ids that
   * match none wrap around the slots, as in Max.
   */
  slots: { id: number; name: string | null; enabled: boolean; material: MaterialInfo | null }[];
}

/** The material a face with this material id shows: the material itself unless it has slots. */
export function materialForId(material: MaterialInfo, id: number): MaterialInfo | null {
  if (!material.slots.length) return material;
  const slot = material.slots.find((s) => s.id === id) ?? material.slots[id % material.slots.length];
  return slot?.enabled ? slot.material : null;
}

let ready: Promise<unknown> | undefined;

/** Loads the WebAssembly module once. */
export function loadMax(): Promise<unknown> {
  ready ??= init(nodeWasm("../pkg/open_formats_max_wasm_bg.wasm"));
  return ready;
}

export class MaxFile {
  readonly summary: MaxSummary;
  readonly #doc: MaxDocument;

  private constructor(doc: MaxDocument) {
    this.#doc = doc;
    this.summary = JSON.parse(doc.summary()) as MaxSummary;
  }

  static async open(bytes: Uint8Array): Promise<MaxFile> {
    await loadMax();
    return new MaxFile(MaxDocument.open(bytes));
  }

  chunks(stream: string): ChunkNode[] {
    return JSON.parse(this.#doc.chunks(stream)) as ChunkNode[];
  }

  nodes(): SceneNode[] {
    return JSON.parse(this.#doc.nodes()) as SceneNode[];
  }

  /**
   * The file's System Unit Setup: what one unit is. `type` is the unit Max shows (in, ft, mi, mm, cm, m, km), `scale`
   * how many of it one unit is (1 unless the setup scales it), `metres` per unit (the two together; 0.0254 for
   * inches). `null` when the file keeps none, which Max reads as inches.
   */
  units(): SystemUnit | null {
    return JSON.parse(this.#doc.units()) as SystemUnit | null;
  }

  /** The scene's environment: a Physical Sun & Sky's settings, when that is its map. */
  environment(): EnvironmentInfo {
    return JSON.parse(this.#doc.environment()) as EnvironmentInfo;
  }

  /** The scene's layers, current layer and named selection sets. Each node's own are in `nodes()`' `display`. */
  organisation(): SceneOrganisation {
    return JSON.parse(this.#doc.organisation()) as SceneOrganisation;
  }

  /** Every external file the scene uses: its maps, and other kinds Max tracks. */
  assets(): AssetInfo[] {
    return JSON.parse(this.#doc.assets()) as AssetInfo[];
  }

  /**
   * The scene as glTF 2.0 (`.glb`), what the reader draws: nodes with their transforms (Y up),
   * meshes with every UV channel, physically based materials whose maps are named by file (put
   * the maps beside the .glb), cameras, and point, spot and directional lights.
   */
  toGlb(): Uint8Array {
    return this.#doc.glb();
  }

  /**
   * Every named property of an object (a node's `object.index`, a `material.index`, or a map
   * number from another object's `maps`), by the names MAXScript uses, or null for a class not
   * read yet. Checked against MAXScript on every oracle scene, booleans included.
   */
  properties(index: number): ObjectProperties | null {
    return JSON.parse(this.#doc.properties(index)) as ObjectProperties | null;
  }

  /** The graph under a material or map (a `MaterialInfo`'s `index`), every node its own class: see `MaterialGraph`. */
  materialGraph(index: number): MaterialGraph | null {
    return JSON.parse(this.#doc.materialGraph(index)) as MaterialGraph | null;
  }

  /** The shape a node's object is, whatever its modifiers make of it: `ModifierStack.fromShape` takes it. `null` for an object that is no shape. */
  shape<S = unknown>(node: number): S | null {
    const json = this.#doc.shape(node);
    return json ? (JSON.parse(json) as S) : null;
  }

  /**
   * A node's modifier stack as an editor holds it, in the object's own space. Run `base` through
   * every modifier, bottom first, that is not `inBase`, is `applied` and has a `modifier`, and you
   * get exactly what `mesh()` gives.
   * `M` is the modifier type to read `modifier` as: three-modifiers' `Modifier`.
   */
  stack<M extends { type: string } = { type: string }>(node: number): NodeStack<M> {
    const stack = this.#doc.stack(node);
    try {
      return { base: stack.base, modifiers: JSON.parse(stack.modifiers) as StackModifier<M>[], selection: JSON.parse(stack.selection) };
    } finally {
      stack.free();
    }
  }

  /**
   * A node's geometry with its modifiers applied, in the object's own space: x y z per vertex,
   * u v per vertex (map channel 1, when the object has one, and each further channel in
   * `channels`), triangles, and polygon borders. Vertices are split wherever a corner has its own
   * UV in any channel. Triangles are sorted by material id; `groups` gives each id's run of them.
   */
  mesh(node: number): {
    positions: Float32Array;
    /** x y z per vertex, from the smoothing groups. */
    normals: Float32Array;
    uvs: Float32Array | null;
    /** Map channels 2 and up (a Bitmap's `mapChannel`), u v per vertex. */
    channels: { channel: number; uvs: Float32Array }[];
    triangles: Uint32Array;
    edges: Uint32Array;
    groups: { start: number; count: number; materialId: number }[];
  } {
    const geometry = this.#doc.geometry(node);
    try {
      const uvs = geometry.uvs;
      const flat = geometry.groups;
      const groups = [];
      for (let i = 0; i + 2 < flat.length; i += 3) groups.push({ start: flat[i]!, count: flat[i + 1]!, materialId: flat[i + 2]! });
      const numbers = geometry.channel_numbers;
      const all = geometry.channel_uvs;
      const per = geometry.positions.length / 3 * 2;
      const channels = Array.from(numbers, (channel, k) => ({ channel, uvs: all.subarray(k * per, (k + 1) * per) }));
      return { positions: geometry.positions, normals: geometry.normals, uvs: uvs.length ? uvs : null, channels, triangles: geometry.triangles, edges: geometry.edges, groups };
    } finally {
      geometry.free();
    }
  }

  bytes(stream: string, start: number, end: number): Uint8Array {
    return this.#doc.bytes(stream, start, end);
  }

  free(): void {
    this.#doc.free();
  }
}
