// @ts-check
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createCity } from '../src/shared/city.js';
import { buildRoadGraph, NODE_SPACING_M, edgeCost } from '../src/shared/road-graph.js';
import { SEED } from '../src/shared/random.js';

const city = createCity({ seed: SEED });
const road = buildRoadGraph(city);

test('a node every 10 m: each open 100 m segment adds 9 intermediate nodes', () => {
  assert.equal(NODE_SPACING_M, 10);
  assert.equal(road.nodeCount, city.intersectionCount + 9 * city.openSegments.length);
});

test('the node spacing can change: 25 m gives 3 in-between nodes per segment, 5 m gives 19', () => {
  const coarser = buildRoadGraph(city, 25);
  const finer = buildRoadGraph(city, 5);
  assert.equal(coarser.nodeCount, city.intersectionCount + 3 * city.openSegments.length);
  assert.equal(finer.nodeCount, city.intersectionCount + 19 * city.openSegments.length);
  assert.ok(coarser.edges[city.intersectionCount].every((edge) => Math.abs(edge.cost - 25 / (30 / 3.6)) < 1e-9 || Math.abs(edge.cost - 25 / (50 / 3.6)) < 1e-9));
});

test('intersections keep their ids and positions', () => {
  assert.equal(road.x[34], 100); // row 1, column 1
  assert.equal(road.y[34], 100);
  assert.equal(road.x[32], 3200); // row 0, last column
  assert.equal(road.y[32], 0);
});

test('every edge is 10 m long and exists in both directions', () => {
  for (let node = 0; node < road.nodeCount; node++) {
    for (const edge of road.edges[node]) {
      const length = Math.hypot(road.x[node] - road.x[edge.to], road.y[node] - road.y[edge.to]);
      assert.ok(Math.abs(length - 10) < 1e-9);
      assert.equal(edgeCost(road, edge.to, node), edge.cost);
    }
  }
});

test('edge cost is the travel time in seconds: 1.2 s on a street, 0.72 s on an avenue', () => {
  const street = city.openSegments.find((segment) => !segment.isAvenue);
  const avenue = city.openSegments.find((segment) => segment.isAvenue);
  assert.ok(street && avenue);
  assert.ok(hasCost(street.from, 1.2));
  assert.ok(hasCost(avenue.from, 0.72));
});

test('intermediate nodes have exactly two links; the fastest speed is the avenue speed', () => {
  for (let node = city.intersectionCount; node < road.nodeCount; node++) {
    assert.equal(road.edges[node].length, 2);
  }
  assert.equal(road.maxSpeedMps, 50 / 3.6);
});

test('a closed segment has no road: its two intersections are not linked through it', () => {
  const closed = city.closedSegments[0];
  const reachableInTenSteps = walkStraight(closed.from, closed.to);
  assert.equal(reachableInTenSteps, false);
});

test('edgeCost of two nodes that are not linked is Infinity', () => {
  assert.equal(edgeCost(road, 0, 1088), Infinity);
});

/** @param {number} node @param {number} cost */
function hasCost(node, cost) {
  return road.edges[node].some((edge) => Math.abs(edge.cost - cost) < 1e-12);
}

/**
 * Follow the straight line of nodes from one intersection towards another.
 * @param {number} from @param {number} to
 */
function walkStraight(from, to) {
  const dx = Math.sign(road.x[to] - road.x[from]) * 10;
  const dy = Math.sign(road.y[to] - road.y[from]) * 10;
  let node = from;
  for (let step = 0; step < 10; step++) {
    const next = road.edges[node].find(
      (edge) => road.x[edge.to] === road.x[node] + dx && road.y[edge.to] === road.y[node] + dy,
    );
    if (!next) return false;
    node = next.to;
  }
  return node === to;
}
