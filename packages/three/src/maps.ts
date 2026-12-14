// Finding a scene's maps among files the app was given, the way 3ds Max finds a missing map in
// its project's search paths: by file name, ignoring case. A scene stores each map's path as it
// was on the machine that saved it, so the folder rarely matches, but the name does. When several
// files share the name, the one whose folders match the most of the stored path's last folders
// wins: `textures/wood/oak.jpg` beats `textures/metal/oak.jpg` for a stored `job\wood\oak.jpg`.
//
//   const maps = new MapFinder();
//   maps.add(files);                       // File objects, e.g. from a folder input or a drop
//   new MAXLoader().parse(bytes, { resolveTexture: maps.resolve });
//
// Each found file gets an object URL, made once and kept until `dispose()`.

/** A file the finder may hand out: its path within whatever was added, and its contents. */
export interface MapFile {
  /** Path with folders, such as `textures/wood/oak.jpg`; at least the file name. */
  path: string;
  file: Blob;
}

type Stored = { path: string | null; resolved?: string | null };

const parts = (path: string) => path.toLowerCase().split(/[\\/]+/).filter(Boolean);

export class MapFinder {
  readonly #byName = new Map<string, MapFile[]>();
  readonly #urls = new Map<Blob, string>();

  constructor(files: Iterable<MapFile> = []) {
    this.add(files);
  }

  /** Adds files to look in. A later file with the same path as an earlier one stands beside it. */
  add(files: Iterable<MapFile>): void {
    for (const file of files) {
      const name = parts(file.path).pop();
      if (!name) continue;
      const list = this.#byName.get(name) ?? [];
      list.push(file);
      this.#byName.set(name, list);
    }
  }

  /** How many files it holds. */
  get size(): number {
    let n = 0;
    for (const list of this.#byName.values()) n += list.length;
    return n;
  }

  /** The file for a stored path (or the path Max resolved it to), or undefined. */
  find(map: Stored): MapFile | undefined {
    for (const stored of [map.resolved, map.path]) {
      if (!stored) continue;
      const wanted = parts(stored);
      const candidates = this.#byName.get(wanted.at(-1) ?? "");
      if (!candidates?.length) continue;
      let best = candidates[0]!;
      let bestScore = -1;
      for (const candidate of candidates) {
        const have = parts(candidate.path);
        let score = 0;
        while (score < have.length && score < wanted.length && have[have.length - 1 - score] === wanted[wanted.length - 1 - score]) score++;
        if (score > bestScore) [best, bestScore] = [candidate, score];
      }
      return best;
    }
    return undefined;
  }

  /** A URL for the map's file, or undefined: the shape MAXLoader's `resolveTexture` takes. */
  resolve = (map: Stored): string | undefined => {
    const found = this.find(map);
    if (!found) return undefined;
    let url = this.#urls.get(found.file);
    if (!url) {
      url = URL.createObjectURL(found.file);
      this.#urls.set(found.file, url);
    }
    return url;
  };

  /** Lets go of the URLs handed out; textures already loaded from them keep their images. */
  dispose(): void {
    for (const url of this.#urls.values()) URL.revokeObjectURL(url);
    this.#urls.clear();
  }
}
