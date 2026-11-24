// @ts-check
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createCity } from '../src/shared/city.js';
import { buildRoadGraph, edgeCost } from '../src/shared/road-graph.js';
import { createRandom, SEED } from '../src/shared/random.js';
import { buildCoarseGraph, findCoarseRoute, junctions } from '../src/routes/coarse-graph.js';
import {
  createTraffic,
  createCar,
  advanceCar,
  carPosition,
  replan,
  stepTraffic,
  REPLAN_EVERY_FRAMES,
} from '../src/budget/traffic.js';

const road = buildRoadGraph(createCity({ seed: SEED }));
const coarse = buildCoarseGraph(road);

/** @param {number[]} path */
function isDrivable(path) {
  return path.every((node, i) => i === 0 || edgeCost(road, path[i - 1], node) < Infinity);
}

const FIRST = junctions(coarse)[0];
const OTHER = junctions(coarse)[40];

/** A car on a fresh route between two known junctions. */
function carFromFirstToOther() {
  const traffic = createTraffic(road, coarse, 0, createRandom(SEED));
  const car = createCar(coarse, FIRST, OTHER);
  traffic.cars.push(car);
  return { traffic, car };
}

test('cars start at a junction with a drivable route that ends at a junction', () => {
  const traffic = createTraffic(road, coarse, 300, createRandom(SEED));
  assert.equal(traffic.cars.length, 300);
  for (const car of traffic.cars) {
    assert.ok(coarse.coarseId[car.path[0]] >= 0);
    assert.ok(coarse.coarseId[car.path.at(-1) ?? -1] >= 0);
    assert.notEqual(car.path[0], car.path.at(-1));
    assert.ok(isDrivable(car.path));
    assert.deepEqual([car.edge, car.secondsOnEdge], [0, 0]);
  }
});

test('a car moves along its edges by their travel time', () => {
  const { car } = carFromFirstToOther();
  const firstCost = edgeCost(road, car.path[0], car.path[1]);
  advanceCar(road, car, firstCost / 2);
  const start = carPosition(road, car);
  const a = { x: road.x[car.path[0]], y: road.y[car.path[0]] };
  const b = { x: road.x[car.path[1]], y: road.y[car.path[1]] };
  assert.deepEqual(start, { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 });
  advanceCar(road, car, firstCost);
  assert.equal(car.edge, 1);
  assert.ok(Math.abs(car.secondsOnEdge - firstCost / 2) < 1e-12);
});

test('a car reaching the exact end of an edge moves on to the next one', () => {
  const { car } = carFromFirstToOther();
  advanceCar(road, car, edgeCost(road, car.path[0], car.path[1]));
  assert.deepEqual([car.edge, car.secondsOnEdge], [1, 0]);
});

test('a car between two nodes is on the straight line between them', () => {
  const diagonal = {
    nodeCount: 2,
    x: Float64Array.from([0, 10]),
    y: Float64Array.from([4, 24]),
    edges: [[{ to: 1, cost: 2 }], [{ to: 0, cost: 2 }]],
    maxSpeedMps: 1,
  };
  assert.deepEqual(carPosition(diagonal, { path: [0, 1], edge: 0, secondsOnEdge: 0.5 }), { x: 2.5, y: 9 });
});

test('a car that reaches the end of its route waits there', () => {
  const { car } = carFromFirstToOther();
  advanceCar(road, car, 1e6);
  assert.equal(car.edge, car.path.length - 1);
  assert.equal(car.secondsOnEdge, 0);
  assert.deepEqual(carPosition(road, car), { x: road.x[OTHER], y: road.y[OTHER] });
});

test('replanning never moves the car: it keeps driving the edge it is on', () => {
  const { traffic, car } = carFromFirstToOther();
  advanceCar(road, car, 0.1);
  const before = carPosition(road, car);
  const edgeNow = car.path[1];
  // A goal whose own route from FIRST would leave by a different edge.
  const goal = /** @type {number} */ (
    junctions(coarse).find((junction) => findCoarseRoute(coarse, FIRST, junction)?.nodes[1] !== edgeNow)
  );
  replan(traffic, car, goal);
  assert.equal(car.path[1], edgeNow);
  assert.deepEqual(carPosition(road, car), before);
});

test('replanning keeps the stretch to the next junction, then follows the new coarse route', () => {
  const { traffic, car } = carFromFirstToOther();
  advanceCar(road, car, 0.1); // a little way down the first edge
  const nextJunction = car.path.find((node, i) => i > 0 && coarse.coarseId[node] >= 0);
  const goal = junctions(coarse).at(-1) ?? -1;
  replan(traffic, car, goal);
  assert.equal(car.edge, 0);
  assert.ok(Math.abs(car.secondsOnEdge - 0.1) < 1e-12);
  assert.equal(car.path[0], FIRST);
  assert.ok(car.path.includes(/** @type {number} */ (nextJunction)));
  assert.equal(car.path.at(-1), goal);
  assert.ok(isDrivable(car.path));
});

test('a car that already arrived replans from where it stands', () => {
  const { traffic, car } = carFromFirstToOther();
  advanceCar(road, car, 1e6);
  replan(traffic, car, FIRST);
  assert.equal(car.path[0], OTHER);
  assert.equal(car.path.at(-1), FIRST);
  assert.ok(isDrivable(car.path));
  advanceCar(road, car, 1e6); // now parked at FIRST, the very first junction (coarse id 0)
  replan(traffic, car, OTHER);
  assert.equal(coarse.coarseId[FIRST], 0);
  assert.deepEqual([car.path[0], car.path.at(-1)], [FIRST, OTHER]);
});

test('no cars, no work', () => {
  const traffic = createTraffic(road, coarse, 0, createRandom(SEED));
  assert.deepEqual(stepTraffic(traffic, 0, 1 / 30), { replans: 0, expanded: 0 });
});

test('even in a tiny city with 5 junctions, no car is given a trip to where it already is', () => {
  const tinyRoad = buildRoadGraph(createCity({ seed: SEED, blocksPerSide: 2, closedFraction: 0 }));
  const traffic = createTraffic(tinyRoad, buildCoarseGraph(tinyRoad), 60, createRandom(SEED));
  assert.ok(traffic.cars.every((car) => car.path.length > 1));
});

test('each frame 1/60 of the cars ask for a new route, and every car moves', () => {
  assert.equal(REPLAN_EVERY_FRAMES, 60);
  const traffic = createTraffic(road, coarse, 300, createRandom(SEED));
  const before = traffic.cars.map((car) => carPosition(road, car));
  const stats = stepTraffic(traffic, 7, 1 / 30);
  assert.equal(stats.replans, 5);
  assert.ok(stats.expanded > 0);
  traffic.cars.forEach((car, i) => {
    const after = carPosition(road, car);
    assert.notDeepEqual(after, before[i]);
    if (i % 60 === 7) assert.equal(car.edge, 0);
  });
});
