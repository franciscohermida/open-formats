// Generated, by a program kept with the private tests, from each
// modifier's table in crates/geometry/src/modifier: the defaults are the ones the engine takes for
// a setting left out, which are 3ds Max's own; ranges are Max's spinner limits (tighter where a
// hint says the engine's are), and the engine holds a value to them. Do not edit by hand: change the table and run the example again.
import type { ModifierSpec } from "./parameters.ts";
import type { Modifier } from "./types.ts";

const IDENTITY = [
  [1, 0, 0],
  [0, 1, 0],
  [0, 0, 1],
  [0, 0, 0],
];

export const modifierParameters: { readonly [T in Modifier["type"]]: ModifierSpec } = {
  bend: {
    label: "Bend",
    parameters: [
      { name: "angle", label: "Angle", kind: "number", unit: "degrees", default: 0 },
      { name: "direction", label: "Direction", kind: "number", unit: "degrees", default: 0 },
      { name: "axis", label: "Bend Axis", kind: "choice", choices: ["x", "y", "z"], default: "z" },
      { name: "limitEffect", label: "Limit Effect", kind: "boolean", default: false },
      { name: "upperLimit", label: "Upper Limit", kind: "number", unit: "length", min: 0, default: 0 },
      { name: "lowerLimit", label: "Lower Limit", kind: "number", unit: "length", default: 0 },
      { name: "center", label: "Center", kind: "vector3", unit: "length", default: [0, 0, 0], hint: "The centre sub-object, in the gizmo's frame (relative to the pivot while the gizmo is unmoved)" },
      { name: "extent", label: "Extent", kind: "extent", unit: "length", default: null, hint: "The box the modifier spreads over, as Max stored it when it was applied; the geometry's own box when left out" },
      { name: "gizmo", label: "Gizmo", kind: "matrix", default: IDENTITY, hint: "Where the gizmo sits in object space; the deformation happens in its frame, the centre measured there" },
      { name: "context", label: "Mod Context", kind: "context", unit: "length", default: null, hint: "The frame and box fixed when the modifier was added (Max's mod context): centred on the selection it was added over, or the object's box. Left out: the whole mesh about the pivot, fitted again to a selection on every run" },
    ],
  },
  twist: {
    label: "Twist",
    parameters: [
      { name: "angle", label: "Angle", kind: "number", unit: "degrees", default: 0 },
      { name: "bias", label: "Bias", kind: "number", min: -100, max: 100, default: 0 },
      { name: "axis", label: "Twist Axis", kind: "choice", choices: ["x", "y", "z"], default: "z" },
      { name: "limitEffect", label: "Limit Effect", kind: "boolean", default: false },
      { name: "upperLimit", label: "Upper Limit", kind: "number", unit: "length", min: 0, default: 0 },
      { name: "lowerLimit", label: "Lower Limit", kind: "number", unit: "length", default: 0 },
      { name: "center", label: "Center", kind: "vector3", unit: "length", default: [0, 0, 0], hint: "The centre sub-object, in the gizmo's frame (relative to the pivot while the gizmo is unmoved)" },
      { name: "extent", label: "Extent", kind: "extent", unit: "length", default: null, hint: "The box the modifier spreads over, as Max stored it when it was applied; the geometry's own box when left out" },
      { name: "gizmo", label: "Gizmo", kind: "matrix", default: IDENTITY, hint: "Where the gizmo sits in object space; the deformation happens in its frame, the centre measured there" },
      { name: "context", label: "Mod Context", kind: "context", unit: "length", default: null, hint: "The frame and box fixed when the modifier was added (Max's mod context): centred on the selection it was added over, or the object's box. Left out: the whole mesh about the pivot, fitted again to a selection on every run" },
    ],
  },
  // Replaces the channel's map while the polygons below are the ones it was made for.
  unwrap: {
    label: "Unwrap UVW",
    parameters: [
      { name: "channel", label: "Map Channel", kind: "integer", min: 1, max: 99, default: 1 },
    ],
  },
  wave: {
    label: "Wave",
    parameters: [
      { name: "amplitude1", label: "Amplitude 1", kind: "number", unit: "length", default: 0 },
      { name: "amplitude2", label: "Amplitude 2", kind: "number", unit: "length", default: 0 },
      { name: "wavelength", label: "Wave Length", kind: "number", unit: "length", default: 50 },
      { name: "phase", label: "Phase", kind: "number", default: 0 },
      { name: "decay", label: "Decay", kind: "number", min: 0, default: 0 },
      { name: "center", label: "Center", kind: "vector3", unit: "length", default: [0, 0, 0], hint: "The centre sub-object, in the gizmo's frame (relative to the pivot while the gizmo is unmoved)" },
      { name: "extent", label: "Extent", kind: "extent", unit: "length", default: null, hint: "The box the modifier spreads over, as Max stored it when it was applied; the geometry's own box when left out" },
      { name: "gizmo", label: "Gizmo", kind: "matrix", default: IDENTITY, hint: "Where the gizmo sits in object space; the deformation happens in its frame, the centre measured there" },
      { name: "context", label: "Mod Context", kind: "context", unit: "length", default: null, hint: "The frame and box fixed when the modifier was added (Max's mod context): centred on the selection it was added over, or the object's box. Left out: the whole mesh about the pivot, fitted again to a selection on every run" },
    ],
  },
  ripple: {
    label: "Ripple",
    parameters: [
      { name: "amplitude1", label: "Amplitude 1", kind: "number", unit: "length", default: 0 },
      { name: "amplitude2", label: "Amplitude 2", kind: "number", unit: "length", default: 0 },
      { name: "wavelength", label: "Wave Length", kind: "number", unit: "length", default: 50 },
      { name: "phase", label: "Phase", kind: "number", default: 0 },
      { name: "decay", label: "Decay", kind: "number", min: 0, default: 0 },
      { name: "center", label: "Center", kind: "vector3", unit: "length", default: [0, 0, 0], hint: "The centre sub-object, in the gizmo's frame (relative to the pivot while the gizmo is unmoved)" },
      { name: "extent", label: "Extent", kind: "extent", unit: "length", default: null, hint: "The box the modifier spreads over, as Max stored it when it was applied; the geometry's own box when left out" },
      { name: "gizmo", label: "Gizmo", kind: "matrix", default: IDENTITY, hint: "Where the gizmo sits in object space; the deformation happens in its frame, the centre measured there" },
      { name: "context", label: "Mod Context", kind: "context", unit: "length", default: null, hint: "The frame and box fixed when the modifier was added (Max's mod context): centred on the selection it was added over, or the object's box. Left out: the whole mesh about the pivot, fitted again to a selection on every run" },
    ],
  },
  taper: {
    label: "Taper",
    parameters: [
      { name: "amount", label: "Amount", kind: "number", min: -10, max: 10, default: 0 },
      { name: "curve", label: "Curve", kind: "number", min: -10, max: 10, default: 0 },
      { name: "axis", label: "Primary", kind: "choice", choices: ["x", "y", "z"], default: "z" },
      { name: "effect", label: "Effect", kind: "choice", choices: ["first", "second", "both"], default: "both", hint: "Which of the other two axes are scaled, in order after the primary" },
      { name: "symmetric", label: "Symmetry", kind: "boolean", default: false },
      { name: "limitEffect", label: "Limit Effect", kind: "boolean", default: false },
      { name: "upperLimit", label: "Upper Limit", kind: "number", unit: "length", min: 0, default: 0 },
      { name: "lowerLimit", label: "Lower Limit", kind: "number", unit: "length", default: 0 },
      { name: "center", label: "Center", kind: "vector3", unit: "length", default: [0, 0, 0], hint: "The centre sub-object, in the gizmo's frame (relative to the pivot while the gizmo is unmoved)" },
      { name: "extent", label: "Extent", kind: "extent", unit: "length", default: null, hint: "The box the modifier spreads over, as Max stored it when it was applied; the geometry's own box when left out" },
      { name: "gizmo", label: "Gizmo", kind: "matrix", default: IDENTITY, hint: "Where the gizmo sits in object space; the deformation happens in its frame, the centre measured there" },
      { name: "context", label: "Mod Context", kind: "context", unit: "length", default: null, hint: "The frame and box fixed when the modifier was added (Max's mod context): centred on the selection it was added over, or the object's box. Left out: the whole mesh about the pivot, fitted again to a selection on every run" },
    ],
  },
  turbosmooth: {
    label: "TurboSmooth",
    parameters: [
      { name: "iterations", label: "Iterations", kind: "integer", min: 0, max: 6, default: 1, hint: "At most 6 here; Max takes more" },
    ],
  },
  meshsmooth: {
    label: "MeshSmooth",
    parameters: [
      { name: "iterations", label: "Iterations", kind: "integer", min: 0, max: 6, default: 1, hint: "NURMS subdivision. At most 6 here; Max takes more" },
    ],
  },
  symmetry: {
    label: "Symmetry",
    parameters: [
      { name: "axis", label: "Mirror Axis", kind: "choice", choices: ["x", "y", "z"], default: "x" },
      { name: "flip", label: "Flip", kind: "boolean", default: false },
      { name: "threshold", label: "Threshold", kind: "number", unit: "length", min: 0, default: 0.01 },
      { name: "offset", label: "Mirror", kind: "number", unit: "length", default: 0, hint: "Where the mirror plane sits along the axis (the Mirror sub-object's position)" },
    ],
  },
  shell: {
    label: "Shell",
    parameters: [
      { name: "inner", label: "Inner Amount", kind: "number", unit: "length", min: 0, default: 0 },
      { name: "outer", label: "Outer Amount", kind: "number", unit: "length", min: 0, default: 1 },
      { name: "segments", label: "Segments", kind: "integer", min: 1, max: 100, default: 1 },
    ],
  },
  uvwmap: {
    label: "UVW Map",
    parameters: [
      { name: "mapping", label: "Mapping", kind: "choice", choices: ["planar", "cylindrical", "spherical", "box"], default: "planar" },
      { name: "size", label: "Length, Width, Height", kind: "vector3", unit: "length", default: null, hint: "The gizmo's width, length and height; fitted to the geometry when left out" },
      { name: "tileU", label: "U Tile", kind: "number", default: 1 },
      { name: "tileV", label: "V Tile", kind: "number", default: 1 },
      { name: "channel", label: "Map Channel", kind: "integer", min: 1, max: 99, default: 1 },
      { name: "gizmo", label: "Gizmo", kind: "matrix", default: null, hint: "Object space into the gizmo's; centred on the geometry's box, square to its axes, when left out" },
    ],
  },
  mirror: {
    label: "Mirror",
    parameters: [
      { name: "axis", label: "Mirror Axis", kind: "choice", choices: ["x", "y", "z", "xy", "yz", "zx"], default: "x" },
      { name: "center", label: "Center", kind: "vector3", unit: "length", default: [0, 0, 0], hint: "The centre sub-object, in the gizmo's frame (relative to the pivot while the gizmo is unmoved)" },
      { name: "offset", label: "Offset", kind: "number", unit: "length", default: 0 },
      { name: "copy", label: "Copy", kind: "boolean", default: false },
      { name: "context", label: "Mod Context", kind: "context", unit: "length", default: null, hint: "The frame and box fixed when the modifier was added (Max's mod context): centred on the selection it was added over, or the object's box. Left out: the whole mesh about the pivot, fitted again to a selection on every run" },
    ],
  },
  push: {
    label: "Push",
    parameters: [
      { name: "amount", label: "Push Value", kind: "number", unit: "length", default: 0 },
    ],
  },
  ffd: {
    label: "FFD",
    parameters: [
      { name: "size", label: "Lattice", kind: "integer", min: 2, max: 4, default: 2, hint: "Control points per side: FFD 2x2x2, 3x3x3 or 4x4x4" },
      { name: "points", label: "Control Points", kind: "points", default: null, hint: "size³ points in lattice units (0 to 1 across the box), x slowest, z fastest" },
      { name: "extent", label: "Extent", kind: "extent", unit: "length", default: null, hint: "The box the modifier spreads over, as Max stored it when it was applied; the geometry's own box when left out" },
      { name: "allVertices", label: "All Vertices", kind: "boolean", default: false, hint: "Deform vertices outside the lattice too (Max's Deform: All Vertices)" },
      { name: "context", label: "Mod Context", kind: "context", unit: "length", default: null, hint: "The frame and box fixed when the modifier was added (Max's mod context): centred on the selection it was added over, or the object's box. Left out: the whole mesh about the pivot, fitted again to a selection on every run" },
    ],
  },
  xform: {
    label: "XForm",
    parameters: [
      { name: "matrix", label: "Gizmo", kind: "matrix", default: IDENTITY },
      { name: "context", label: "Mod Context", kind: "context", unit: "length", default: null, hint: "The frame and box fixed when the modifier was added (Max's mod context): centred on the selection it was added over, or the object's box. Left out: the whole mesh about the pivot, fitted again to a selection on every run" },
    ],
  },
  capholes: { label: "Cap Holes", parameters: [] },
  chamfer: {
    label: "Chamfer",
    parameters: [
      { name: "amount", label: "Amount", kind: "number", unit: "length", min: 0, default: 1 },
      { name: "segments", label: "Segments", kind: "integer", min: 1, max: 100, default: 1 },
      { name: "mitering", label: "Mitering", kind: "choice", choices: ["quad", "uniform", "patch", "radial", "tri"], default: "uniform" },
      { name: "depth", label: "Depth", kind: "number", min: 0, max: 1, default: 0.5, hint: "0 flat, 0.5 round, 1 a sharp corner as before; Quad stays flat, and Tri at one segment. Max goes below 0 for a concave curve, which is not built" },
      { name: "open", label: "Open Chamfer", kind: "boolean", default: false },
      { name: "setMaterial", label: "Set ID", kind: "boolean", default: false, hint: "The faces the chamfer makes take Material ID; off, each strip its polygon's" },
      { name: "materialId", label: "Material ID", kind: "integer", min: 1, max: 65535, default: 1, hint: "As Max shows it, from 1" },
      { name: "limitEffect", label: "Limit Effect", kind: "boolean", default: false, hint: "Holds the amount back where chamfers would cross, as Smart Bevel's Safe Width does (Max's own hold-back differs), and says where. Min Angle and Max Angle pick edges either way" },
      { name: "useMinAngle", label: "Min Angle", kind: "boolean", default: true },
      { name: "minAngle", label: "Min Angle Value", kind: "number", unit: "degrees", default: 20 },
      { name: "useMaxAngle", label: "Max Angle", kind: "boolean", default: false },
      { name: "maxAngle", label: "Max Angle Value", kind: "number", unit: "degrees", default: 90 },
      { name: "smooth", label: "Smooth", kind: "boolean", default: true },
      { name: "smoothThreshold", label: "Smooth Threshold", kind: "number", unit: "degrees", default: 30 },
    ],
  },
  smartbevel: {
    label: "Smart Bevel",
    parameters: [
      { name: "width", label: "Width", kind: "number", unit: "length", min: 0, default: 0.1, hint: "From the sharp edge to the flat cut" },
      { name: "segments", label: "Segments", kind: "integer", min: 1, max: 100, default: 1 },
      { name: "depth", label: "Depth", kind: "number", min: -0.5, max: 1, default: 0.5, hint: "0 flat, 0.5 round, 1 square; below 0 concave" },
      { name: "enableMinAngle", label: "Min Angle", kind: "boolean", default: false },
      { name: "minAngle", label: "Min Angle Value", kind: "number", unit: "degrees", default: 20 },
      { name: "enableMaxAngle", label: "Max Angle", kind: "boolean", default: false },
      { name: "maxAngle", label: "Max Angle Value", kind: "number", unit: "degrees", default: 30 },
      { name: "useMaterialOutput", label: "Material ID", kind: "boolean", default: false, hint: "The faces the bevel makes take Material ID" },
      { name: "materialID", label: "Material ID Value", kind: "integer", min: 1, max: 65535, default: 1, hint: "As Max shows it, from 1" },
      { name: "useUnsmoothedEdges", label: "Use Unsmoothed Edges", kind: "boolean", default: true, hint: "Only edges between faces that share no smoothing group: a cut cylinder's rim, not its facets" },
      { name: "useSafeWidthLimit", label: "Safe Width Limit", kind: "boolean", default: true, hint: "Narrow the bevel where it would fold or cross" },
      { name: "smoothingThreshold", label: "Smoothing Threshold", kind: "number", unit: "degrees", default: 30 },
    ],
  },
  noise: {
    label: "Noise",
    parameters: [
      { name: "seed", label: "Seed", kind: "integer", min: 0, max: 99999999, default: 0 },
      { name: "scale", label: "Scale", kind: "number", min: 0.0001, default: 100 },
      { name: "fractal", label: "Fractal", kind: "boolean", default: false },
      { name: "roughness", label: "Roughness", kind: "number", min: 0, max: 1, default: 0 },
      { name: "iterations", label: "Iterations", kind: "number", min: 1, max: 10, default: 6 },
      { name: "strength", label: "Strength", kind: "vector3", unit: "length", default: [0, 0, 0] },
      { name: "center", label: "Center", kind: "vector3", unit: "length", default: [0, 0, 0], hint: "The centre sub-object, in the gizmo's frame (relative to the pivot while the gizmo is unmoved)" },
      { name: "gizmo", label: "Gizmo", kind: "matrix", default: IDENTITY, hint: "Where the gizmo sits in object space; the noise is measured in its frame, and moves back out through it" },
    ],
  },
  spherify: {
    label: "Spherify",
    parameters: [
      { name: "extent", label: "Extent", kind: "extent", unit: "length", default: null, hint: "The box the modifier spreads over, as Max stored it when it was applied; the geometry's own box when left out" },
      { name: "percent", label: "Percent", kind: "number", min: 0, max: 100, default: 100 },
    ],
  },
  stretch: {
    label: "Stretch",
    parameters: [
      { name: "stretch", label: "Stretch", kind: "number", default: 0 },
      { name: "amplify", label: "Amplify", kind: "number", default: 0 },
      { name: "axis", label: "Stretch Axis", kind: "choice", choices: ["x", "y", "z"], default: "z" },
      { name: "limitEffect", label: "Limit Effect", kind: "boolean", default: false },
      { name: "from", label: "Lower Limit", kind: "number", unit: "length", default: 0 },
      { name: "to", label: "Upper Limit", kind: "number", unit: "length", default: 0 },
      { name: "extent", label: "Extent", kind: "extent", unit: "length", default: null, hint: "The box the modifier spreads over, as Max stored it when it was applied; the geometry's own box when left out" },
    ],
  },
  relax: {
    label: "Relax",
    parameters: [
      { name: "value", label: "Relax Value", kind: "number", min: -1, max: 1, default: 0.5 },
      { name: "iterations", label: "Iterations", kind: "integer", min: 0, max: 10000, default: 1 },
      { name: "boundary", label: "Keep Boundary Pts Fixed", kind: "boolean", default: false },
    ],
  },
  material: {
    label: "Material",
    parameters: [
      { name: "id", label: "Material ID", kind: "integer", min: 1, max: 65535, default: 1, hint: "As Max shows it, from 1" },
    ],
  },
  normal: {
    label: "Normal",
    parameters: [
      { name: "flip", label: "Flip Normals", kind: "boolean", default: false },
    ],
  },
  smooth: {
    label: "Smooth",
    parameters: [
      { name: "auto", label: "Auto Smooth", kind: "boolean", default: false },
      { name: "threshold", label: "Threshold", kind: "number", unit: "degrees", default: 30 },
      { name: "groups", label: "Smoothing Groups", kind: "integer", min: 0, max: 4294967295, default: 0, hint: "With Auto Smooth off, every polygon's groups: bit 0 is group 1" },
    ],
  },
  // It has no settings: it deletes what is selected, or everything.
  deletemesh: { label: "DeleteMesh", parameters: [] },
  vertexweld: {
    label: "Vertex Weld",
    parameters: [
      { name: "threshold", label: "Threshold", kind: "number", unit: "length", min: 0, default: 0.001 },
    ],
  },
  // Copies of the mesh on a grid, round a circle or along `referenceSpline` (a shape given inline, in the stack's space). Variation is seeded by our own sequence, not Max's.
  array: {
    label: "Array",
    parameters: [
      { name: "arrayType", label: "Type", kind: "choice", choices: ["grid", "radial", "spline"], default: "grid", hint: "Max's Surface and Phyllotaxis are not built" },
      { name: "distributionMethod", label: "Distribution", kind: "choice", choices: ["fit", "offset"], default: "offset", hint: "Fit spreads the copies over Width, Length and Height; Offset steps by the mesh's size" },
      { name: "countX", label: "Count X", kind: "integer", min: 1, max: 10000, default: 5 },
      { name: "countY", label: "Count Y", kind: "integer", min: 1, max: 10000, default: 1 },
      { name: "countZ", label: "Count Z", kind: "integer", min: 1, max: 10000, default: 1 },
      { name: "offsetX", label: "Offset X", kind: "number", default: 1, hint: "Steps in the mesh's own size along X" },
      { name: "offsetY", label: "Offset Y", kind: "number", default: 1 },
      { name: "offsetZ", label: "Offset Z", kind: "number", default: 1 },
      { name: "spacingX", label: "Spacing X", kind: "number", unit: "length", default: 0 },
      { name: "spacingY", label: "Spacing Y", kind: "number", unit: "length", default: 0 },
      { name: "spacingZ", label: "Spacing Z", kind: "number", unit: "length", default: 0 },
      { name: "width", label: "Width", kind: "number", unit: "length", default: 1, hint: "What Fit spreads the copies over along X" },
      { name: "length", label: "Length", kind: "number", unit: "length", default: 1, hint: "Along Y" },
      { name: "height", label: "Height", kind: "number", unit: "length", default: 1, hint: "Along Z" },
      { name: "center", label: "Center", kind: "boolean", default: false },
      { name: "strength", label: "Strength", kind: "number", default: 100, hint: "Percent of the grid's steps" },
      { name: "worldRotationX", label: "World Rotation X", kind: "number", unit: "degrees", default: 0 },
      { name: "worldRotationY", label: "World Rotation Y", kind: "number", unit: "degrees", default: 0 },
      { name: "worldRotationZ", label: "World Rotation Z", kind: "number", unit: "degrees", default: 0 },
      { name: "radialAxis", label: "Axis", kind: "choice", choices: ["x", "y", "z"], default: "z" },
      { name: "radialCount", label: "Count", kind: "integer", min: 1, max: 10000, default: 5 },
      { name: "arrayRadius", label: "Radius", kind: "number", unit: "length", default: 0 },
      { name: "useStartEndAngle", label: "Start/End Angle", kind: "boolean", default: false },
      { name: "startAngle", label: "Start Angle", kind: "number", unit: "degrees", default: 0 },
      { name: "endAngle", label: "End Angle", kind: "number", unit: "degrees", default: 360 },
      { name: "orientation", label: "Orientation", kind: "number", default: 100, hint: "Percent of its place's turn each copy takes" },
      { name: "rings", label: "Rings", kind: "integer", min: 1, max: 10000, default: 1 },
      { name: "offsetRings", label: "Ring Offset", kind: "number", default: 1 },
      { name: "spacingRings", label: "Ring Spacing", kind: "number", unit: "length", default: 0 },
      { name: "rows", label: "Rows", kind: "integer", min: 1, max: 10000, default: 1 },
      { name: "offsetRows", label: "Row Offset", kind: "number", default: 1 },
      { name: "spacingRows", label: "Row Spacing", kind: "number", unit: "length", default: 0 },
      { name: "referenceSpline", label: "Spline", kind: "shape", default: null, hint: "The spline's shape in the stack's space (as `shapePoints` and `fromShape` take one): Max's picked spline" },
      { name: "splineDistributionMethod", label: "Distribution", kind: "choice", choices: ["evenly", "spacing", "fill", "knots"], default: "evenly", hint: "Spacing and Fill step by Offset X and Spacing X; Count X copies for Evenly and Spacing" },
      { name: "useSplineAxis", label: "Spline Axis", kind: "boolean", default: false },
      { name: "splineAxis", label: "Axis", kind: "choice", choices: ["x", "y", "z"], default: "x", hint: "The mesh's axis laid along the spline, with Spline Axis on" },
      { name: "flip", label: "Flip", kind: "boolean", default: false },
      { name: "splineAxialAngle", label: "Axial Angle", kind: "number", unit: "degrees", default: 0 },
      { name: "splinePercentAmount", label: "Percent", kind: "number", default: 0 },
      { name: "splinePercentType", label: "Percent Type", kind: "choice", choices: ["extend", "wrap"], default: "wrap" },
      { name: "scaleX", label: "Scale X", kind: "number", default: 100 },
      { name: "scaleY", label: "Scale Y", kind: "number", default: 100 },
      { name: "scaleZ", label: "Scale Z", kind: "number", default: 100 },
      { name: "scaleMethod", label: "Scale", kind: "choice", choices: ["uniform", "incremental", "alternate"], default: "uniform", hint: "Max's Grid, Radial and Spline Scale method, for the type in use" },
      { name: "posx", label: "Position X", kind: "number", unit: "length", default: 0 },
      { name: "posy", label: "Position Y", kind: "number", unit: "length", default: 0 },
      { name: "posz", label: "Position Z", kind: "number", unit: "length", default: 0 },
      { name: "positionMethod", label: "Position", kind: "choice", choices: ["uniform", "incremental", "alternate"], default: "uniform" },
      { name: "localRotationX", label: "Local Rotation X", kind: "number", unit: "degrees", default: 0 },
      { name: "localRotationY", label: "Local Rotation Y", kind: "number", unit: "degrees", default: 0 },
      { name: "localRotationZ", label: "Local Rotation Z", kind: "number", unit: "degrees", default: 0 },
      { name: "localRotationMethod", label: "Local Rotation", kind: "choice", choices: ["uniform", "incremental", "alternate"], default: "uniform" },
      { name: "seed", label: "Seed", kind: "integer", min: 0, max: 4294967295, default: 12345, hint: "Ours: the variation's own sequence, not Max's" },
      { name: "randomizationPositionX", label: "Random Position X", kind: "number", unit: "length", default: 0 },
      { name: "randomizationPositionY", label: "Random Position Y", kind: "number", unit: "length", default: 0 },
      { name: "randomizationPositionZ", label: "Random Position Z", kind: "number", unit: "length", default: 0 },
      { name: "randomizationRotationX", label: "Random Rotation X", kind: "number", unit: "degrees", default: 0 },
      { name: "randomizationRotationY", label: "Random Rotation Y", kind: "number", unit: "degrees", default: 0 },
      { name: "randomizationRotationZ", label: "Random Rotation Z", kind: "number", unit: "degrees", default: 0 },
      { name: "randomizationScaleX", label: "Random Scale X", kind: "number", default: 0, hint: "Percent either way" },
      { name: "randomizationScaleY", label: "Random Scale Y", kind: "number", default: 0 },
      { name: "randomizationScaleZ", label: "Random Scale Z", kind: "number", default: 0 },
      { name: "remove", label: "Remove", kind: "number", min: 0, max: 100, default: 0, hint: "Percent of the copies left out" },
    ],
  },
  // The path is given inline (`path`), in its own space: it is laid at the pivot, starting along the axis.
  pathdeform: {
    label: "Path Deform",
    parameters: [
      { name: "path", label: "Path", kind: "shape", default: null, hint: "The path's shape (its own space; it is laid at the pivot), as `shapePoints` and `fromShape` take one: Max's picked path" },
      { name: "percent", label: "Percent", kind: "number", default: 0, hint: "Percent of the path's length the mesh is moved along it" },
      { name: "stretch", label: "Stretch", kind: "number", default: 1 },
      { name: "rotation", label: "Rotation", kind: "number", unit: "degrees", default: 0 },
      { name: "twist", label: "Twist", kind: "number", unit: "degrees", default: 0, hint: "Turns the mesh about the path by this much over the path's length" },
      { name: "axis", label: "Path Deform Axis", kind: "choice", choices: ["x", "y", "z"], default: "z" },
      { name: "flip", label: "Flip", kind: "boolean", default: false },
    ],
  },
  // Its targets are other objects, given with ModifierStack.setOperand (or applyModifiers' `operands`), named in `targets`; with Rigid, `before` names the same objects as they stood before, so each element keeps its gap.
  conform: {
    label: "Conform",
    parameters: [
      { name: "method", label: "Method", kind: "choice", choices: ["axis", "along", "normals", "nearest"], default: "axis", hint: "Axis is Max's Along Axis (the object's Z); Along, Normals and Nearest are ours" },
      { name: "axisSign", label: "Axis Sign", kind: "boolean", default: false, hint: "Along +Z rather than −Z" },
      { name: "along", label: "Along", kind: "vector3", default: [0, 0, -1], hint: "Ours: the direction for Method Along, in the stack's space" },
      { name: "strength", label: "Strength", kind: "number", default: 100, hint: "Percent of the way each point moves" },
      { name: "offset", label: "Offset", kind: "number", unit: "length", default: 0, hint: "How far each point stands back along the way it came" },
      { name: "standOff", label: "Stand Off", kind: "number", unit: "length", default: 0, hint: "Ours: how far each point stands off the surface, along its normal there" },
      { name: "reach", label: "Reach", kind: "number", unit: "length", min: 0, default: 0, hint: "Ours: how far a point looks (either side, for Along); 0 for no limit" },
      { name: "moveMissesToClosest", label: "Move Misses To Closest", kind: "boolean", default: false },
      { name: "facing", label: "Facing Only", kind: "boolean", default: false, hint: "Ours: keep only the polygons looking back against the direction (a decal's face)" },
      { name: "step", label: "Step", kind: "number", unit: "length", min: 0, default: 0, hint: "Ours: cut finer first, no triangle edge longer than this; 0 leaves it" },
      { name: "rigid", label: "Rigid Elements", kind: "boolean", default: false, hint: "Ours: each element moved whole by where its middle lands, not bent" },
    ],
  },
  // Its operations are made in the viewport (`editPoly`), not set by spinners.
  editpoly: { label: "Edit Poly", parameters: [] },
  // Its selection is picked in the viewport, not set by spinners.
  polyselect: { label: "Poly Select", parameters: [] },
  // Its operands are other objects, given with ModifierStack.setOperand.
  boolean: { label: "Boolean", parameters: [] },
  // Takes a shape: on a stack that starts from one (ModifierStack.fromShape).
  extrude: {
    label: "Extrude",
    parameters: [
      { name: "amount", label: "Amount", kind: "number", unit: "length", default: 0 },
      { name: "segments", label: "Segments", kind: "integer", min: 1, max: 1000, default: 1 },
      { name: "capStart", label: "Cap Start", kind: "boolean", default: true },
      { name: "capEnd", label: "Cap End", kind: "boolean", default: true },
      { name: "mapCoords", label: "Generate Mapping Coords.", kind: "boolean", default: false, hint: "U along each spline by length, 0 at its first point to 1; V up the extrusion, 0 at the bottom; caps flat across the closed splines' box" },
      { name: "realWorldMapSize", label: "Real-World Map Size", kind: "boolean", default: false, hint: "With mapping: lengths and heights in the shape's units in place of 0 to 1" },
    ],
  },
  // Takes a shape: on a stack that starts from one (ModifierStack.fromShape).
  lathe: {
    label: "Lathe",
    parameters: [
      { name: "degrees", label: "Degrees", kind: "number", unit: "degrees", min: 0, max: 360, default: 360, hint: "Max builds a turn below 0 as none at all" },
      { name: "segments", label: "Segments", kind: "integer", min: 3, max: 10000, default: 16 },
      { name: "origin", label: "Axis Position", kind: "vector3", unit: "length", default: [0, 0, 0], hint: "Where the axis passes, in object space" },
      { name: "axis", label: "Axis Direction", kind: "vector3", default: [0, 1, 0], hint: "Max's Direction buttons: Y by default" },
      { name: "capStart", label: "Cap Start", kind: "boolean", default: false, hint: "A closed spline turned less than all the way round: its first end closed over" },
      { name: "capEnd", label: "Cap End", kind: "boolean", default: false, hint: "And its last end" },
      { name: "weldCore", label: "Weld Core", kind: "boolean", default: false, hint: "Points on the axis made one vertex, so the faces round it are triangles: within 1 % of the farthest point's distance, under 0.01" },
      { name: "mapCoords", label: "Generate Mapping Coords.", kind: "boolean", default: false, hint: "U along each spline by length, 0 at its first point to 1; V round the turn, 0 at its start to 1 at its end" },
    ],
  },
  // Takes a shape: on a stack that starts from one (ModifierStack.fromShape).
  bevel: {
    label: "Bevel",
    parameters: [
      { name: "startOutline", label: "Start Outline", kind: "number", unit: "length", default: 0 },
      { name: "height1", label: "Level 1 Height", kind: "number", unit: "length", default: 0 },
      { name: "outline1", label: "Level 1 Outline", kind: "number", unit: "length", default: 0 },
      { name: "useLevel2", label: "Level 2", kind: "boolean", default: false },
      { name: "height2", label: "Level 2 Height", kind: "number", unit: "length", default: 0 },
      { name: "outline2", label: "Level 2 Outline", kind: "number", unit: "length", default: 0 },
      { name: "useLevel3", label: "Level 3", kind: "boolean", default: false },
      { name: "height3", label: "Level 3 Height", kind: "number", unit: "length", default: 0 },
      { name: "outline3", label: "Level 3 Outline", kind: "number", unit: "length", default: 0 },
      { name: "capStart", label: "Cap Start", kind: "boolean", default: true },
      { name: "capEnd", label: "Cap End", kind: "boolean", default: true },
    ],
  },
  // Takes a shape: on a stack that starts from one (ModifierStack.fromShape). `customSection` holds a shape to use in place of the built-in section; `sectionSize` a built-in section's own settings.
  sweep: {
    label: "Sweep",
    parameters: [
      { name: "section", label: "Built-In Section", kind: "choice", choices: ["angle", "bar", "channel", "cylinder", "halfRound", "pipe", "quarterRound", "tee", "tube", "wideFlange", "egg", "ellipse"], default: "angle" },
      { name: "mirrorXZ", label: "Mirror On XZ Plane", kind: "boolean", default: false },
      { name: "mirrorXY", label: "Mirror On XY Plane", kind: "boolean", default: false },
      { name: "xOffset", label: "X Offset", kind: "number", unit: "length", default: 0 },
      { name: "yOffset", label: "Y Offset", kind: "number", unit: "length", default: 0 },
      { name: "angle", label: "Angle", kind: "number", unit: "degrees", default: 0 },
      { name: "pivot", label: "Pivot Alignment", kind: "integer", min: -1, max: 8, default: -1, hint: "One of the nine buttons, 0 to 8: that point of the section's box sits on the path; -1 for none, the section's own pivot" },
      { name: "banking", label: "Banking", kind: "boolean", default: true },
      { name: "smoothSection", label: "Smooth Section", kind: "boolean", default: true },
      { name: "smoothPath", label: "Smooth Path", kind: "boolean", default: true },
      { name: "mapCoords", label: "Gen. Mapping Coords", kind: "boolean", default: false },
      { name: "materialIds", label: "Generate Material IDs", kind: "boolean", default: true },
    ],
  },
  // Takes a shape, its path: on a stack that starts from one (ModifierStack.fromShape). `shapes` lists the shapes, each `{ at, shape, node? }`: its level along the path in percent of its length, the shape in its own space (its pivot on the path), and the node it was picked from (the engine reads only `shape`). Deformations are curves, each a list of `{ at, value, in?, out? }` (at in percent of the path, Bezier handles as [along, value] offsets): `scaleX`, `scaleY` (percent; Y as X when it has none), `twist` (degrees), `teeterX`, `teeterY` (degrees; Y as X when it has none), `bevel` (an amount taken in). Checked against Max 2027 (vertices within 0.04 on 15 of 19 Lofts made by hand); unequal shapes, Grid caps and a Helix path are not Max's yet.
  loft: {
    label: "Loft",
    parameters: [
      { name: "shapeSteps", label: "Shape Steps", kind: "integer", min: 0, max: 100, default: 5, hint: "Points inside each segment of every shape, straight ones too" },
      { name: "pathSteps", label: "Path Steps", kind: "integer", min: 0, max: 100, default: 5, hint: "Points inside each segment of the path, straight ones too" },
      { name: "optimizeShapes", label: "Optimize Shapes", kind: "boolean", default: false, hint: "No shape steps on a shape's straight segments" },
      { name: "optimizePath", label: "Optimize Path", kind: "boolean", default: false, hint: "No path steps on the path's straight segments" },
      { name: "adaptivePath", label: "Adaptive Path Steps", kind: "boolean", default: true, hint: "A ring also at every shape's level and every deformation point" },
      { name: "contour", label: "Contour", kind: "boolean", default: true, hint: "Each shape turns to face along the path; off, all keep the first one's facing" },
      { name: "banking", label: "Banking", kind: "boolean", default: true, hint: "Shapes carried round the path's turns without twisting; off, each keeps its Y as near up as it can" },
      { name: "constantCrossSection", label: "Constant Cross-Section", kind: "boolean", default: true, hint: "Shapes widened at a bend so the skin keeps its width" },
      { name: "linearInterpolation", label: "Linear Interpolation", kind: "boolean", default: false, hint: "Straight between shapes; off, a smooth curve through them" },
      { name: "flipNormals", label: "Flip Normals", kind: "boolean", default: false },
      { name: "quadSides", label: "Quad Sides", kind: "boolean", default: true, hint: "Quads between rings; off, triangles" },
      { name: "capStart", label: "Cap Start", kind: "boolean", default: true },
      { name: "capEnd", label: "Cap End", kind: "boolean", default: true },
      { name: "capType", label: "Cap Type", kind: "choice", choices: ["morph", "grid"], default: "morph", hint: "Grid is built as Morph for now" },
      { name: "smoothLength", label: "Smooth Length", kind: "boolean", default: true },
      { name: "smoothWidth", label: "Smooth Width", kind: "boolean", default: true },
      { name: "mapCoords", label: "Apply Mapping", kind: "boolean", default: false },
      { name: "lengthRepeat", label: "Length Repeat", kind: "number", default: 1 },
      { name: "widthRepeat", label: "Width Repeat", kind: "number", default: 1 },
      { name: "normalize", label: "Normalize", kind: "boolean", default: true, hint: "Mapping by length along the path and round the shapes; off, by ring and by point" },
      { name: "materialIds", label: "Generate Material IDs", kind: "boolean", default: true },
    ],
  },
  // Takes a shape: on a stack that starts from one (ModifierStack.fromShape).
  renderablespline: {
    label: "Renderable Spline",
    parameters: [
      { name: "thickness", label: "Thickness", kind: "number", unit: "length", min: 0, default: 1 },
      { name: "sides", label: "Sides", kind: "integer", min: 3, max: 100, default: 12 },
      { name: "angle", label: "Angle", kind: "number", unit: "degrees", default: 0 },
    ],
  },
  // Takes a shape: on a stack that starts from one (ModifierStack.fromShape).
  splinechamfer: {
    label: "Spline Chamfer",
    parameters: [
      { name: "amount", label: "Amount", kind: "number", unit: "length", min: 0, default: 1 },
      { name: "depth", label: "Depth", kind: "number", min: 0, max: 2, default: 0.5, hint: "0 cuts straight, 0.5 rounds as a fillet does" },
      { name: "useRadius", label: "Use Fixed Radius", kind: "boolean", default: false },
      { name: "useMinAngle", label: "Min Angle", kind: "boolean", default: true },
      { name: "minAngle", label: "Min Angle Value", kind: "number", unit: "degrees", default: 20 },
    ],
  },
  // Takes a shape: on a stack that starts from one (ModifierStack.fromShape).
  normalizespline: {
    label: "Normalize Spline",
    parameters: [
      { name: "length", label: "Seg Length", kind: "number", unit: "length", min: 0.001, default: 20 },
    ],
  },
  // Takes a shape: on a stack that starts from one (ModifierStack.fromShape).
  splinemirror: {
    label: "Spline Mirror",
    parameters: [
      { name: "axis", label: "Mirror Axis", kind: "choice", choices: ["x", "y", "z"], default: "x" },
      { name: "flip", label: "Flip", kind: "boolean", default: false },
      { name: "slice", label: "Slice Along Mirror", kind: "boolean", default: true },
      { name: "weld", label: "Weld Seam", kind: "boolean", default: true },
      { name: "threshold", label: "Threshold", kind: "number", unit: "length", min: 0, default: 10 },
    ],
  },
  // Its operations are made in the viewport (`editSpline`), not set by spinners.
  editspline: { label: "Edit Spline", parameters: [] },
};
