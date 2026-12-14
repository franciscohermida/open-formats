// What a release tarball carries about licences: the project's own (LICENSE-MIT, LICENSE-APACHE, NOTICE) and, for a
// package with WebAssembly, every crate compiled into it with its licence texts (THIRD-PARTY-LICENSES.txt).
// Each package's build.ts also writes that list to pkg/THIRD-PARTY-LICENSES.txt, for whoever ships its pkg/ folder.
//
//   node scripts/licences.ts <crate>            prints the third-party list for a wasm crate (open-formats-pdf-wasm)
//
// The list comes from `cargo metadata` for wasm32: the crate's normal dependencies, followed through the resolved
// graph, each with its licence expression and the licence files in its own folder. A crate with none says so, so a
// gap shows rather than passing silently.
import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { delimiter, dirname, join } from "node:path";

const root = join(import.meta.dirname, "..");

interface Package {
  id: string;
  name: string;
  version: string;
  license: string | null;
  authors: string[];
  repository: string | null;
  manifest_path: string;
  source: string | null;
  targets: { kind: string[] }[];
}
interface Node {
  id: string;
  deps: { pkg: string; dep_kinds: { kind: string | null }[] }[];
}

/** The crates compiled into `crate` for wasm32, itself and the workspace's own left out. */
function compiledInto(crate: string): Package[] {
  const meta = JSON.parse(
    execFileSync("cargo", ["metadata", "--format-version", "1", "--filter-platform", "wasm32-unknown-unknown"], {
      cwd: root,
      // As the builds find it, when cargo is installed but not on PATH.
      env: { ...process.env, PATH: `${join(homedir(), ".cargo", "bin")}${delimiter}${process.env.PATH}` },
      encoding: "utf8",
      maxBuffer: 1 << 28,
    }),
  ) as { packages: Package[]; resolve: { nodes: Node[] } };
  const byId = new Map(meta.packages.map((p) => [p.id, p]));
  const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
  const start = meta.packages.find((p) => p.name === crate && p.source === null);
  if (!start) throw new Error(`no workspace crate ${crate}`);
  const seen = new Set<string>([start.id]);
  const queue = [start.id];
  while (queue.length) {
    for (const dep of nodes.get(queue.shift()!)?.deps ?? []) {
      // Normal dependencies only: build scripts and tests are not in the WebAssembly.
      if (!dep.dep_kinds.some((k) => k.kind === null) || seen.has(dep.pkg)) continue;
      // A procedural macro runs in the compiler; neither it nor what it uses ends up in the WebAssembly.
      if (byId.get(dep.pkg)?.targets.some((t) => t.kind.includes("proc-macro"))) continue;
      seen.add(dep.pkg);
      queue.push(dep.pkg);
    }
  }
  return [...seen]
    .map((id) => byId.get(id)!)
    .filter((p) => p.source !== null || existsLicence(p))
    .filter((p) => p.id !== start.id)
    .sort((a, b) => a.name.localeCompare(b.name));
}

/** A workspace crate counts as third-party when it carries a licence of its own (a copy of someone else's code). */
function existsLicence(p: Package): boolean {
  return licenceFiles(p).length > 0 && p.name !== "open-formats";
}

function licenceFiles(p: Package): string[] {
  const dir = dirname(p.manifest_path);
  return readdirSync(dir)
    .filter((f) => /^(licen[cs]e|copying|notice|unlicense)/i.test(f))
    .sort()
    .map((f) => join(dir, f));
}

/** A crate's authors as a copyright holder, their e-mail addresses left out. */
const holder = (p: Package) =>
  p.authors.length ? p.authors.map((a) => a.replace(/\s*<[^>]*>/, "")).join(", ") : `the ${p.name} authors`;

const BSD_3_CLAUSE = `Copyright (c) <holder>

Redistribution and use in source and binary forms, with or without modification, are permitted provided that the
following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following
   disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following
   disclaimer in the documentation and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its contributors may be used to endorse or promote
   products derived from this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES,
INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY,
WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.`;

/** For a crate that ships no licence file: the standard text of each licence its expression names, the MIT one with
 * the crate's authors as its copyright line. A licence it doesn't know stops the list, so a gap can't pass silently. */
function standardTexts(p: Package): string[] {
  const ids = (p.license ?? "").split(/\s+(?:OR|AND|WITH)\s+|[()\/]/).map((s) => s.trim()).filter(Boolean);
  if (!ids.length) throw new Error(`${p.name} ${p.version} has no licence file and declares no licence`);
  const out = ["", "(no licence file in the crate; the standard text of each licence it declares follows)"];
  for (const id of ids) {
    if (id === "MIT") {
      const text = readFileSync(join(root, "LICENSE-MIT"), "utf8").replace(/^Copyright .*$/m, `Copyright (c) ${holder(p)}`);
      out.push("", "--- MIT (standard text)", "", text.trim());
    } else if (id === "BSD-3-Clause") {
      out.push("", "--- BSD-3-Clause (standard text)", "", BSD_3_CLAUSE.replace("<holder>", holder(p)));
    } else if (id === "Apache-2.0") {
      out.push("", "--- Apache-2.0 (standard text)", "", readFileSync(join(root, "LICENSE-APACHE"), "utf8").trim());
    } else {
      throw new Error(`${p.name} ${p.version} has no licence file, and scripts/licences.ts has no standard text for ${id}`);
    }
  }
  return out;
}

export function thirdParty(crate: string): string {
  const out = [
    `Crates compiled into ${crate}'s WebAssembly, with their licences.`,
    "Its own code is open-formats' (https://github.com/franciscohermida/open-formats), under the MIT License or",
    "the Apache License, Version 2.0, at your option. Generated by scripts/licences.ts from cargo metadata.",
    "",
  ];
  for (const p of compiledInto(crate)) {
    out.push("=".repeat(80), `${p.name} ${p.version}`, `License: ${p.license ?? "(not declared)"}`);
    if (p.repository) out.push(`Repository: ${p.repository}`);
    const files = licenceFiles(p);
    if (!files.length) out.push(...standardTexts(p));
    for (const f of files) out.push("", `--- ${f.slice(dirname(p.manifest_path).length + 1)}`, "", readFileSync(f, "utf8").trim());
    out.push("");
  }
  return `${out.join("\n")}\n`;
}

/** Copies the project's licences into a release folder, and the third-party list when `crate` is given. Returns
 * the file names, for the packed package.json's `files`. */
export function releaseLicences(out: string, crate?: string): string[] {
  const names = ["LICENSE-MIT", "LICENSE-APACHE", "NOTICE"];
  for (const name of names) copyFileSync(join(root, name), join(out, name));
  if (crate) {
    writeFileSync(join(out, "THIRD-PARTY-LICENSES.txt"), thirdParty(crate));
    names.push("THIRD-PARTY-LICENSES.txt");
  }
  return names;
}

if (import.meta.filename === process.argv[1] || process.argv[1]?.endsWith("licences.ts")) {
  const crate = process.argv[2];
  if (!crate) {
    console.error("usage: node scripts/licences.ts <crate>");
    process.exit(1);
  }
  process.stdout.write(thirdParty(crate));
}
