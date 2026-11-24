// @ts-check
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createCity } from '../src/shared/city.js';
import { buildRoadGraph, edgeCost } from '../src/shared/road-graph.js';
import { findPath } from '../src/shared/astar.js';
import { createRandom, SEED } from '../src/shared/random.js';
import { buildCoarseGraph, findCoarseRoute, junctions } from '../src/routes/coarse-graph.js';
import { pickTrips } from '../src/routes/trips.js';

const road = buildRoadGraph(createCity({ seed: SEED }));
const coarse = buildCoarseGraph(road);

/** @param {number[]} nodes */
function pathCost(nodes) {
  let total = 0;
  for (let i = 1; i < nodes.length; i++) total += edgeCost(road, nodes[i - 1], nodes[i]);
  return total;
}

test('a 2 x 2 block city keeps 5 junctions; the corners fold into the links', () => {
  const small = buildCoarseGraph(buildRoadGraph(createCity({ seed: SEED, blocksPerSide: 2, closedFraction: 0 })));
  assert.equal(small.nodeCount, 5); // 4 edge midpoints (3 links) + the centre (4 links)
  const linkCount = small.edges.reduce((sum, links) => sum + links.length, 0);
  assert.equal(linkCount, 16); // 8 two-way links
  const aroundCorner = small.edges.flat().filter((link) => link.via.length === 21);
  assert.equal(aroundCorner.length, 8); // 2 segments x 10 edges, 21 low-level nodes
  // Row 0 and column 0 are avenues (0.72 s per 10 m); the other streets take 1.2 s per 10 m.
  const costs = aroundCorner.map((link) => Math.round(link.cost * 100) / 100).sort((a, b) => a - b);
  assert.deepEqual(costs, [14.4, 14.4, 19.2, 19.2, 19.2, 19.2, 24, 24]);
});

test('only intersections survive: every coarse node is a junction or a dead end', () => {
  assert.ok(coarse.nodeCount < 33 * 33);
  for (const node of junctions(coarse)) {
    assert.ok(node < 33 * 33);
    assert.notEqual(road.edges[node].length, 2);
  }
  assert.equal(junctions(coarse).length, coarse.nodeCount);
});

test('each coarse link remembers its low-level nodes and their total cost', () => {
  coarse.edges.forEach((links, from) => {
    for (const link of links) {
      assert.equal(link.via[0], coarse.lowLevelId[from]);
      assert.equal(link.via.at(-1), coarse.lowLevelId[link.to]);
      assert.ok(Math.abs(pathCost(link.via) - link.cost) < 1e-9);
      assert.equal(coarse.x[link.to], road.x[link.via.at(-1) ?? -1]);
    }
  });
});

test('coarse route + refine costs exactly what direct A* costs, on many seeded trips', () => {
  const random = createRandom(SEED);
  const all = junctions(coarse);
  for (let trip = 0; trip < 60; trip++) {
    const start = all[random.integer(all.length)];
    const goal = all[random.integer(all.length)];
    const direct = findPath(road, start, goal);
    const viaCoarse = findCoarseRoute(coarse, start, goal);
    assert.ok(direct && viaCoarse);
    assert.ok(Math.abs(direct.cost - viaCoarse.cost) < 1e-9);
    assert.equal(viaCoarse.nodes[0], start);
    assert.equal(viaCoarse.nodes.at(-1), goal);
    assert.ok(Math.abs(pathCost(viaCoarse.nodes) - viaCoarse.cost) < 1e-9);
    assert.ok(viaCoarse.expanded <= direct.expanded);
  }
});

test('a coarse route to the start itself is just the start', () => {
  const start = junctions(coarse)[0];
  assert.deepEqual(findCoarseRoute(coarse, start, start), { nodes: [start], cost: 0, expanded: 1 });
});

test('no coarse route between two places that are not connected', () => {
  const islands = { nodeCount: 2, x: Float64Array.from([0, 50]), y: new Float64Array(2), edges: [[], []], maxSpeedMps: 1 };
  assert.equal(findCoarseRoute(buildCoarseGraph(islands), 0, 1), null);
});

test('the coarse graph only routes between junctions', () => {
  const intermediate = 33 * 33 + 4;
  assert.throws(() => findCoarseRoute(coarse, intermediate, junctions(coarse)[0]), /not a junction/);
  assert.throws(() => findCoarseRoute(coarse, junctions(coarse)[0], intermediate), /not a junction/);
});

test('long trips are far enough apart and deterministic', () => {
  const trips = pickTrips(road, junctions(coarse), 50, 1500, createRandom(SEED));
  assert.equal(trips.length, 50);
  for (const { start, goal } of trips) {
    assert.ok(Math.hypot(road.x[start] - road.x[goal], road.y[start] - road.y[goal]) >= 1500);
  }
  assert.deepEqual(pickTrips(road, junctions(coarse), 50, 1500, createRandom(SEED)), trips);
});

test('a trip may be exactly the minimum distance apart', () => {
  const trips = pickTrips(road, [0, 15], 1, 1500, createRandom(SEED));
  assert.equal(trips.length, 1);
});
