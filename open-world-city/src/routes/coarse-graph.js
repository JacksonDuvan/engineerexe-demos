// @ts-check
// The coarse graph: keep only junctions (nodes with 3 or more links) and dead ends,
// and fold every chain of in-between nodes into one link that remembers its total
// cost and the low-level nodes it contains. Search the small graph, then expand
// ("refine") the answer back into low-level nodes.
import { findPath } from '../shared/astar.js';

/**
 * @typedef {import('../shared/road-graph.js').Edge & { via: number[] }} CoarseLink
 *   `via` lists the low-level nodes from the link's start to its end, both included.
 */

/**
 * @typedef {import('../shared/road-graph.js').Graph<CoarseLink> & {
 *   lowLevelId: Int32Array,
 *   coarseId: Int32Array,
 * }} CoarseGraph  `coarseId[lowLevelNode]` is -1 for nodes that were folded away.
 */

/**
 * @param {import('../shared/road-graph.js').Graph} road
 * @returns {CoarseGraph}
 */
export function buildCoarseGraph(road) {
  const isKept = (/** @type {number} */ node) => road.edges[node].length !== 2;
  const coarseId = new Int32Array(road.nodeCount).fill(-1);
  const kept = [];
  for (let node = 0; node < road.nodeCount; node++) {
    if (isKept(node)) coarseId[node] = kept.push(node) - 1;
  }
  const lowLevelId = Int32Array.from(kept);
  const edges = kept.map((node) =>
    road.edges[node].map((edge) => {
      const chain = followChain(road, node, edge, isKept);
      return { to: coarseId[chain.end], cost: chain.cost, via: chain.via };
    }),
  );
  const x = Float64Array.from(kept, (node) => road.x[node]);
  const y = Float64Array.from(kept, (node) => road.y[node]);
  return { nodeCount: kept.length, x, y, edges, maxSpeedMps: road.maxSpeedMps, lowLevelId, coarseId };
}

/**
 * Walk from a kept node along `first` until the next kept node.
 * @param {import('../shared/road-graph.js').Graph} road
 * @param {number} from
 * @param {import('../shared/road-graph.js').Edge} first
 * @param {(node: number) => boolean} isKept
 */
function followChain(road, from, first, isKept) {
  const via = [from, first.to];
  let cost = first.cost;
  let previous = from;
  let current = first.to;
  while (!isKept(current)) {
    const next = /** @type {import('../shared/road-graph.js').Edge} */ (
      road.edges[current].find((edge) => edge.to !== previous)
    );
    cost += next.cost;
    via.push(next.to);
    previous = current;
    current = next.to;
  }
  return { end: current, cost, via };
}

/** The low-level ids of every junction, i.e. every valid trip start or goal. */
export function junctions(/** @type {CoarseGraph} */ coarse) {
  return Array.from(coarse.lowLevelId);
}

/**
 * A* on the coarse graph, then refine the path back into low-level nodes.
 * @param {CoarseGraph} coarse
 * @param {number} start  low-level id of a junction
 * @param {number} goal   low-level id of a junction
 */
export function findCoarseRoute(coarse, start, goal) {
  const path = findPath(coarse, toCoarse(coarse, start), toCoarse(coarse, goal));
  if (!path) return null;
  const nodes = [start];
  for (const link of path.edges) nodes.push(...link.via.slice(1));
  return { nodes, cost: path.cost, expanded: path.expanded };
}

/** @param {CoarseGraph} coarse @param {number} node */
function toCoarse(coarse, node) {
  const id = coarse.coarseId[node];
  if (id < 0) throw new Error(`node ${node} is not a junction`);
  return id;
}
