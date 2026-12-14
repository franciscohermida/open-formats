// Typed access to open-formats-pdf, compiled to WebAssembly (run `pnpm build` first): the vector
// art of PDF pages, for reading a packaging dieline or any linework from a file.
import init, { PdfDocument } from "../pkg/open_formats_pdf_wasm.js";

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

let ready: Promise<unknown> | undefined;

export function loadPdf(): Promise<unknown> {
  ready ??= init(nodeWasm("../pkg/open_formats_pdf_wasm_bg.wasm"));
  return ready;
}

/** Left, top, right, bottom in page space: points, y down from the MediaBox's top left corner. */
export type Box = [number, number, number, number];

/** A drawing command in page space. */
export type Command = ["M", number, number] | ["L", number, number] | ["C", number, number, number, number, number, number] | ["Z"];

/** A colour as the page sets it. */
export interface PdfColor {
  /** `DeviceGray`, `DeviceRGB`, `DeviceCMYK`, `Separation`, `DeviceN`, `ICCBased`, `Lab`, `Indexed`, `Pattern`… */
  space: string;
  /** A Separation's or DeviceN's colourants (`CutContour`, `Crease`, `PANTONE 301 C`), or a Pattern's resource name. */
  names: string[];
  /** As set: tints (0 to 1) for Separation and DeviceN, CMYK values, grey… */
  components: number[];
  /** What it looks like, when the reader can tell (device spaces; Separation through an exponential tint transform). */
  rgb: [number, number, number] | null;
  /** The constant alpha in effect. */
  alpha: number;
}

export interface PdfPath {
  /** Indices into `layers` of the layers it is drawn in, outermost first. */
  layers: number[];
  /** Whether those layers are on in the document's default configuration. */
  visible: boolean;
  /** SVG path data in page space (`M`, `L`, `C`, `Z`, absolute); `commands(d)` gives it as numbers. */
  d: string;
  closed: boolean;
  fill: PdfColor | null;
  fillRule: "nonzero" | "evenodd";
  stroke: {
    color: PdfColor;
    /** In page points (scaled by the transform). */
    width: number;
    /** Dash and gap lengths in page points; empty for a solid line. */
    dash: number[];
    dashPhase: number;
    cap: "butt" | "round" | "square";
    join: "miter" | "round" | "bevel";
    miterLimit: number;
  } | null;
}

export interface PdfGeometry {
  page: number;
  /** Missing boxes default as the spec says (CropBox to MediaBox, the rest to the CropBox). Points to mm: × 25.4 / 72. */
  boxes: { media: Box; crop: Box; trim: Box; bleed: Box; art: Box };
  /** `/Rotate` in degrees, not applied to the coordinates. */
  rotate: number;
  /** The optional-content groups, with their default state and parent in the layer panel's order. */
  layers: { name: string; on: boolean; parent: number | null }[];
  paths: PdfPath[];
  /** Images met, never decoded. */
  images: number;
  warnings: string[];
}

export class PdfFile {
  readonly #doc: PdfDocument;

  private constructor(doc: PdfDocument) {
    this.#doc = doc;
  }

  /**
   * Opens a PDF; an `.ai` file saved PDF compatible is one too (its layers are the PDF's).
   * Colours' `rgb` sees CMYK through the document's own profiles: an ICCBased space's, and for
   * DeviceCMYK the output intent's (PDF/X names one), else `cmykProfile` (ICC bytes, such as
   * Adobe's USWebCoatedSWOP.icc), else the naive formula.
   */
  static async open(bytes: Uint8Array, options: { cmykProfile?: Uint8Array } = {}): Promise<PdfFile> {
    await loadPdf();
    return new PdfFile(PdfDocument.open(bytes, options.cmykProfile));
  }

  /** The output intent's CMYK profile (ICC bytes), when the document names one. */
  get outputProfile(): Uint8Array | undefined {
    return this.#doc.output_profile();
  }

  get pageCount(): number {
    return this.#doc.page_count();
  }

  /**
   * A page's vector art: every painted path with its layers, colours, width and dash, in page
   * space. Text is left out; images are counted, never decoded. With `tolerance` (points), curves
   * come back as straight segments within it.
   */
  geometry(options: { page?: number; tolerance?: number } = {}): PdfGeometry {
    return JSON.parse(this.#doc.geometry(options.page ?? 0, options.tolerance ?? 0)) as PdfGeometry;
  }

  free(): void {
    this.#doc.free();
  }
}

/** A path's SVG data (as `PdfPath.d` writes it) as drawing commands. */
export function commands(d: string): Command[] {
  const out: Command[] = [];
  for (const [, op, args] of d.matchAll(/([MLCZ])([^MLCZ]*)/g)) {
    const n = args!.trim() ? args!.trim().split(" ").map(Number) : [];
    if (op === "M" || op === "L") out.push([op, n[0]!, n[1]!]);
    else if (op === "C") out.push(["C", n[0]!, n[1]!, n[2]!, n[3]!, n[4]!, n[5]!]);
    else out.push(["Z"]);
  }
  return out;
}

// Paths grouped by layer and stroke ink, the dieline guessed from their names, and the chosen
// groups as an SVG: `inkGroups`, `dielineSvg` and the page's turn (`pageTurn`).
export * from "./dieline.ts";

// A die as pieces: `guessRoles`, `diePaths`, `dieOf`, `readDie`, `readPanels` (die.ts), on plane geometry from `@open-formats/geo/plane`.
export * from "./die.ts";
