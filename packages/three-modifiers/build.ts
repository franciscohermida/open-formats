// Builds crates/geometry-wasm for the web and writes the bindings to pkg/, with the licences of the crates compiled
// into it (pkg/THIRD-PARTY-LICENSES.txt).
//
//   node build.ts [--dev]
//
// Needs the wasm32-unknown-unknown target and a wasm-bindgen-cli whose version matches the
// workspace's wasm-bindgen pin (Cargo.toml).
import { execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

import { thirdParty } from "../../scripts/licences.ts";

const root = join(import.meta.dirname, "..", "..");
const release = !process.argv.includes("--dev");
const env = { ...process.env, PATH: `${join(homedir(), ".cargo", "bin")}${process.platform === "win32" ? ";" : ":"}${process.env.PATH}` };
const run = (command: string, args: string[]) => execFileSync(command, args, { cwd: root, env, stdio: "inherit" });

run("cargo", ["build", "-p", "open-formats-geometry-wasm", "--target", "wasm32-unknown-unknown", ...(release ? ["--profile", "wasm"] : [])]);
run("wasm-bindgen", [
  "--target",
  "web",
  "--out-dir",
  join(import.meta.dirname, "pkg"),
  join(root, "target", "wasm32-unknown-unknown", release ? "wasm" : "debug", "open_formats_geometry_wasm.wasm"),
]);

writeFileSync(join(import.meta.dirname, "pkg", "THIRD-PARTY-LICENSES.txt"), thirdParty("open-formats-geometry-wasm"));
