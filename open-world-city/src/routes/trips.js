// @ts-check
// Seeded random trips between junctions that are at least some distance apart.

/** @typedef {{ start: number, goal: number }} Trip */

/**
 * Draws start/goal pairs from `candidates` whose straight-line distance is at
 * least `minDistanceM`. At least one such pair must exist.
 * @param {import('../shared/road-graph.js').Graph} graph
 * @param {number[]} candidates
 * @param {number} count
 * @param {number} minDistanceM
 * @param {import('../shared/random.js').Random} random
 * @returns {Trip[]}
 */
export function pickTrips(graph, candidates, count, minDistanceM, random) {
  /** @type {Trip[]} */
  const trips = [];
  while (trips.length < count) {
    const start = candidates[random.integer(candidates.length)];
    const goal = candidates[random.integer(candidates.length)];
    const distance = Math.hypot(graph.x[start] - graph.x[goal], graph.y[start] - graph.y[goal]);
    if (distance >= minDistanceM) trips.push({ start, goal });
  }
  return trips;
}
