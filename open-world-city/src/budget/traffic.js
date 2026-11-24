// @ts-check
// Traffic: cars drive along low-level routes. Each frame 1/60 of the cars ask for a
// new route, planned on the coarse graph from the next junction ahead of them.
import { edgeCost } from '../shared/road-graph.js';
import { findCoarseRoute, junctions } from '../routes/coarse-graph.js';
import { pickTrips } from '../routes/trips.js';

export const REPLAN_EVERY_FRAMES = 60;

/**
 * A car is somewhere on the edge path[edge] -> path[edge + 1], `secondsOnEdge`
 * after leaving path[edge]. When edge is the last index, it has arrived.
 * @typedef {object} Car
 * @property {number[]} path  low-level nodes
 * @property {number} edge
 * @property {number} secondsOnEdge
 */

/**
 * @typedef {object} Traffic
 * @property {import('../shared/road-graph.js').Graph} road
 * @property {import('../routes/coarse-graph.js').CoarseGraph} coarse
 * @property {import('../shared/random.js').Random} random
 * @property {number[]} junctions
 * @property {Car[]} cars
 */

/**
 * @param {import('../shared/road-graph.js').Graph} road
 * @param {import('../routes/coarse-graph.js').CoarseGraph} coarse
 * @param {number} carCount
 * @param {import('../shared/random.js').Random} random
 * @returns {Traffic}
 */
export function createTraffic(road, coarse, carCount, random) {
  const all = junctions(coarse);
  const cars = pickTrips(road, all, carCount, 1, random).map(({ start, goal }) => createCar(coarse, start, goal));
  return { road, coarse, random, junctions: all, cars };
}

/**
 * A car parked at junction `start` with a coarse route to junction `goal`.
 * @param {import('../routes/coarse-graph.js').CoarseGraph} coarse
 * @param {number} start
 * @param {number} goal
 * @returns {Car}
 */
export function createCar(coarse, start, goal) {
  return { path: routeBetween(coarse, start, goal).nodes, edge: 0, secondsOnEdge: 0 };
}

/**
 * @param {import('../routes/coarse-graph.js').CoarseGraph} coarse @param {number} start @param {number} goal
 */
function routeBetween(coarse, start, goal) {
  // The city is connected (tested), so a route always exists.
  return /** @type {NonNullable<ReturnType<typeof findCoarseRoute>>} */ (findCoarseRoute(coarse, start, goal));
}

/**
 * Drive for `seconds`, crossing as many edges as that time allows.
 * @param {import('../shared/road-graph.js').Graph} road @param {Car} car @param {number} seconds
 */
export function advanceCar(road, car, seconds) {
  car.secondsOnEdge += seconds;
  while (car.edge < car.path.length - 1) {
    const cost = edgeCost(road, car.path[car.edge], car.path[car.edge + 1]);
    if (car.secondsOnEdge < cost) return;
    car.secondsOnEdge -= cost;
    car.edge++;
  }
  car.secondsOnEdge = 0;
}

/** @param {import('../shared/road-graph.js').Graph} road @param {Car} car */
export function carPosition(road, car) {
  const from = car.path[car.edge];
  const to = car.path[Math.min(car.edge + 1, car.path.length - 1)];
  // Once arrived, from === to: there is no such edge, its cost is Infinity and the fraction 0.
  const fraction = car.secondsOnEdge / edgeCost(road, from, to);
  return {
    x: road.x[from] + fraction * (road.x[to] - road.x[from]),
    y: road.y[from] + fraction * (road.y[to] - road.y[from]),
  };
}

/**
 * New route to `goal`: keep driving to the next junction ahead, then follow a
 * coarse route from there. Returns how many coarse nodes A* expanded.
 * @param {Traffic} traffic @param {Car} car @param {number} goal
 */
export function replan(traffic, car, goal) {
  let next = Math.min(car.edge + 1, car.path.length - 1);
  while (traffic.coarse.coarseId[car.path[next]] < 0) next++;
  const route = routeBetween(traffic.coarse, car.path[next], goal);
  car.path = [...car.path.slice(car.edge, next), ...route.nodes];
  car.edge = 0;
  return route.expanded;
}

/**
 * One frame: every car drives; cars whose turn it is get a new random goal.
 * @param {Traffic} traffic @param {number} frame @param {number} dt
 */
export function stepTraffic(traffic, frame, dt) {
  let replans = 0;
  let expanded = 0;
  for (let i = frame % REPLAN_EVERY_FRAMES; i < traffic.cars.length; i += REPLAN_EVERY_FRAMES) {
    const goal = traffic.junctions[traffic.random.integer(traffic.junctions.length)];
    expanded += replan(traffic, traffic.cars[i], goal);
    replans++;
  }
  for (const car of traffic.cars) advanceCar(traffic.road, car, dt);
  return { replans, expanded };
}
