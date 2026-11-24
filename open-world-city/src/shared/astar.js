// @ts-check
// A* search (Hart, Nilsson & Raphael, 1968) on any Graph.
// Heuristic: straight-line distance / fastest speed. No edge is faster than that,
// so the estimate never overstates the remaining time (it is admissible).
import { MinHeap } from './min-heap.js';

/**
 * @template {import('./road-graph.js').Edge} E
 * @typedef {object} PathResult
 * @property {number[]} nodes  start .. goal
 * @property {E[]} edges       the edge taken into each node after the start
 * @property {number} cost     total travel time in seconds
 * @property {number} expanded nodes popped from the open list
 */

/**
 * @template {import('./road-graph.js').Edge} E
 * @param {import('./road-graph.js').Graph<E>} graph
 * @param {number} start
 * @param {number} goal
 * @returns {PathResult<E> | null}  null when the goal cannot be reached
 */
export function findPath(graph, start, goal) {
  const estimate = (/** @type {number} */ node) =>
    Math.hypot(graph.x[node] - graph.x[goal], graph.y[node] - graph.y[goal]) / graph.maxSpeedMps;
  const costSoFar = new Float64Array(graph.nodeCount).fill(Infinity);
  /** @type {(E | undefined)[]} */
  const arrivedBy = new Array(graph.nodeCount);
  const cameFrom = new Int32Array(graph.nodeCount);
  const done = new Uint8Array(graph.nodeCount);
  const open = new MinHeap();
  costSoFar[start] = 0;
  open.push(start, estimate(start));
  let expanded = 0;
  while (open.size > 0) {
    const node = open.pop();
    if (done[node]) continue; // a stale, more expensive copy of a node already expanded
    done[node] = 1;
    expanded++;
    if (node === goal) return { ...tracePath(cameFrom, arrivedBy, start, goal), cost: costSoFar[goal], expanded };
    for (const edge of graph.edges[node]) {
      const cost = costSoFar[node] + edge.cost;
      if (cost >= costSoFar[edge.to]) continue;
      costSoFar[edge.to] = cost;
      cameFrom[edge.to] = node;
      arrivedBy[edge.to] = edge;
      open.push(edge.to, cost + estimate(edge.to));
    }
  }
  return null;
}

/**
 * @template E
 * @param {Int32Array} cameFrom @param {(E | undefined)[]} arrivedBy
 * @param {number} start @param {number} goal
 */
function tracePath(cameFrom, arrivedBy, start, goal) {
  const nodes = [goal];
  /** @type {E[]} */
  const edges = [];
  for (let node = goal; node !== start; node = cameFrom[node]) {
    nodes.push(cameFrom[node]);
    edges.push(/** @type {E} */ (arrivedBy[node]));
  }
  return { nodes: nodes.reverse(), edges: edges.reverse() };
}
