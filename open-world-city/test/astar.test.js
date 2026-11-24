// @ts-check
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { MinHeap } from '../src/shared/min-heap.js';
import { findPath } from '../src/shared/astar.js';
import { createCity } from '../src/shared/city.js';
import { buildRoadGraph, edgeCost } from '../src/shared/road-graph.js';
import { createRandom, SEED } from '../src/shared/random.js';

test('the heap pops the smallest priority first', () => {
  const heap = new MinHeap();
  const priorities = [5, 1, 4, 1.5, 9, 0, 3, 3];
  priorities.forEach((priority, item) => heap.push(item, priority));
  assert.equal(heap.size, 8);
  const popped = [];
  while (heap.size > 0) popped.push(priorities[heap.pop()]);
  assert.deepEqual(popped, [0, 1, 1.5, 3, 3, 4, 5, 9]);
});

/**
 * A line of four nodes with a slow shortcut from 0 to 3.
 *   0 --1s-- 1 --1s-- 2 --1s-- 3,   and 0 --10s-- 3
 */
function lineGraph() {
  /** @type {import('../src/shared/road-graph.js').Edge[][]} */
  const edges = [[{ to: 1, cost: 1 }, { to: 3, cost: 10 }], [{ to: 0, cost: 1 }, { to: 2, cost: 1 }],
    [{ to: 1, cost: 1 }, { to: 3, cost: 1 }], [{ to: 2, cost: 1 }, { to: 0, cost: 10 }], []];
  return {
    nodeCount: 5,
    x: Float64Array.from([0, 1, 2, 3, 9]),
    y: new Float64Array(5),
    edges,
    maxSpeedMps: 1,
  };
}

test('A* takes the cheapest path, not the one with fewest links', () => {
  const result = findPath(lineGraph(), 0, 3);
  assert.ok(result);
  assert.deepEqual(result.nodes, [0, 1, 2, 3]);
  assert.equal(result.cost, 3);
  assert.deepEqual(result.edges.map((edge) => edge.to), [1, 2, 3]);
});

test('A* counts each node it pops from the open list', () => {
  const result = findPath(lineGraph(), 0, 3);
  assert.ok(result);
  assert.equal(result.expanded, 4);
});

test('a node reached again more cheaply is expanded only once', () => {
  // 0 -> 2 costs 5 directly but 2 through node 1, so node 2 is queued twice.
  const graph = {
    nodeCount: 4,
    x: new Float64Array(4),
    y: new Float64Array(4),
    edges: [[{ to: 1, cost: 1 }, { to: 2, cost: 5 }], [{ to: 2, cost: 1 }], [{ to: 3, cost: 10 }], []],
    maxSpeedMps: 1,
  };
  const result = findPath(graph, 0, 3);
  assert.ok(result);
  assert.deepEqual(result.nodes, [0, 1, 2, 3]);
  assert.equal(result.cost, 12);
  assert.equal(result.expanded, 4);
});

test('a trip to where you already are costs nothing', () => {
  assert.deepEqual(findPath(lineGraph(), 2, 2), { nodes: [2], edges: [], cost: 0, expanded: 1 });
});

test('an unreachable goal gives null', () => {
  assert.equal(findPath(lineGraph(), 0, 4), null);
});

test('on the city, A* matches Dijkstra (A* with a zero heuristic) and expands fewer nodes', () => {
  const road = buildRoadGraph(createCity({ seed: SEED }));
  const dijkstraGraph = { ...road, maxSpeedMps: Infinity };
  const random = createRandom(SEED);
  for (let trip = 0; trip < 10; trip++) {
    const start = random.integer(road.nodeCount);
    const goal = random.integer(road.nodeCount);
    const astar = findPath(road, start, goal);
    const dijkstra = findPath(dijkstraGraph, start, goal);
    assert.ok(astar && dijkstra);
    assert.ok(Math.abs(astar.cost - dijkstra.cost) < 1e-9);
    assert.ok(astar.expanded <= dijkstra.expanded);
    assert.equal(astar.nodes[0], start);
    assert.equal(astar.nodes.at(-1), goal);
    assert.ok(Math.abs(pathCost(road, astar.nodes) - astar.cost) < 1e-9);
  }
});

/** @param {import('../src/shared/road-graph.js').Graph} road @param {number[]} nodes */
function pathCost(road, nodes) {
  let total = 0;
  for (let i = 1; i < nodes.length; i++) total += edgeCost(road, nodes[i - 1], nodes[i]);
  return total;
}
