// @ts-check
// The low-level road graph: a node every 10 m along every open street.
// A 100 m segment becomes intersection + 9 intermediate nodes + intersection.
import { intersectionPosition } from './city.js';

export const NODE_SPACING_M = 10;

/**
 * A directed link to a neighbour; cost is the travel time in seconds.
 * @typedef {{ to: number, cost: number }} Edge
 */

/**
 * The shape A* searches. Node ids index the position arrays and `edges`.
 * @template {Edge} [E=Edge]
 * @typedef {object} Graph
 * @property {number} nodeCount
 * @property {Float64Array} x  metres
 * @property {Float64Array} y  metres
 * @property {E[][]} edges     outgoing edges per node
 * @property {number} maxSpeedMps  fastest speed on any edge, for the A* heuristic
 */

/**
 * Intersections keep their city ids (0 .. intersectionCount - 1);
 * intermediate nodes are numbered after them, segment by segment.
 * @param {import('./city.js').City} city
 * @param {number} [nodeSpacingM]  must divide the block size
 * @returns {Graph}
 */
export function buildRoadGraph(city, nodeSpacingM = NODE_SPACING_M) {
  const steps = city.blockSizeM / nodeSpacingM; // edges per segment
  /** @type {{ x: number, y: number }[]} */
  const positions = Array.from({ length: city.intersectionCount }, (_, id) => intersectionPosition(city, id));
  /** @type {Edge[][]} */
  const edges = positions.map(() => []);
  for (const segment of city.openSegments) {
    const cost = nodeSpacingM / (segment.speedKmh / 3.6);
    const from = positions[segment.from];
    const to = positions[segment.to];
    let previous = segment.from;
    for (let step = 1; step < steps; step++) {
      const fraction = step / steps;
      edges.push([]);
      const node = positions.push({ x: from.x + fraction * (to.x - from.x), y: from.y + fraction * (to.y - from.y) }) - 1;
      link(edges, previous, node, cost);
      previous = node;
    }
    link(edges, previous, segment.to, cost);
  }
  return {
    nodeCount: positions.length,
    x: Float64Array.from(positions, (point) => point.x),
    y: Float64Array.from(positions, (point) => point.y),
    edges,
    maxSpeedMps: Math.max(...city.openSegments.map((segment) => segment.speedKmh)) / 3.6,
  };
}

/**
 * Cost of the edge from `from` to `to`, or Infinity when they are not linked.
 * @param {Graph} graph @param {number} from @param {number} to
 */
export function edgeCost(graph, from, to) {
  const edge = graph.edges[from].find((candidate) => candidate.to === to);
  return edge ? edge.cost : Infinity;
}

/** @param {Edge[][]} edges @param {number} a @param {number} b @param {number} cost */
function link(edges, a, b, cost) {
  edges[a].push({ to: b, cost });
  edges[b].push({ to: a, cost });
}
