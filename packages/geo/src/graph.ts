// Shortest paths over a mesh's vertex graph, with a cost per vertex, and what is built from them: geodesic distance
// (how far along the surface, not through the wall), a path between two points, and a branching network grown out
// from roots to targets, each new branch joining whatever is already grown where that is cheapest. The network is
// what tendrils, roots, veins, cracks, rivers, cable looms or worn paths are made of.

import type { Graph } from "./mesh.ts";

/** A binary min-heap of (key, vertex), lazily deleted. */
class Heap {
  private k: number[] = [];
  private v: number[] = [];
  get size() {
    return this.k.length;
  }
  clear() {
    this.k.length = 0;
    this.v.length = 0;
  }
  push(key: number, val: number) {
    const k = this.k, v = this.v;
    let i = k.length;
    k.push(key);
    v.push(val);
    while (i > 0) {
      const p = (i - 1) >> 1;
      if (k[p]! <= key) break;
      k[i] = k[p]!;
      v[i] = v[p]!;
      i = p;
    }
    k[i] = key;
    v[i] = val;
  }
  /** The key of the vertex the last `pop` returned (kept here so a pop makes no pair to throw away). */
  key = 0;
  /** Takes the least: returns its vertex, and leaves its key in `key`. */
  pop(): number {
    const k = this.k, v = this.v;
    this.key = k[0]!;
    const top = v[0]!;
    const lk = k.pop()!, lv = v.pop()!;
    const n = k.length;
    if (n) {
      let i = 0;
      for (;;) {
        let c = 2 * i + 1;
        if (c >= n) break;
        if (c + 1 < n && k[c + 1]! < k[c]!) c++;
        if (k[c]! >= lk) break;
        k[i] = k[c]!;
        v[i] = v[c]!;
        i = c;
      }
      k[i] = lk;
      v[i] = lv;
    }
    return top;
  }
}

export interface PathOptions {
  /** A multiplier per vertex: an edge costs its length times the mean of its ends'. Infinity walls a vertex off. */
  cost?: Float32Array;
  /** Stop past this distance. */
  maxDist?: number;
}

export interface ShortestPaths {
  dist: Float64Array;
  /** The vertex each was reached from; −1 for a source or one never reached. */
  prev: Int32Array;
  /** Which source each was reached from. */
  source: Int32Array;
}

const edgeLen = (pos: Float32Array, a: number, b: number) =>
  Math.hypot(pos[a * 3]! - pos[b * 3]!, pos[a * 3 + 1]! - pos[b * 3 + 1]!, pos[a * 3 + 2]! - pos[b * 3 + 2]!);

/** Dijkstra from every source at once, each starting at its own distance (zero when not given). */
export function shortestPaths(g: Graph, pos: Float32Array, sources: number[], o: PathOptions & { start?: number[] } = {}): ShortestPaths {
  const dist = new Float64Array(g.n).fill(Infinity);
  const prev = new Int32Array(g.n).fill(-1);
  const source = new Int32Array(g.n).fill(-1);
  const h = new Heap();
  const max = o.maxDist ?? Infinity;
  const cost = o.cost;
  sources.forEach((s, i) => {
    const d0 = o.start?.[i] ?? 0;
    if (d0 < dist[s]!) {
      dist[s] = d0;
      source[s] = s;
      h.push(d0, s);
    }
  });
  while (h.size) {
    const u = h.pop(), d = h.key;
    if (d > dist[u]!) continue;
    if (d > max) break;
    const cu = cost ? cost[u]! : 1;
    for (let e = g.offsets[u]!; e < g.offsets[u + 1]!; e++) {
      const w = g.adj[e]!;
      const step = edgeLen(pos, u, w) * (cost ? 0.5 * (cu + cost[w]!) : 1);
      const nd = d + step;
      if (nd < dist[w]!) {
        dist[w] = nd;
        prev[w] = u;
        source[w] = source[u]!;
        h.push(nd, w);
      }
    }
  }
  return { dist, prev, source };
}

/** The vertices from a source to `v` along `prev`, source first. */
export function trace(prev: Int32Array, v: number): number[] {
  const out: number[] = [];
  for (let u = v; u >= 0; u = prev[u]!) out.push(u);
  return out.reverse();
}

export interface Network {
  /** Each grown vertex's parent toward its root; −1 for a root, −2 for a vertex not in the network. */
  parent: Int32Array;
  /** Distance from its root along the network (its age, for something that grows at a steady pace). */
  along: Float32Array;
  /** The grown vertices, in the order they joined. */
  members: number[];
  /** The targets reached, in the order they were. */
  reached: number[];
}

export interface NetworkOptions extends PathOptions {
  /**
   * How freely a branch joins what is already grown, 0–1. At 1 it joins wherever it is cheapest to reach, so branches
   * share long trunks and fork late; at 0 joining far from a root costs as much as growing that far again, so every
   * target runs nearly its own way back to a root and the network fans out from the roots.
   */
  share?: number;
}

/**
 * A network grown from roots out to targets: targets in order of how far they are from the roots, each joined by its
 * cheapest path to what has grown so far (a greedy Steiner tree; Takahashi and Matsuyama 1980). Shortest paths
 * computed one target at a time against the whole network, rather than all of them from the roots, are what make the
 * trunks: a later branch rides an earlier one as far as it can.
 */
export function growNetwork(g: Graph, pos: Float32Array, roots: number[], targets: number[], o: NetworkOptions = {}): Network {
  const share = o.share ?? 1;
  const parent = new Int32Array(g.n).fill(-2);
  const along = new Float32Array(g.n).fill(Infinity);
  const members: number[] = [];
  const reached: number[] = [];
  for (const r of roots)
    if (parent[r] === -2) {
      parent[r] = -1;
      along[r] = 0;
      members.push(r);
    }
  if (!members.length) return { parent, along, members, reached };
  // The targets nearest the roots first, so the network grows outward.
  const fromRoots = shortestPaths(g, pos, roots, o);
  const order = targets.filter((t) => Number.isFinite(fromRoots.dist[t]!)).sort((a, b) => fromRoots.dist[a]! - fromRoots.dist[b]!);
  const dist = new Float64Array(g.n).fill(Infinity);
  const prev = new Int32Array(g.n).fill(-1);
  const touched: number[] = [];
  const cost = o.cost;
  const h = new Heap();
  for (const t of order) {
    if (parent[t] !== -2) {
      reached.push(t);
      continue;
    }
    // Dijkstra from the target until no grown vertex can be reached more cheaply than the best found.
    for (const v of touched) {
      dist[v] = Infinity;
      prev[v] = -1;
    }
    touched.length = 0;
    dist[t] = 0;
    touched.push(t);
    h.push(0, t);
    let best = Infinity, join = -1;
    while (h.size) {
      const u = h.pop(), d = h.key;
      if (d > dist[u]!) continue;
      if (d >= best) break;
      if (parent[u] !== -2) {
        const total = d + (1 - share) * along[u]!;
        if (total < best) {
          best = total;
          join = u;
        }
        continue;
      }
      const cu = cost ? cost[u]! : 1;
      for (let e = g.offsets[u]!; e < g.offsets[u + 1]!; e++) {
        const w = g.adj[e]!;
        const nd = d + edgeLen(pos, u, w) * (cost ? 0.5 * (cu + cost[w]!) : 1);
        if (nd < dist[w]!) {
          if (dist[w] === Infinity) touched.push(w);
          dist[w] = nd;
          prev[w] = u;
          h.push(nd, w);
        }
      }
    }
    h.clear();
    if (join < 0) continue;
    // The search ran from the target, so `prev` leads from the join point back out to it: each vertex on the way
    // hangs off the one before.
    const path: number[] = [];
    for (let x = join; x >= 0; x = prev[x]!) path.push(x);
    for (let i = 1; i < path.length; i++) {
      const a = path[i - 1]!, b = path[i]!;
      if (parent[b] !== -2) continue;
      parent[b] = a;
      along[b] = along[a]! + edgeLen(pos, a, b);
      members.push(b);
    }
    reached.push(t);
  }
  return { parent, along, members, reached };
}

/** How many reached tips lie beyond each vertex of a network (a branch's flow, what its thickness follows). */
export function flowOf(net: Network, n: number): Float32Array {
  const flow = new Float32Array(n);
  const children = new Uint16Array(n);
  for (const v of net.members) if (net.parent[v]! >= 0) children[net.parent[v]!]!++;
  for (const v of net.members) if (children[v] === 0) flow[v] = 1;
  // Members joined in order, each after its parent: summing back to front adds every child before its parent.
  for (let i = net.members.length - 1; i >= 0; i--) {
    const v = net.members[i]!;
    const p = net.parent[v]!;
    if (p >= 0) flow[p]! += flow[v]!;
  }
  return flow;
}

/**
 * The network as runs of vertices between forks, roots and tips, each run root-side first: what a curve, a tube or a
 * chain of capsules is drawn along.
 */
export function chainsOf(net: Network, n: number): number[][] {
  const kids: number[][] = [];
  const childCount = new Uint16Array(n);
  for (const v of net.members) {
    const p = net.parent[v]!;
    if (p >= 0) childCount[p]!++;
  }
  const childrenOf = new Map<number, number[]>();
  for (const v of net.members) {
    const p = net.parent[v]!;
    if (p < 0) continue;
    const list = childrenOf.get(p);
    if (list) list.push(v);
    else childrenOf.set(p, [v]);
  }
  for (const v of net.members) {
    const p = net.parent[v]!;
    // A run starts at a root's child or at a fork's child.
    if (p < 0 || (net.parent[p] !== -1 && childCount[p] === 1)) continue;
    const run = [p, v];
    let u = v;
    while (childCount[u] === 1) {
      u = childrenOf.get(u)![0]!;
      run.push(u);
    }
    kids.push(run);
  }
  return kids;
}
