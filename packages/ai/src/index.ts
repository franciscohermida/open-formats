// Typed access to open-formats-ai, compiled to WebAssembly (run `pnpm build` first).
import init, { AiDocument } from "../pkg/open_formats_ai_wasm.js";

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

type Rgb = [number, number, number];

export type AiItem =
  | { kind: "path"; name: string; anchors: number; bounds: [number, number, number, number] | null; fill: Rgb | null; stroke: { color: Rgb; width: number } | null }
  | { kind: "group"; name: string; count: number; items: AiItem[] }
  | { kind: "text"; name: string; text: string | null; area: [number, number, number, number] | null }
  /** An embedded raster; `matrix` places its pixels in the artwork (see the reader's docs). */
  | { kind: "image"; name: string; width: number; height: number; channels: number; matrix: [number, number, number, number, number, number] }
  /**
   * A linked file placed in the artwork, as the file stores it. `bounds` are the file's own (y
   * down); a point (x, y) of them lands at (a x + c y + tx, b x + d y + ty) in the artwork (y up).
   * `mirrored` when a d − b c is positive; `turn` in degrees counter-clockwise, after the mirror.
   */
  | {
      kind: "placed";
      name: string;
      path: string;
      relative: string | null;
      matrix: [number, number, number, number, number, number];
      bounds: [number, number, number, number];
      artBounds: [number, number, number, number];
      mirrored: boolean;
      turn: number;
      rotation: number | null;
    }
  | AiLayer;

export interface AiLayer {
  kind: "layer";
  name: string;
  visible: boolean;
  locked: boolean;
  /** The layer's highlight colour, 0 to 255. */
  color: Rgb;
  /** How many items it holds; `items` lists at most 200, top first. */
  count: number;
  items: AiItem[];
}

export interface AiSummary {
  /** Illustrator's major version that saved it (30 is Illustrator 2026). */
  creatorVersion: number | null;
  /** Media boxes of the PDF part's pages, x0 y0 x1 y1 in points. */
  pages: [number, number, number, number][];
  /** Whether the PDF part draws anything (false when saved without PDF compatibility). */
  pdfContent: boolean;
  /** Bytes of Illustrator's own data, decompressed. */
  privateSize: number;
  /** Rects are left, top, right, bottom in Illustrator's coordinates (y up). */
  artboards: { name: string; rect: [number, number, number, number] }[];
  /** The frame `privateSvg` draws: the artboard active when saved, left, bottom, right, top (y up). */
  frame: [number, number, number, number] | null;
  /** Left, top, right, bottom around everything visible, or null when nothing is. */
  artBox: [number, number, number, number] | null;
  /** Top first, as the Layers panel shows them. */
  layers: AiLayer[];
}

let ready: Promise<unknown> | undefined;

export function loadAi(): Promise<unknown> {
  ready ??= init(nodeWasm("../pkg/open_formats_ai_wasm_bg.wasm"));
  return ready;
}

type Matrix = [number, number, number, number, number, number];

/** A pattern paint: the swatch's name, and the matrix that places its tile. */
export interface AiPatternPaint {
  name: string;
  matrix: Matrix;
  /** x, y, scale x, scale y, angle, reflect, reflect angle, shear, shear axis, as stored. */
  params: number[];
}

/**
 * A gradient paint: its swatch (in `AiGeometry.gradients`), and the matrix from its unit space to
 * the output space. The ramp runs from (0, 0) to (1, 0) and colours stay the same along unit y; a
 * radial gradient's unit circle is its outer ring, `focal` its highlight when off the centre. In
 * SVG: `gradientUnits="userSpaceOnUse"`, `x1=0 y1=0 x2=1 y2=0` (or `cx=0 cy=0 r=1`) and this
 * matrix as `gradientTransform`.
 */
export interface AiGradientPaint {
  name: string;
  type: "linear" | "radial";
  matrix: Matrix;
  focal: [number, number] | null;
}

/**
 * A gradient swatch. Each stop sits at `offset` (0 to 1) along the ramp; `midpoint` (0 to 1 of the
 * way to the next stop) is where the two mix half and half.
 */
export interface AiGradient {
  name: string;
  type: "linear" | "radial";
  stops: { offset: number; midpoint: number; color: Rgb; ink: AiInk; opacity: number }[];
}

/**
 * A colour as Illustrator's program sets it: `rgb` as seen (a tint mixed toward white), and the
 * process CMYK values, a grey level, or a custom colour's name and tint (1 full strength).
 */
export interface AiInk {
  rgb: Rgb;
  cmyk: [number, number, number, number] | null;
  gray: number | null;
  spot: { name: string; tint: number } | null;
}

export type AiShape =
  | {
      kind: "path";
      name: string;
      /** SVG path data. */
      d: string;
      closed: boolean;
      /** Decides a compound path's holes. */
      fillRule: "nonzero" | "evenodd";
      fill: Rgb | null;
      /** The fill's colour as the file defines it. */
      fillInk: AiInk | null;
      fillPattern: AiPatternPaint | null;
      /** A gradient fill; `fill` is then its first stop's colour. */
      fillGradient: AiGradientPaint | null;
      stroke: {
        color: Rgb;
        /** The stroke's colour as the file defines it: a dieline's `Cut` or `Crease` by name. */
        ink: AiInk | null;
        width: number;
        cap: "butt" | "round" | "projecting";
        join: "miter" | "round" | "bevel";
        miterLimit: number;
        /** Dash and gap lengths; empty for a solid line. */
        dash: number[];
        dashOffset: number;
        pattern: AiPatternPaint | null;
        gradient: AiGradientPaint | null;
      } | null;
      opacity: number;
    }
  | {
      kind: "group";
      name: string;
      /** The clipping path's SVG data, for a clip group. */
      clip: string | null;
      /** An art style with live effects on the group; its drawn look (this group) already shows them. */
      style: string | null;
      effects: AiEffect[];
      items: AiShape[];
    }
  | { kind: "layer"; name: string; visible: boolean; locked: boolean; printing: boolean; style: string | null; effects: AiEffect[]; items: AiShape[] }
  | {
      kind: "text";
      name: string;
      text: string | null;
      area: string | null;
      /** The rest is there when the file's text data holds the story's layout. */
      frame?: "point" | "area" | "onPath";
      /** Area or path type's outline, SVG path data. */
      outline?: string;
      /** Where the first line starts: its baseline's start for left-aligned point type. */
      anchor?: [number, number];
      /** From the layout's coordinates (x along the line, y down) to the space. */
      matrix?: Matrix;
      /** The baseline's turn, degrees counter-clockwise as seen. */
      turn?: number;
      justify?: "left" | "right" | "center" | "justify";
      /** Each laid-out line's start; its words when the story breaks into those lines (point type). */
      lines?: { text: string; at: [number, number] }[];
      /** Sizes in points as Illustrator reports them (the frame's scale applied). */
      runs?: { text: string; font: string | null; size: number; leading: number | null; tracking: number; fill: Rgb | null }[];
    }
  | { kind: "image"; name: string; path: string | null; width: number; height: number; channels: number; /** Pixel (x, y), rows down, to the space. */ matrix: Matrix }
  | {
      kind: "placed";
      name: string;
      path: string;
      relative: string | null;
      /** The linked file's own bounds (y down): left, top, right, bottom. */
      bounds: [number, number, number, number];
      /** A point of `bounds` to the space. */
      matrix: Matrix;
      mirrored: boolean;
      turn: number;
      rotation: number | null;
    };

/**
 * A live effect from an art style on a layer or group, as stored: a plan set's Assets and Walls layers
 * carry `{ filter: "Adobe Outer Glow", title: "Outer Glow", params: { opac: 0.3, blur: 2, blnd: 1 },
 * colors: { sclr: [0, 0, 0] }, blend: "multiply" }` (blur in points).
 */
export interface AiEffect {
  filter: string;
  title: string;
  params: Record<string, number>;
  /** RGB 0 to 1, by key (`sclr`: the glow's or shadow's colour). */
  colors: Record<string, Rgb>;
  /** The `blnd` parameter's blend mode, in CSS's names. */
  blend: string | null;
}

export interface AiGeometry {
  space: "artboard" | "document";
  artboard: number | null;
  artboards: { name: string; rect: [number, number, number, number] }[];
  /** Tile bounds are left, bottom, right, top in the pattern's own coordinates (y up). */
  patterns: { index: number; name: string; bounds: [number, number, number, number]; tile: [number, number]; items: AiShape[] }[];
  gradients: AiGradient[];
  /** Top first. */
  layers: { name: string; visible: boolean; locked: boolean; printing: boolean; style: string | null; effects: AiEffect[]; items: AiShape[] }[];
}

export class AiFile {
  readonly summary: AiSummary;
  readonly #doc: AiDocument;

  private constructor(doc: AiDocument) {
    this.#doc = doc;
    this.summary = JSON.parse(doc.summary()) as AiSummary;
  }

  /**
   * Opens a file. `maxBytes` is the most its editing data may decompress to (256 MB by default),
   * a guard against files built to inflate without end; large plates need more (a plan set's reach 500
   * MB). WebAssembly holds at most 4 GB: the file, its decompressed data and what is read from it.
   *
   * Process CMYK is seen through the profile the file embeds; `cmykProfile` (ICC bytes, such as
   * Adobe's USWebCoatedSWOP.icc, Illustrator's North American default) stands in for a file that
   * embeds none, as Illustrator's working CMYK space does. Without either, CMYK is converted by the
   * naive formula, far off for saturated colours.
   */
  static async open(bytes: Uint8Array, options: { maxBytes?: number; cmykProfile?: Uint8Array } = {}): Promise<AiFile> {
    await loadAi();
    return new AiFile(AiDocument.open(bytes, options.maxBytes ?? 0, options.cmykProfile));
  }

  /** The CMYK profile the file embeds (ICC bytes), to read another file of the same job with. */
  get cmykProfile(): Uint8Array | undefined {
    return this.#doc.cmyk_profile();
  }

  /** A page of the PDF part as SVG, drawn by hayro. */
  pageSvg(index = 0): string {
    return this.#doc.page_svg(index);
  }

  /** The visible artwork drawn from Illustrator's own data (paths, embedded images, clipping, opacity; text not yet), framed by the artboard active when saved. */
  privateSvg(): string {
    return this.#doc.private_svg();
  }

  /**
   * Every layer's artwork with its full geometry, and the document's pattern swatches. With
   * `artboard`, points are that artboard's: from its top left, y down, as on the page; without it,
   * the document's own (y up, as scripting's document coordinates). Every matrix maps a point
   * (x, y) to (m0 x + m2 y + m4, m1 x + m3 y + m5) in that space; a pattern's own artwork stays in
   * the pattern's coordinates and its paint's matrix places it.
   */
  geometry(options: { artboard?: number } = {}): AiGeometry {
    return JSON.parse(this.#doc.geometry(options.artboard ?? -1)) as AiGeometry;
  }

  /** The first raster in a pattern's tile (a texture swatch's picture) as PNG bytes; empty if it has none. */
  patternTexture(index: number): Uint8Array<ArrayBuffer> {
    return new Uint8Array(this.#doc.pattern_texture(index).buffer as ArrayBuffer);
  }

  free(): void {
    this.#doc.free();
  }
}
