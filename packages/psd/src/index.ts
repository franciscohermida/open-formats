// Typed access to open-formats-psd, compiled to WebAssembly (run `pnpm build` first).
import init, { PsdDocument } from "../pkg/open_formats_psd_wasm.js";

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

export type LayerKind = "pixel" | "group" | "text" | "smart object" | "shape" | "fill" | "adjustment";

export interface PsdLayer {
  /** Record index in the file; layer records run bottom to top. */
  index: number;
  name: string;
  kind: LayerKind;
  visible: boolean;
  /** 0 to 255. */
  opacity: number;
  blendMode: string;
  /** In document pixels; right and bottom are exclusive. Empty for groups and adjustments. */
  rect: { left: number; top: number; right: number; bottom: number };
  /** For text layers: the text (paragraphs end in "\r") and its transform (xx, xy, yx, yy, tx, ty). */
  text: { text: string; transform: [number, number, number, number, number, number] } | null;
  /** For groups: their layers, top first. */
  children?: PsdLayer[];
}

export interface PsdSummary {
  width: number;
  height: number;
  /** Bits per channel. */
  depth: number;
  colorMode: string;
  /** "Psd" or "Psb". */
  format: string;
  channels: number;
  layerCount: number;
  /** Whether the file carries a merged composite (Photoshop's "Maximize compatibility"). */
  hasComposite: boolean;
  /** Top first, as Photoshop's Layers panel lists them. */
  layers: PsdLayer[];
}

/** A smart object: where its content is placed, and the file embedded in it. */
export interface SmartObject {
  /** Record index of its layer. */
  layer: number;
  /** The embedded file's id; layers showing the same file share it. */
  id: string;
  /** Where the content's corners land: top left, top right, bottom right, bottom left. */
  corners: [[number, number], [number, number], [number, number], [number, number]];
  /** The content's edge as placed, through the warp: points around it, top, right, bottom, left. */
  outline: [number, number][];
  /** The content's size in its own pixels. */
  size: [number, number];
  /** The content's pixels per inch, when recorded. */
  resolution: number | null;
  /** "none", "mesh" (a custom warp, drawn), or a preset warp's name (not drawn). */
  warp: string;
  /** Whether smart filters run over it (not drawn). */
  filters: boolean;
  /** The embedded file, or null when it is linked from outside the document. */
  file: { name: string; type: string; bytes: number } | null;
}

let ready: Promise<unknown> | undefined;

/** Loads the WebAssembly module once. */
export function loadPsd(): Promise<unknown> {
  ready ??= init(nodeWasm("../pkg/open_formats_psd_wasm_bg.wasm"));
  return ready;
}

export interface FlattenOptions {
  width?: number;
  height?: number;
  /** Largest side; the picture is never enlarged to reach it. */
  maxSide?: number;
  /**
   * "saved": the composite Photoshop saved in the file; "layers": drawn from the layers;
   * "auto" (the default): the saved one when the file has it.
   */
  source?: "saved" | "layers" | "auto";
}

export interface Flattened {
  width: number;
  height: number;
  /** Drawn from the layers rather than taken from the saved composite. */
  fromLayers: boolean;
  /**
   * What a drawing from the layers leaves out or approximates, one sentence per kind naming the
   * layers ("layer effects not drawn: Shadow"). Empty when it follows every layer.
   */
  approximations: string[];
}

/** The size {@link PsdFile.flatten} gives for a document of `width` × `height`. */
export function flattenSize(width: number, height: number, options: FlattenOptions): [number, number] {
  let [w, h] = [width, height];
  if (options.width && options.height) [w, h] = [options.width, options.height];
  else if (options.width) [w, h] = [options.width, (height * options.width) / width];
  else if (options.height) [w, h] = [(width * options.height) / height, options.height];
  if (options.maxSide && Math.max(w, h) > options.maxSide) {
    const k = options.maxSide / Math.max(w, h);
    [w, h] = [w * k, h * k];
  }
  return [Math.max(1, Math.round(w)), Math.max(1, Math.round(h))];
}

export class PsdFile {
  summary: PsdSummary;
  readonly #doc: PsdDocument;

  private constructor(doc: PsdDocument) {
    this.#doc = doc;
    this.summary = JSON.parse(doc.summary()) as PsdSummary;
  }

  /**
   * Replaces a text layer's words (paragraphs separated by "\r" or "\n"), keeping its first
   * paragraph and character style. Photoshop shows the new words once it redraws the layer: on
   * any edit of it, or from a script that sets each text layer's contents to themselves.
   */
  setText(index: number, text: string): void {
    this.#doc.set_text(index, text);
    this.summary = JSON.parse(this.#doc.summary()) as PsdSummary;
  }

  /** Every smart object, in layer order. */
  smartObjects(): SmartObject[] {
    return JSON.parse(this.#doc.smart_objects()) as SmartObject[];
  }

  /** The bytes of the file a smart object embeds (by its `id`). */
  embeddedFile(id: string): Uint8Array<ArrayBuffer> {
    return new Uint8Array(this.#doc.embedded_file(id).buffer as ArrayBuffer);
  }

  /**
   * Replaces a smart object's contents: `file` is embedded as it is, and `rgba` (its pixels,
   * decoded by the caller) is drawn into the same corners, through the same warp, on every layer
   * showing that file. Photoshop opens the result with the new contents inside, and the saved
   * composite (what other programs show) is redrawn from the layers where they changed. Returns
   * what that drawing approximates (see {@link Flattened.approximations}).
   */
  replaceSmartObject(layer: number, contents: { file: Uint8Array; name: string; type: string; rgba: Uint8Array | Uint8ClampedArray; width: number; height: number }): string[] {
    const rgba = contents.rgba instanceof Uint8Array ? contents.rgba : new Uint8Array(contents.rgba.buffer, contents.rgba.byteOffset, contents.rgba.byteLength);
    const notes = JSON.parse(this.#doc.replace_smart_object(layer, contents.file, contents.name, contents.type, rgba, contents.width, contents.height)) as string[];
    this.summary = JSON.parse(this.#doc.summary()) as PsdSummary;
    return notes;
  }

  /**
   * The document as one picture, as RGBA. Its size: `width` and `height` as given (one alone
   * keeps the proportions), else the document's own, shrunk to fit `maxSide` when that is
   * smaller. A smaller size is area-averaged from the full one.
   */
  flatten(options: FlattenOptions = {}): Flattened & { rgba: Uint8ClampedArray<ArrayBuffer> } {
    const { info, bytes } = this.#flatten(options, false);
    return { ...info, rgba: new Uint8ClampedArray(bytes.buffer as ArrayBuffer) };
  }

  /** {@link flatten} as a PNG file, carrying the document's resolution scaled to the new size. */
  flattenPng(options: FlattenOptions = {}): Flattened & { png: Uint8Array<ArrayBuffer> } {
    const { info, bytes } = this.#flatten(options, true);
    return { ...info, png: new Uint8Array(bytes.buffer as ArrayBuffer) };
  }

  #flatten(options: FlattenOptions, png: boolean): { info: Flattened; bytes: Uint8Array } {
    const [width, height] = flattenSize(this.summary.width, this.summary.height, options);
    const result = this.#doc.flatten(width, height, options.source ?? "auto", png);
    try {
      return { info: JSON.parse(result.info) as Flattened, bytes: result.take_bytes() };
    } finally {
      result.free();
    }
  }

  /** The file as it is now, ready to save; untouched parts are written back byte for byte. */
  toBytes(): Uint8Array<ArrayBuffer> {
    return new Uint8Array(this.#doc.to_bytes().buffer as ArrayBuffer);
  }

  static async open(bytes: Uint8Array): Promise<PsdFile> {
    await loadPsd();
    return new PsdFile(PsdDocument.open(bytes));
  }

  /** The merged composite as RGBA, `width` × `height`. */
  composite(): Uint8ClampedArray<ArrayBuffer> {
    return new Uint8ClampedArray(this.#doc.composite().buffer as ArrayBuffer);
  }

  /** One layer's pixels as RGBA over its own `rect`. */
  layerPixels(index: number): Uint8ClampedArray<ArrayBuffer> {
    return new Uint8ClampedArray(this.#doc.layer_pixels(index).buffer as ArrayBuffer);
  }

  free(): void {
    this.#doc.free();
  }
}

/** Every layer, depth first, top first, with its depth in the tree. */
export function flattenLayers(layers: PsdLayer[], depth = 0): { layer: PsdLayer; depth: number }[] {
  return layers.flatMap((layer) => [{ layer, depth }, ...flattenLayers(layer.children ?? [], depth + 1)]);
}
