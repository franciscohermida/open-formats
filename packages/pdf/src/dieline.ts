// A page's paths by layer and stroke ink, and which of those groups are probably the dieline (moved here
// from the Lab so every reader takes dielines the same way).
// Packaging files mark it in no one way: the cartons surveyed use a
// "Dieline" layer, or spot colours called die, Dieline, CUTTER, Cut and Crease, CORTE, Off-cut,
// Profile or Artios_Crease. The guess goes by those names; the page lets the person correct it.
import type { PdfColor, PdfGeometry, PdfPath } from "./index.ts";

const DIELINE = /die|cut|crease|creasing|fold|perf|profile|corte|stanz|artios/i;
// ArtiosCAD also writes its dimensions and notes in spot colours of their own.
const NOT_DIELINE = /annotation|dimension|text/i;
// Inks that are never the dieline, even on a Dieline layer: a varnish-free area's hatching, and
// the registration colour of crop marks.
const NOT_DIELINE_INK = /annotation|dimension|text|varnish|registration|^all$/i;

export interface InkGroup {
  key: string;
  /** The layers' names, outermost first, joined with " / "; empty without layers. */
  layer: string;
  /** A spot colour's name, or the space and its values; for fills, `Fills`, or a spot colour's name and "(filled)". */
  ink: string;
  /** Stroked paths' colour, or null for a group of fills. */
  color: PdfColor | null;
  paths: PdfPath[];
  /** Thinnest and thickest stroke, in points. */
  widths: [number, number];
  dashed: boolean;
  /** Paths on layers that are off in the document's default view. */
  hidden: number;
  /** Whether the names say dieline. */
  guess: boolean;
}

/** A colour's name as a person would say it. */
export function inkName(color: PdfColor): string {
  if (color.names.length) return color.names.join(" + ");
  const values = color.components.map((c) => Math.round(c * 100)).join(" ");
  return color.space === "DeviceCMYK" ? `CMYK ${values}` : color.space === "DeviceGray" ? `Grey ${values}` : `${color.space.replace(/^Device/, "")} ${values}`;
}

/** Paths grouped by their layers and stroke ink, with the dieline groups first. */
export function inkGroups(geometry: PdfGeometry): InkGroup[] {
  const groups = new Map<string, InkGroup>();
  for (const path of geometry.paths) {
    const layer = path.layers.map((i) => geometry.layers[i]?.name ?? "?").join(" / ");
    const color = path.stroke?.color ?? null;
    // Fills in a spot colour kept apart by it: a die whose lines were outlined into thin filled shapes (Illustrator's
    // Outline Stroke) draws its cut and crease in their own inks that way.
    const spotFill = !color && path.fill?.names.length ? path.fill.names.join(" + ") : "";
    const ink = color ? inkName(color) : spotFill ? `${spotFill} (filled)` : "Fills";
    const key = `${path.layers.join("/")}|${ink}`;
    let group = groups.get(key);
    if (!group) {
      const named = (text: string) => DIELINE.test(text) && !NOT_DIELINE.test(text);
      const guess = (color !== null || spotFill !== "") && !NOT_DIELINE_INK.test(ink) && (named(layer) || named(ink));
      group = { key, layer, ink, color, paths: [], widths: [Infinity, 0], dashed: false, hidden: 0, guess };
      groups.set(key, group);
    }
    group.paths.push(path);
    if (path.stroke) {
      group.widths = [Math.min(group.widths[0], path.stroke.width), Math.max(group.widths[1], path.stroke.width)];
      group.dashed ||= path.stroke.dash.length > 0;
    }
    if (!path.visible) group.hidden++;
  }
  return [...groups.values()].sort((a, b) => Number(b.guess) - Number(a.guess) || Number(b.color !== null) - Number(a.color !== null) || b.paths.length - a.paths.length);
}

/** A CSS colour for a PDF colour; spot colours the reader cannot see through get `fallback`. */
export function cssColor(color: PdfColor | null, fallback: string): string {
  if (!color?.rgb) return fallback;
  const [r, g, b] = color.rgb.map((c) => Math.round(c * 255));
  return color.alpha < 1 ? `rgb(${r} ${g} ${b} / ${color.alpha})` : `rgb(${r} ${g} ${b})`;
}

const escape = (text: string) => text.replace(/[<>&"]/g, (c) => `&${{ "<": "lt", ">": "gt", "&": "amp", '"': "quot" }[c]};`);
const MM = 25.4 / 72;
/** A width-0 stroke is the thinnest line a device draws; SVG would draw nothing. 0.25 pt instead. */
export const HAIRLINE = 0.25;

type Matrix = [number, number, number, number, number, number];

/**
 * How the page is shown: `/Rotate` turns it clockwise for viewing. The matrix takes page space
 * (points, y down from the MediaBox's top left) to the turned page's, as a canvas transform
 * (a, b, c, d, e, f); `size` is the turned page's width and height.
 */
export function pageTurn(geometry: PdfGeometry): { matrix: Matrix; size: [number, number] } {
  const [l, t, r, b] = geometry.boxes.media;
  const [w, h] = [r - l, b - t];
  switch (((geometry.rotate % 360) + 360) % 360) {
    case 90:
      return { matrix: [0, 1, -1, 0, h + t, -l], size: [h, w] };
    case 180:
      return { matrix: [-1, 0, 0, -1, w + l, h + t], size: [w, h] };
    case 270:
      return { matrix: [0, -1, 1, 0, -t, w + l], size: [h, w] };
    default:
      return { matrix: [1, 0, 0, 1, -l, -t], size: [w, h] };
  }
}

/** A point through a matrix. */
export const apply = (m: Matrix, [x, y]: [number, number]): [number, number] => [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]];

/** A box's corners through a matrix, as left, top, right, bottom. */
export function turnedBox(m: Matrix, [l, t, r, b]: [number, number, number, number]): [number, number, number, number] {
  const [[x0, y0], [x1, y1]] = [apply(m, [l, t]), apply(m, [r, b])];
  return [Math.min(x0, x1), Math.min(y0, y1), Math.max(x0, x1), Math.max(y0, y1)];
}

/**
 * The chosen groups as an SVG the size of the page in millimetres, turned as viewers show it, one
 * `<g>` per group named by its layer and ink (Illustrator takes the id as the group's name),
 * coordinates in points as the PDF has them. Stroked paths keep only their line; a group of
 * fills keeps its fills.
 */
export function dielineSvg(geometry: PdfGeometry, groups: InkGroup[]): string {
  const { matrix, size } = pageTurn(geometry);
  const [tl, tt, tr, tb] = turnedBox(matrix, geometry.boxes.trim);
  const out = [
    `<svg xmlns="http://www.w3.org/2000/svg" width="${(size[0] * MM).toFixed(3)}mm" height="${(size[1] * MM).toFixed(3)}mm" viewBox="0 0 ${size[0]} ${size[1]}">`,
    `<rect id="trim" x="${tl}" y="${tt}" width="${tr - tl}" height="${tb - tt}" fill="none" stroke="none"/>`,
    `<g transform="matrix(${matrix.join(" ")})">`,
  ];
  const ids = new Set<string>(["trim"]);
  for (const group of groups) {
    const base = (group.layer ? `${group.layer} ${group.ink}` : group.ink).replace(/\s+/g, "_");
    let id = base;
    for (let n = 2; ids.has(id); n++) id = `${base}_${n}`;
    ids.add(id);
    out.push(`<g id="${escape(id)}" data-layer="${escape(group.layer)}" data-ink="${escape(group.ink)}" fill="none" stroke="${cssColor(group.color, "#e0007a")}">`);
    for (const path of group.paths) {
      const s = path.stroke;
      if (!s) {
        const fill = path.fill ? cssColor(path.fill, "#999") : "none";
        out.push(`<path d="${path.d}" fill="${fill}" fill-rule="${path.fillRule}" stroke="none"/>`);
        continue;
      }
      const dash = s.dash.length ? ` stroke-dasharray="${s.dash.join(" ")}" stroke-dashoffset="${s.dashPhase}"` : "";
      out.push(`<path d="${path.d}" stroke-width="${s.width || HAIRLINE}" stroke-linecap="${s.cap}" stroke-linejoin="${s.join}" stroke-miterlimit="${s.miterLimit}"${dash}/>`);
    }
    out.push("</g>");
  }
  out.push("</g>", "</svg>");
  return out.join("\n");
}

/** Points as millimetres, for reading. */
export const mm = (points: number) => points * MM;
