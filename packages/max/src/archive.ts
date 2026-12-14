// A scene archive: the .zip that 3ds Max's File > Archive writes (the scene, every file it uses,
// and a list of them), or any zip of a scene with its maps. Read with the platform's own
// DecompressionStream, so nothing is added to the bundle; entries are only inflated when asked,
// so a large archive costs its central directory until a file is wanted.
//
// Stored (0) and deflated (8) entries are read, with ZIP64 sizes and offsets. Encrypted entries
// and other methods are listed but refuse to open.

export interface ArchiveEntry {
  /** Path inside the archive, with forward slashes. */
  path: string;
  /** Bytes once inflated. */
  size: number;
  /** Inflates the entry. */
  bytes(): Promise<Uint8Array<ArrayBuffer>>;
}

const END = 0x06054b50;
const END64_LOCATOR = 0x07064b50;
const END64 = 0x06064b50;
const CENTRAL = 0x02014b50;
const LOCAL = 0x04034b50;

/** The files in a zip, folders left out. Throws when the bytes are not a zip. */
export function readArchive(zip: Uint8Array): ArchiveEntry[] {
  const view = new DataView(zip.buffer, zip.byteOffset, zip.byteLength);
  const u16 = (at: number) => view.getUint16(at, true);
  const u32 = (at: number) => view.getUint32(at, true);
  const u64 = (at: number) => Number(view.getBigUint64(at, true));

  // The end record sits in the last 22 bytes plus up to 64 KB of comment.
  let end = -1;
  for (let at = zip.length - 22; at >= Math.max(0, zip.length - 22 - 0xffff); at--) {
    if (u32(at) === END) {
      end = at;
      break;
    }
  }
  if (end < 0) throw new Error("not a zip: no end of central directory");
  let count = u16(end + 10);
  let start = u32(end + 16);
  if (end >= 20 && u32(end - 20) === END64_LOCATOR) {
    const record = u64(end - 20 + 8);
    if (u32(record) !== END64) throw new Error("ZIP64 end record missing");
    count = u64(record + 32);
    start = u64(record + 48);
  }

  const utf8 = new TextDecoder();
  // Names without the UTF-8 flag are in the old DOS code page; its ASCII half is the same.
  const latin = new TextDecoder("latin1");
  const entries: ArchiveEntry[] = [];
  let at = start;
  for (let k = 0; k < count; k++) {
    if (u32(at) !== CENTRAL) throw new Error(`central directory entry ${k} is damaged`);
    const flags = u16(at + 8);
    const method = u16(at + 10);
    let packed = u32(at + 20);
    let size = u32(at + 24);
    const nameLength = u16(at + 28);
    const extraLength = u16(at + 30);
    const commentLength = u16(at + 32);
    let local = u32(at + 42);
    const nameBytes = zip.subarray(at + 46, at + 46 + nameLength);
    const path = ((flags & 0x800) !== 0 ? utf8 : latin).decode(nameBytes).replaceAll("\\", "/");
    // ZIP64 extra field: the 64-bit values, in order, for each 32-bit one that is all ones.
    for (let e = at + 46 + nameLength; e + 4 <= at + 46 + nameLength + extraLength; ) {
      const id = u16(e);
      const length = u16(e + 2);
      if (id === 1) {
        let field = e + 4;
        if (size === 0xffffffff) (size = u64(field)), (field += 8);
        if (packed === 0xffffffff) (packed = u64(field)), (field += 8);
        if (local === 0xffffffff) local = u64(field);
      }
      e += 4 + length;
    }
    at += 46 + nameLength + extraLength + commentLength;
    if (path.endsWith("/")) continue;
    entries.push({
      path,
      size,
      async bytes() {
        if (u32(local) !== LOCAL) throw new Error(`${path}: local header missing`);
        if ((flags & 1) !== 0) throw new Error(`${path} is encrypted`);
        const from = local + 30 + u16(local + 26) + u16(local + 28);
        const data = zip.slice(from, from + packed);
        if (method === 0) return data;
        if (method !== 8) throw new Error(`${path}: compression method ${method} is not read`);
        const stream = new Blob([data]).stream().pipeThrough(new DecompressionStream("deflate-raw"));
        return new Uint8Array(await new Response(stream).arrayBuffer());
      },
    });
  }
  return entries;
}
