// Makes the versioned build other projects depend on: the WebAssembly built for release, the
// TypeScript compiled to JavaScript with its declarations, packed as one tarball. It is not published to npm;
// a project vendors the tarball and depends on it as a local file.
//
//   node release.ts [--to <folder>]
//
// The tarball is open-formats-three-modifiers-<version>.tgz, in release/ and, with --to, copied there too.
// The version is package.json's; the build records the commit it came from and whether the tree held
// changes beyond it (`openFormats` in the packed package.json), so a build from uncommitted work says so.
import { execFileSync } from "node:child_process";
import { createRequire } from "node:module";
import { copyFileSync, cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { releaseLicences } from "../../scripts/licences.ts";
import { join } from "node:path";

const here = import.meta.dirname;
const root = join(here, "..", "..");
const out = join(here, "release");
const shell = process.platform === "win32";
const run = (command: string, args: string[], cwd = here) => execFileSync(command, args, { cwd, stdio: "inherit", shell });
const read = (command: string, args: string[]) => execFileSync(command, args, { cwd: root, encoding: "utf8", shell }).trim();

const own = JSON.parse(readFileSync(join(here, "package.json"), "utf8")) as { name: string; version: string; description: string; peerDependencies: Record<string, string> };
const at = process.argv.indexOf("--to");
const to = at > 0 ? process.argv[at + 1] : undefined;

run("node", ["build.ts"]);
rmSync(out, { recursive: true, force: true });
mkdirSync(out, { recursive: true });
// the package's own compiler, run through node: `npx tsc` resolved its launcher to the wrong folder on Node 26.14
run(process.execPath, [createRequire(import.meta.url).resolve("typescript/bin/tsc"), "-p", "tsconfig.release.json"]);
cpSync(join(here, "pkg"), join(out, "pkg"), { recursive: true, filter: (path) => !path.endsWith(".gitignore") });

const commit = read("git", ["rev-parse", "--short", "HEAD"]);
const changed = read("git", ["status", "--porcelain", "--", "crates", "packages/three-modifiers/src", "packages/three-modifiers/build.ts"]) !== "";
const entry = (name: string) => ({ types: `./dist/${name}.d.ts`, default: `./dist/${name}.js` });
const licences = releaseLicences(out, "open-formats-geometry-wasm");
writeFileSync(
  join(out, "package.json"),
  `${JSON.stringify(
    {
      name: own.name,
      version: own.version,
      private: true,
      license: "(MIT OR Apache-2.0) AND Apache-2.0 AND MIT", // its WebAssembly includes manifold (Apache-2.0) and polystrata (MIT); see NOTICE
      type: "module",
      description: own.description,
      exports: { ".": entry("index"), "./parameters": entry("parameters") },
      files: ["dist", "pkg", ...licences],
      peerDependencies: own.peerDependencies,
      openFormats: { commit, changesBeyondCommit: changed },
    },
    null,
    2,
  )}\n`,
);
run("npm", ["pack", "--pack-destination", "."], out);
const tarball = `open-formats-three-modifiers-${own.version}.tgz`;
if (to) {
  mkdirSync(to, { recursive: true });
  copyFileSync(join(out, tarball), join(to, tarball));
}
console.log(`${tarball} from ${commit}${changed ? " with uncommitted changes" : ""}${to ? `, copied to ${to}` : ""}`);
