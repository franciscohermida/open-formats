// Each modifier's and primitive's settings as data — name, label, kind, unit, range, default — so
// an app can build its panel from it (a Max-style command panel, a Tweakpane, an add-on
// elsewhere). The modifiers' come from crates/geometry's tables (modifier-parameters.ts, written
// from them), whose defaults the engine takes for a setting left out, which are 3ds Max's own.
import type { Primitive, ShapeSettings } from "./types.ts";

export interface ParameterSpec {
  /** The key in the modifier object. */
  name: string;
  /** What 3ds Max's panel calls it. */
  label: string;
  /**
   * `vector3` is x y z; `extent` a box as [min, max] corners; `matrix` four rows (x, y and z axes,
   * then the move; a point as a row vector, as Max writes them); `points` an FFD's control points.
   */
  kind: "number" | "integer" | "boolean" | "choice" | "vector3" | "extent" | "matrix" | "points" | "context" | "shape";
  /** `length` is in scene units. */
  unit?: "degrees" | "length";
  min?: number;
  max?: number;
  /** The value taken when the setting is left out. Null means it is worked out from the geometry. */
  default: unknown;
  choices?: readonly string[];
  /** What the setting does, in a line, when the label does not say it. */
  hint?: string;
}

export interface ModifierSpec {
  /** 3ds Max's name for the modifier. */
  label: string;
  parameters: readonly ParameterSpec[];
}

// The modifiers' tables are written from crates/geometry's, where the engine reads its defaults.
export { modifierParameters } from "./modifier-parameters.ts";

const mapCoords: ParameterSpec = { name: "mapCoords", label: "Generate Mapping Coords.", kind: "boolean", default: false };
const smooth: ParameterSpec = { name: "smooth", label: "Smooth", kind: "boolean", default: true, hint: "Smoothing groups on (a cylinder's sides, a sphere all over); off leaves them faceted" };
const length = (name: string, label: string, value: number): ParameterSpec => ({ name, label, kind: "number", unit: "length", default: value });
const segments = (name: string, label: string, value: number, max: number, min = 1): ParameterSpec => ({ name, label, kind: "integer", min, max, default: value });

/**
 * Each primitive's settings, as Max's Create panel lists them. The defaults are what MAXScript's
 * constructor gives a new object (`Box()`, `Sphere()`, …, read from 3ds Max 2027); the ranges are
 * the segment limits the build holds to.
 */
export const primitiveParameters: { readonly [T in Primitive["type"]]: ModifierSpec } = {
  box: {
    label: "Box",
    parameters: [
      length("length", "Length", 25),
      length("width", "Width", 25),
      length("height", "Height", 25),
      segments("lengthSegs", "Length Segs", 1, 200),
      segments("widthSegs", "Width Segs", 1, 200),
      segments("heightSegs", "Height Segs", 1, 200),
      mapCoords,
    ],
  },
  sphere: {
    label: "Sphere",
    parameters: [
      { ...length("radius", "Radius", 25), min: 0 },
      segments("segs", "Segments", 16, 400, 4),
      smooth,
      { name: "hemisphere", label: "Hemisphere", kind: "number", min: 0, max: 1, default: 0, hint: "How much is cut away from the bottom, 0 to 1; the cut is capped" },
      { name: "chop", label: "Chop / Squash", kind: "integer", min: 0, max: 1, default: 0, hint: "0 Chop: the sphere's rings above the cut are kept; 1 Squash: all its rings, pressed into what is left" },
      { name: "baseToPivot", label: "Base To Pivot", kind: "boolean", default: false, hint: "The lowest point on the pivot" },
      mapCoords,
    ],
  },
  cylinder: {
    label: "Cylinder",
    parameters: [{ ...length("radius", "Radius", 15), min: 0 }, length("height", "Height", 25), segments("heightSegs", "Height Segments", 1, 200), segments("capSegs", "Cap Segments", 1, 100), segments("sides", "Sides", 24, 400, 3), smooth, mapCoords],
  },
  plane: {
    label: "Plane",
    parameters: [length("length", "Length", 25), length("width", "Width", 25), segments("lengthSegs", "Length Segs", 4, 1000), segments("widthSegs", "Width Segs", 4, 1000)],
  },
  cone: { label: "Cone", parameters: [{ ...length("radius1", "Radius 1", 15), min: 0 }, { ...length("radius2", "Radius 2", 0), min: 0 }, length("height", "Height", 25), segments("heightSegs", "Height Segments", 5, 200), segments("capSegs", "Cap Segments", 1, 100), segments("sides", "Sides", 24, 400, 3), smooth, mapCoords] },
  tube: { label: "Tube", parameters: [{ ...length("radius1", "Radius 1", 15), min: 0 }, { ...length("radius2", "Radius 2", 10), min: 0 }, length("height", "Height", 25), segments("heightSegs", "Height Segments", 5, 200), segments("capSegs", "Cap Segments", 1, 100), segments("sides", "Sides", 18, 400, 3), smooth, mapCoords] },
  torus: { label: "Torus", parameters: [{ ...length("radius1", "Radius 1", 25), min: 0 }, { ...length("radius2", "Radius 2", 10), min: 0 }, { name: "rotation", label: "Rotation", kind: "number", unit: "degrees", default: 0 }, { name: "twist", label: "Twist", kind: "number", unit: "degrees", default: 0 }, segments("segs", "Segments", 24, 400, 3), segments("sides", "Sides", 12, 400, 3), { name: "smooth", label: "Smooth", kind: "integer", min: 0, max: 3, default: 2, hint: "0 none, 1 segments, 2 all, 3 sides" }, mapCoords] },
  pyramid: { label: "Pyramid", parameters: [length("width", "Width", 25), length("depth", "Depth", 25), length("height", "Height", 25), segments("widthSegs", "Width Segs", 1, 200), segments("depthSegs", "Depth Segs", 1, 200), segments("heightSegs", "Height Segs", 1, 200), mapCoords] },
  geosphere: { label: "GeoSphere", parameters: [{ ...length("radius", "Radius", 25), min: 0 }, segments("segs", "Segments", 4, 200), { name: "base", label: "Geodesic Base Type", kind: "integer", min: 0, max: 2, default: 2, hint: "0 tetrahedron, 1 octahedron, 2 icosahedron" }, smooth, mapCoords] },
};

const flag = (name: string, label: string, value: boolean): ParameterSpec => ({ name, label, kind: "boolean", default: value });
const angle = (name: string, label: string, value: number): ParameterSpec => ({ name, label, kind: "number", unit: "degrees", default: value });
const count = (name: string, label: string, value: number, min: number, max: number): ParameterSpec => ({ name, label, kind: "integer", min, max, default: value });
const fillets = [length("radius", "Corner Radius 1", 0), length("radius2", "Corner Radius 2", 0), flag("syncCornerFillets", "Sync Corner Fillets", true)];

/**
 * Each shape's settings, as Max's Create panel lists them, with the values `shapeFrom` takes for one left
 * out (a new object's in Max, read from 3ds Max 2027). Every shape also takes `steps` and `optimize`.
 */
export const shapeParameters: { readonly [T in ShapeSettings["type"]]: ModifierSpec } = {
  rectangle: { label: "Rectangle", parameters: [length("length", "Length", 10), length("width", "Width", 25), length("cornerRadius", "Corner Radius", 0)] },
  circle: { label: "Circle", parameters: [length("radius", "Radius", 25)] },
  ellipse: { label: "Ellipse", parameters: [length("length", "Length", 25), length("width", "Width", 35), flag("outline", "Outline", false), length("thickness", "Thickness", 0)] },
  arc: { label: "Arc", parameters: [length("radius", "Radius", 25), angle("from", "From", 45), angle("to", "To", 135), flag("pie", "Pie Slice", false), flag("reverse", "Reverse", false)] },
  donut: { label: "Donut", parameters: [length("radius1", "Radius 1", 35), length("radius2", "Radius 2", 25)] },
  ngon: { label: "NGon", parameters: [length("radius", "Radius", 25), count("nsides", "Sides", 6, 3, 100), count("scribe", "Radius To (0 Flats, 1 Corners)", 0, 0, 1), length("cornerRadius", "Corner Radius", 0), flag("circular", "Circular", false)] },
  star: { label: "Star", parameters: [length("radius1", "Radius 1", 25), length("radius2", "Radius 2", 12), count("numPoints", "Points", 6, 3, 100), angle("distort", "Distortion", 0), length("fillet1", "Fillet Radius 1", 0), length("fillet2", "Fillet Radius 2", 0)] },
  helix: { label: "Helix", parameters: [length("radius1", "Radius 1", 35), length("radius2", "Radius 2", 15), length("height", "Height", 25), { name: "turns", label: "Turns", kind: "number", default: 2 }, { name: "bias", label: "Bias", kind: "number", min: -1, max: 1, default: 0 }, count("direction", "CW / CCW", 0, 0, 1)] },
  egg: { label: "Egg", parameters: [length("length", "Length", 60), length("width", "Width", 40), flag("outline", "Outline", true), length("thickness", "Thickness", 5), angle("angle", "Angle", 0)] },
  wrectangle: { label: "WRectangle", parameters: [length("length", "Length", 30), length("width", "Width", 40), length("thickness", "Thickness", 2), ...fillets] },
  channel: { label: "Channel", parameters: [length("length", "Length", 30), length("width", "Width", 40), length("thickness", "Thickness", 2), ...fillets] },
  angle: { label: "Angle", parameters: [length("length", "Length", 30), length("width", "Width", 40), length("thickness", "Thickness", 2), ...fillets, length("edgeFillet", "Edge Radius", 0)] },
  tee: { label: "Tee", parameters: [length("length", "Length", 30), length("width", "Width", 40), length("thickness", "Thickness", 2), length("radius", "Corner Radius", 0)] },
  wideflange: { label: "Wide Flange", parameters: [length("length", "Length", 30), length("width", "Width", 40), length("thickness", "Thickness", 2), length("radius", "Corner Radius", 0)] },
};
