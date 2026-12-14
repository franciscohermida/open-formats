// Load 3ds Max scene files into three.js.
//
//   const loader = new MAXLoader();
//   const scene = await loader.loadAsync("scene.max");
//
// The reader is open-formats-max compiled to WebAssembly. What it can draw today: node hierarchy
// and constant transforms; Editable Poly and Editable Mesh geometry with Max's own triangulation
// and smoothing groups; Box, Sphere, Cylinder and Plane rebuilt from their parameters; Bend and
// TurboSmooth applied, and modifiers that leave the vertices alone passed through; UVs; Physical
// Material, VRayMtl and VRayLightMtl as MeshPhysicalMaterials with their base colour map (given a
// resolveTexture), Multi/Sub-Object by face material id, and V-Ray's wrapper materials as the
// material they wrap. Each object's userData says what it is and what was left out.
//
// The shape follows three.js's own loaders (Loader, load/parse, a Group back), so it can be
// proposed to three.js's examples once the reader is stable, as Rhino3dmLoader was for .3dm.
import { type CameraInfo, type LightInfo, type MaterialInfo, materialForId, MaxFile, type TextureInfo, type NodeDisplay, type SceneNode, type SceneOrganisation } from "@open-formats/max";
import {
  BufferAttribute,
  DirectionalLight,
  HemisphereLight,
  PerspectiveCamera,
  PointLight,
  RectAreaLight,
  SpotLight,
  BufferGeometry,
  Color,
  FileLoader,
  Group,
  Line,
  LineBasicMaterial,
  LineLoop,
  LineSegments,
  Loader,
  type LoadingManager,
  DoubleSide,
  type Material,
  Mesh,
  MeshPhysicalMaterial,
  MeshStandardMaterial,
  Object3D,
  RepeatWrapping,
  SRGBColorSpace,
  type Texture,
  TextureLoader,
} from "three";

export { type MapFile, MapFinder } from "./maps.ts";

export interface MAXLoaderOptions {
  /**
   * 3ds Max is Z-up and three.js is Y-up. "y" (the default) turns the scene so it stands up in
   * three.js; "z" keeps Max's axes.
   */
  up?: "y" | "z";
  /**
   * Draw each polygon's border as lines, so quads read as quads. A number draws them only on
   * meshes with at most that many polygons, where lines still help rather than cover the surface.
   */
  polygonEdges?: boolean | number;
  /**
   * Material for every surface, in place of the scene's own. Without it, the materials the reader
   * reads become MeshPhysicalMaterials and anything else gets `fallbackMaterial`.
   */
  material?: Material;
  /** For nodes without a material, or with one the reader does not read yet. */
  fallbackMaterial?: Material;
  edgeMaterial?: LineBasicMaterial;
  /**
   * Where to fetch a texture map's image. A .max file names images by their path on the machine
   * that saved it (`map.path`, and `map.resolved` where Max found it), which a browser cannot
   * open, so the app maps them to URLs. Return undefined to leave a map out.
   */
  resolveTexture?: (map: { name: string | null; class?: string; path: string | null; resolved: string | null }) => string | undefined;
  /**
   * Add the scene's lights as three.js lights (default true). Their brightness is the light's own
   * multiplier times `lightScale`: Max's units do not carry over to three.js's, so a scene usually
   * needs one number tuned by eye.
   */
  lights?: boolean;
  lightScale?: number;
  /**
   * Add the scene's cameras as PerspectiveCameras (default true), named after their nodes. Each
   * keeps Max's horizontal field of view through its film gauge, whatever the viewport's aspect.
   */
  cameras?: boolean;
  /**
   * Show nodes Max hides, on their own or through their layer (default false: they load with
   * `visible` false, as Max shows the scene). Either way each keeps its settings in
   * `userData.maxDisplay`.
   */
  showHidden?: boolean;
}

/** What the root group carries in `userData`: the scene's layers, current layer and selection sets. */
export interface MAXSceneData {
  maxOrganisation: SceneOrganisation;
}

/** What a node of the result carries in `userData`. */
export interface MAXNodeData {
  /** Object number of the node in the file's Scene stream. */
  maxIndex: number;
  /** The base object's class, such as "Editable Poly" or "Box". */
  maxClass: string | null;
  /** Modifiers on the node, top first, and whether each is applied to the geometry. */
  maxModifiers: { class: string; applied: boolean; reason: string | null }[];
  /** Whether its geometry is drawn. */
  maxDrawn: boolean;
  /** Its layer, display and render settings, and its place in a group. */
  maxDisplay: NodeDisplay;
  /** Its layer's name. */
  maxLayer: string | null;
}

export class MAXLoader extends Loader<Group> {
  options: MAXLoaderOptions;

  constructor(manager?: LoadingManager, options: MAXLoaderOptions = {}) {
    super(manager);
    this.options = options;
  }

  load(url: string, onLoad: (group: Group) => void, onProgress?: (event: ProgressEvent) => void, onError?: (error: unknown) => void): void {
    const loader = new FileLoader(this.manager);
    loader.setPath(this.path);
    loader.setResponseType("arraybuffer");
    loader.setRequestHeader(this.requestHeader);
    loader.setWithCredentials(this.withCredentials);
    loader.load(
      url,
      (buffer) =>
        this.parse(buffer as ArrayBuffer)
          .then(onLoad)
          .catch((error) => {
            if (onError) onError(error);
            else console.error(error);
            this.manager.itemError(url);
          }),
      onProgress,
      onError,
    );
  }

  /** Reads a whole .max file. */
  async parse(buffer: ArrayBuffer | Uint8Array): Promise<Group> {
    const file = await MaxFile.open(buffer instanceof Uint8Array ? buffer : new Uint8Array(buffer));
    try {
      return buildScene(file, this.options);
    } finally {
      file.free();
    }
  }
}

/**
 * Builds a three.js group from a file that is already open. Each node becomes an Object3D named
 * after it, under its parent; drawn geometry hangs under the node inside a group that applies the
 * node's object offset (pivot).
 */
export function buildScene(file: MaxFile, options: MAXLoaderOptions = {}): Group {
  const root = new Group();
  root.name = "3ds Max scene";
  if ((options.up ?? "y") === "y") root.rotation.x = -Math.PI / 2;
  const fallback = options.fallbackMaterial ?? new MeshStandardMaterial({ color: 0xc4ccd6, flatShading: true });
  const edgeMaterial = options.edgeMaterial ?? new LineBasicMaterial({ color: 0x1d2b3a });
  // One three.js material per Max material, shared by the nodes (and slots) that share it.
  const materials = new Map<number, Material>();
  const single = (info: MaterialInfo | null): Material => {
    if (!info?.read || info.slots.length) return fallback;
    let material = materials.get(info.index);
    if (!material) {
      material = physicalMaterial(info, options.resolveTexture);
      materials.set(info.index, material);
    }
    return material;
  };
  // A node's material for each material id its faces use: one material, or one per group when
  // the node's material is a Multi/Sub-Object.
  const materialsFor = (node: SceneNode, ids: number[]): Material[] => {
    if (options.material) return ids.map(() => options.material!);
    const info = node.material;
    return ids.map((id) => single(info ? materialForId(info, id) : null));
  };

  const organisation = file.organisation();
  root.userData = { maxOrganisation: organisation } satisfies MAXSceneData;
  const layerNames = new Map(organisation.layers.map((l) => [l.index, l.name]));
  // Instances share their geometry: nodes that show the same object under the same modifiers.
  const geometries = new Map<string, BufferGeometry>();
  const nodes = file.nodes();
  const objects = new Map<number, Object3D>();
  for (const node of nodes) {
    const object = new Object3D();
    object.name = node.name;
    if (node.transform) {
      // The reader's own matrix (rows x, y, z, then the position, for row vectors), which holds what
      // position, rotation and scale cannot: a scale along turned axes, or a mirroring.
      const [x, y, z, t] = node.transform.matrix;
      object.matrix.set(x[0], y[0], z[0], t[0], x[1], y[1], z[1], t[1], x[2], y[2], z[2], t[2], 0, 0, 0, 1);
      object.matrix.decompose(object.position, object.quaternion, object.scale);
      object.matrixAutoUpdate = false;
    }
    object.userData = { ...nodeData(node), maxLayer: node.display.layer === null ? null : (layerNames.get(node.display.layer) ?? null) } satisfies MAXNodeData;
    if (node.display.resolved.hidden && !options.showHidden) object.visible = false;
    if (node.light && (options.lights ?? true)) object.add(lightFor(node.light, options.lightScale ?? 1));
    if (node.camera && (options.cameras ?? true)) object.add(cameraFor(node.name, node.camera));
    if (node.geometry) {
      const edges = options.polygonEdges;
      const drawEdges = edges === true || (typeof edges === "number" && node.geometry.polygons <= edges);
      object.add(geometryFor(file, node, materialsFor, geometries, drawEdges ? edgeMaterial : undefined));
    } else if (node.lines?.length) {
      object.add(linesFor(node));
    }
    objects.set(node.index, object);
  }
  for (const node of nodes) {
    const parent = node.parent === null ? undefined : objects.get(node.parent);
    (parent ?? root).add(objects.get(node.index)!);
  }
  return root;
}

/** How shapes that make no mesh are drawn. */
const splineMaterial = new LineBasicMaterial({ color: 0x3a6ea5 });

/** A shape that makes no mesh, drawn as its splines under the node's object offset. */
function linesFor(node: SceneNode): Object3D {
  const offset = new Group();
  offset.name = `${node.name} splines`;
  offset.position.fromArray(node.objectOffset.position);
  const [x, y, z, w] = node.objectOffset.rotation;
  offset.quaternion.set(-x, -y, -z, w);
  offset.scale.fromArray(node.objectOffset.scale);
  for (const spline of node.lines ?? []) {
    const geometry = new BufferGeometry();
    geometry.setAttribute("position", new BufferAttribute(new Float32Array(spline.points), 3));
    const line = spline.closed ? new LineLoop(geometry, splineMaterial) : new Line(geometry, splineMaterial);
    line.name = node.name;
    line.userData.maxIndex = node.index;
    offset.add(line);
  }
  return offset;
}

/**
 * A three.js light for a Max light. Max lights shine along their local −Z axis, which is where
 * three.js points spot, directional and area lights by default once their target hangs below
 * them at (0, 0, −1).
 */
function lightFor(info: LightInfo, scale: number): Object3D {
  const color = new Color().setRGB(...info.color);
  const intensity = info.on ? info.intensity * scale : 0;
  const aimDown = (light: SpotLight | DirectionalLight) => {
    light.target.position.set(0, 0, -1);
    light.add(light.target);
    return light;
  };
  let light: Object3D;
  switch (info.kind) {
    case "spot": {
      const [hotspot, falloff] = info.cone ?? [Math.PI / 4, Math.PI / 3];
      light = aimDown(new SpotLight(color, intensity, 0, falloff / 2, 1 - hotspot / falloff, 2));
      break;
    }
    case "directional":
      light = aimDown(new DirectionalLight(color, intensity));
      break;
    case "rect": {
      const [length, width] = info.size ?? [1, 1];
      light = new RectAreaLight(color, intensity, width, length);
      break;
    }
    case "dome":
      light = new HemisphereLight(color, 0x000000, intensity);
      break;
    default:
      light = new PointLight(color, intensity, 0, 2);
  }
  light.name = `${info.class} light`;
  light.userData = { maxLight: info };
  return light;
}

/** A PerspectiveCamera that keeps Max's horizontal field of view at any aspect. */
function cameraFor(name: string, info: CameraInfo): PerspectiveCamera {
  const camera = new PerspectiveCamera();
  camera.name = name;
  camera.filmGauge = info.filmWidthMm ?? 36;
  camera.setFocalLength(camera.filmGauge / (2 * Math.tan(info.fov / 2)));
  if (info.clip) [camera.near, camera.far] = info.clip;
  camera.userData = { maxCamera: info };
  return camera;
}

function nodeData(node: SceneNode): Omit<MAXNodeData, "maxLayer"> {
  return {
    maxIndex: node.index,
    maxClass: node.object?.class ?? null,
    maxModifiers: node.modifiers.map((m) => ({ class: m.class ?? "modifier", applied: m.applied, reason: m.reason })),
    maxDrawn: Boolean(node.geometry),
    maxDisplay: node.display,
  };
}

// Which three.js map holds each OpenPBR input, and whether its numbers are colours.
const OPENPBR_MAPS: Record<string, [keyof MeshPhysicalMaterial & string, boolean]> = {
  base_color: ["map", true],
  base_metalness: ["metalnessMap", false],
  specular_roughness: ["roughnessMap", false],
  specular_glossiness: ["roughnessMap", false],
  specular_color: ["specularColorMap", true],
  specular_weight: ["specularIntensityMap", false],
  transmission_weight: ["transmissionMap", false],
  coat_weight: ["clearcoatMap", false],
  coat_roughness: ["clearcoatRoughnessMap", false],
  fuzz_color: ["sheenColorMap", true],
  fuzz_roughness: ["sheenRoughnessMap", false],
  thin_film_thickness: ["iridescenceThicknessMap", false],
  emission_color: ["emissiveMap", true],
  geometry_bump: ["bumpMap", false],
  geometry_normal: ["normalMap", false],
  geometry_opacity: ["alphaMap", false],
};

// Maps three.js reads from another channel than the image's grey: alpha for these two.
const ALPHA_MAPS = new Set(["specular_weight", "fuzz_roughness"]);

/** The image with its pixels changed in place of the original, where a canvas can be had. */
function repainted(texture: Texture, change: (pixels: Uint8ClampedArray) => void): void {
  const image = texture.image as (CanvasImageSource & { width: number; height: number }) | null;
  if (!image || typeof document === "undefined") return;
  const canvas = document.createElement("canvas");
  canvas.width = image.width;
  canvas.height = image.height;
  const context = canvas.getContext("2d", { willReadFrequently: true });
  if (!context) return;
  context.drawImage(image, 0, 0);
  try {
    const pixels = context.getImageData(0, 0, canvas.width, canvas.height);
    change(pixels.data);
    context.putImageData(pixels, 0, 0);
  } catch {
    // An image from elsewhere can't be read back; it stays as it is.
    return;
  }
  texture.image = canvas;
  texture.needsUpdate = true;
}

/** A colour as Max shows it, as the linear numbers MuTracer takes. */
const linear = (c: readonly [number, number, number]): [number, number, number] => {
  const out = new Color().setRGB(c[0], c[1], c[2], SRGBColorSpace);
  return [out.r, out.g, out.b];
};

/**
 * What a material reads as. Max's colour swatches are taken as sRGB (an assumption: Max 2024 and later manage colour
 * through OCIO, which this does not read yet). A map is drawn when `resolveTexture` gives a URL for its file. Every
 * OpenPBR input three.js has a place for goes there; `userData.mutracerOpenPBR`
 * holds the rest in the form MuTracer's `THREESync` reads, so a path tracer sees the whole material, and
 * `userData.maxOpenPBR` the description as read.
 */
function physicalMaterial(info: MaterialInfo, resolveTexture?: MAXLoaderOptions["resolveTexture"]): Material {
  const p = info.openpbr;
  const material = new MeshPhysicalMaterial({
    color: new Color().setRGB(...info.color, SRGBColorSpace),
    roughness: info.roughness,
    metalness: info.metalness,
    opacity: info.opacity,
    transparent: info.opacity < 1,
    emissive: new Color().setRGB(...info.emissive, SRGBColorSpace),
  });
  material.name = info.name ?? "";
  material.userData = { maxIndex: info.index, maxClass: info.class, maxShownAs: info.shownAs, maxColorMap: info.colorMap, maxOpenPBR: p };
  if (p) {
    const base = p.baseColor.map((c) => c * p.baseWeight) as [number, number, number];
    material.color.setRGB(...base, SRGBColorSpace);
    material.metalness = p.baseMetalness;
    material.roughness = p.specularRoughness;
    material.ior = Math.min(Math.max(p.specularIor, 1), 2.333);
    material.specularIntensity = p.specularWeight;
    material.specularColor.setRGB(...p.specularColor, SRGBColorSpace);
    material.anisotropy = p.specularRoughnessAnisotropy;
    material.transmission = p.transmissionWeight;
    material.thickness = p.geometryThinWalled ? 0 : p.transmissionDepth;
    // MuTracer reads the transmission colour from here whatever the depth; three.js only uses it over a distance.
    material.attenuationColor.setRGB(...p.transmissionColor, SRGBColorSpace);
    if (p.transmissionDepth > 0) material.attenuationDistance = p.transmissionDepth;
    // three.js tints what comes through by the base colour, which OpenPBR leaves out of transmission. So toward
    // the transmission colour with no depth to carry it, toward white with one.
    if (p.transmissionWeight > 0) {
      const through = new Color(1, 1, 1);
      if (p.transmissionDepth <= 0) through.setRGB(...p.transmissionColor, SRGBColorSpace);
      material.color.lerp(through, p.transmissionWeight);
    }
    material.clearcoat = p.coatWeight;
    material.clearcoatRoughness = p.coatRoughness;
    material.sheen = p.fuzzWeight;
    material.sheenColor.setRGB(...p.fuzzColor, SRGBColorSpace);
    material.sheenRoughness = p.fuzzRoughness;
    material.iridescence = p.thinFilmWeight;
    material.iridescenceIOR = Math.min(Math.max(p.thinFilmIor, 1), 2.333);
    const nanometres = p.thinFilmThickness * 1000;
    // A thickness map scales the thickness, so it runs from none up to it.
    material.iridescenceThicknessRange = ["thin_film_thickness" in p.maps ? 0 : nanometres, nanometres];
    material.emissive.setRGB(...p.emissionColor, SRGBColorSpace);
    material.emissiveIntensity = p.emissionLuminance / 1000;
    material.opacity = p.geometryOpacity;
    material.transparent = p.geometryOpacity < 1 || "geometry_opacity" in p.maps;
    if (p.geometryThinWalled) material.side = DoubleSide;
    material.userData.mutracerOpenPBR = {
      baseWeight: p.baseWeight,
      baseDiffuseRoughness: p.baseDiffuseRoughness,
      specularWeight: p.specularWeight,
      specularColor: linear(p.specularColor),
      specularAnisotropy: p.specularRoughnessAnisotropy,
      coatWeight: p.coatWeight,
      coatColor: linear(p.coatColor),
      coatRoughness: p.coatRoughness,
      coatRoughnessAnisotropy: p.coatRoughnessAnisotropy,
      coatIor: p.coatIor,
      coatDarkening: p.coatDarkening,
      fuzzWeight: p.fuzzWeight,
      fuzzColor: linear(p.fuzzColor),
      fuzzRoughness: p.fuzzRoughness,
      thinFilmWeight: p.thinFilmWeight,
      thinFilmThickness: p.thinFilmThickness,
      thinFilmIor: p.thinFilmIor,
      thinWalled: p.geometryThinWalled,
      subsurfaceWeight: p.subsurfaceWeight,
      subsurfaceColor: linear(p.subsurfaceColor),
      subsurfaceRadius: p.subsurfaceRadius,
      subsurfaceRadiusScale: p.subsurfaceRadiusScale,
      subsurfaceAnisotropy: p.subsurfaceScatterAnisotropy,
      transmissionScatter: linear(p.transmissionScatter),
      transmissionScatterAnisotropy: p.transmissionScatterAnisotropy,
      transmissionDispersionScale: p.transmissionDispersionScale,
      transmissionDispersionAbbeNumber: p.transmissionDispersionAbbeNumber,
    };
  }
  const placed = (map: Omit<TextureInfo, "amount">, colour: boolean, unavailable?: () => void, loaded?: (texture: Texture) => void) => {
    const url = map.path && resolveTexture?.(map);
    if (!url) {
      unavailable?.();
      return null;
    }
    const texture = new TextureLoader().load(url, loaded, undefined, unavailable);
    if (colour) texture.colorSpace = SRGBColorSpace;
    texture.wrapS = texture.wrapT = RepeatWrapping;
    // Max tiles and turns the image about its centre (*guess* for the offset's sign and scale).
    texture.center.set(0.5, 0.5);
    texture.repeat.set(...map.tiling);
    texture.offset.set(-map.offset[0] * map.tiling[0], -map.offset[1] * map.tiling[1]);
    texture.rotation = map.angle;
    // Channel 2 is the geometry's `uv1`, 3 `uv2`, 4 `uv3` (see geometryFor).
    if (map.channel > 1) texture.channel = map.channel - 1;
    return texture;
  };
  // With a map, Max ignores the colour swatch, which artists often leave at anything; a map that
  // cannot be shown is drawn a neutral grey rather than that colour.
  const unavailable = () => {
    material.map = null;
    material.color.setRGB(0.6, 0.6, 0.6, SRGBColorSpace);
    material.needsUpdate = true;
  };
  const colorMap = info.colorMap;
  if (colorMap) {
    const texture = placed(colorMap, true, unavailable);
    if (texture) {
      material.map = texture;
      material.color.set(0xffffff);
    }
  }
  for (const [input, map] of Object.entries(p?.maps ?? {})) {
    const target = OPENPBR_MAPS[input];
    if (!target || input === "base_color") continue;
    const texture = placed(map, target[1], undefined, (loaded) => {
      if (input === "specular_glossiness") {
        repainted(loaded, (pixels) => {
          for (let i = 0; i < pixels.length; i += 4) {
            pixels[i] = 255 - pixels[i]!;
            pixels[i + 1] = 255 - pixels[i + 1]!;
            pixels[i + 2] = 255 - pixels[i + 2]!;
          }
        });
      } else if (ALPHA_MAPS.has(input)) {
        repainted(loaded, (pixels) => {
          for (let i = 0; i < pixels.length; i += 4) pixels[i + 3] = pixels[i]!;
        });
      }
    });
    if (!texture) continue;
    (material as unknown as Record<string, unknown>)[target[0]] = texture;
    // A map multiplies its value: at Max's strength it shows as Max shows it. (An emission map's strength is the
    // luminance read with it, which may be none.)
    if (input === "specular_roughness" || input === "specular_glossiness") material.roughness = 1;
    if (input === "geometry_bump") material.bumpScale = map.amount;
    if (input === "geometry_normal") material.normalScale.set(map.amount, map.amount);
    if (input === "base_metalness") material.metalness = 1;
    if (input === "geometry_opacity") material.transparent = true;
  }
  return material;
}

function geometryFor(
  file: MaxFile,
  node: SceneNode,
  materialsFor: (node: SceneNode, ids: number[]) => Material[],
  geometries: Map<string, BufferGeometry>,
  edgeMaterial?: LineBasicMaterial,
): Object3D {
  // Instances show the same object under the same modifiers. They may have materials of their
  // own, which group the material ids differently, so the grouping is part of the key; the
  // reader's mesh is read once for all of them.
  const instance = `${node.object?.index}:${node.modifiers.map((m) => m.index).join(",")}`;
  const mesh: MeshData = (geometries.get(instance)?.userData.maxMesh as MeshData | undefined) ?? file.mesh(node.index);
  const found = materialsFor(node, mesh.groups.map((g) => g.materialId));
  // One group per material id; ids that end up with the same three.js material share an index.
  const unique = [...new Set(found)];
  const key = `${instance}|${found.map((m) => unique.indexOf(m)).join(",")}`;
  let geometry = geometries.get(key);
  if (!geometry) {
    geometry = buildGeometry(mesh, found.map((m) => unique.indexOf(m)));
    geometries.set(key, geometry);
    if (!geometries.has(instance)) geometries.set(instance, geometry);
  }
  const { edges } = mesh;
  const material = unique.length === 1 ? unique[0]! : unique;
  const offset = new Group();
  offset.name = `${node.name} geometry`;
  offset.position.fromArray(node.objectOffset.position);
  // Max's quaternions turn the other way from three.js's: the same rotation has the axis negated.
  const [x, y, z, w] = node.objectOffset.rotation;
  offset.quaternion.set(-x, -y, -z, w);
  offset.scale.fromArray(node.objectOffset.scale);
  const surface = new Mesh(geometry, material);
  surface.name = node.name;
  surface.userData.maxIndex = node.index;
  surface.castShadow = node.display.resolved.render.castShadows;
  surface.receiveShadow = node.display.resolved.render.receiveShadows;
  offset.add(surface);
  if (edgeMaterial) {
    const lines = new BufferGeometry();
    lines.setAttribute("position", geometry.getAttribute("position"));
    lines.setIndex(new BufferAttribute(edges, 1));
    const wire = new LineSegments(lines, edgeMaterial);
    wire.name = `${node.name} edges`;
    wire.userData.maxIndex = node.index;
    offset.add(wire);
  }
  return offset;
}

type MeshData = ReturnType<MaxFile["mesh"]>;

/**
 * A BufferGeometry from the reader's mesh, with one group per material id at the material index
 * given for it. It keeps the mesh in `userData.maxMesh`, so an instance with other materials
 * builds its own grouping without reading the mesh again.
 */
function buildGeometry(mesh: MeshData, materialIndices: number[]): BufferGeometry {
  const { positions, normals, uvs, channels, triangles, groups } = mesh;
  const geometry = new BufferGeometry();
  geometry.userData.maxMesh = mesh;
  geometry.setAttribute("position", new BufferAttribute(positions, 3));
  // Normals come from the smoothing groups, so faceted and smooth parts look as they do in Max.
  geometry.setAttribute("normal", new BufferAttribute(normals, 3));
  // Max's UV origin is bottom left, as three.js's is with its textures' default flipY.
  if (uvs) geometry.setAttribute("uv", new BufferAttribute(uvs, 2));
  // Map channels 2 to 4 as three.js's `uv1` to `uv3`, which a texture picks with its `channel`.
  for (const { channel, uvs: more } of channels) {
    if (channel >= 2 && channel <= 4) geometry.setAttribute(`uv${channel - 1}`, new BufferAttribute(more, 2));
  }
  geometry.setIndex(new BufferAttribute(triangles, 1));
  groups.forEach((g, k) => geometry.addGroup(g.start, g.count, materialIndices[k]!));
  return geometry;
}
