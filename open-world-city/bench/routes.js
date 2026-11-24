// @ts-check
// Demo 2: direct A* on the low-level road graph vs A* on the coarse graph + refine.
// Headline: a node every 10 m. Also swept over 5, 10 and 25 m, because the ratio
// depends on how many mid-street nodes the low-level graph has.
// Run: node bench/routes.js
import { createCity } from '../src/shared/city.js';
import { buildRoadGraph, NODE_SPACING_M } from '../src/shared/road-graph.js';
import { findPath } from '../src/shared/astar.js';
import { createRandom, SEED } from '../src/shared/random.js';
import { summarize, percentile, median, relativeDifference } from '../src/shared/stats.js';
import { buildCoarseGraph, findCoarseRoute, junctions } from '../src/routes/coarse-graph.js';
import { pickTrips } from '../src/routes/trips.js';
import { measure, timeMs, writeResult, round } from './harness.js';

const TRIP_COUNT = 200;
const MIN_TRIP_M = 1_500;
const SPACINGS_M = [5, 10, 25];
/** Costs closer than this (relative) are equal: they differ only by float rounding. */
const EQUAL_COST_TOLERANCE = 1e-9;

const city = createCity({ seed: SEED });

/** @param {number[]} values */
const distribution = (values) => ({
  median: median(values),
  p90: percentile(values, 90),
  p99: percentile(values, 99),
  min: Math.min(...values),
  max: Math.max(...values),
});

/**
 * Untimed answers (nodes expanded, cost) and timed repetitions of one strategy.
 * @param {import('../src/routes/trips.js').Trip[]} trips
 * @param {(trip: import('../src/routes/trips.js').Trip) => { cost: number, expanded: number, nodes: number[] } | null} route
 */
function benchStrategy(trips, route) {
  const results = trips.map((trip) => /** @type {{ cost: number, expanded: number, nodes: number[] }} */ (route(trip)));
  const times = measure(() => trips.map((trip) => timeMs(() => route(trip))));
  return {
    nodesExpanded: distribution(results.map((result) => result.expanded)),
    msPerQuery: distribution(times.flat()),
    medianMsPerQueryByRepetition: summarize(times.map(median)),
    results,
  };
}

/** The whole comparison on a road graph with a node every `spacingM` metres. @param {number} spacingM */
function benchSpacing(spacingM) {
  const road = buildRoadGraph(city, spacingM);
  const coarseBuildMs = summarize(measure(() => timeMs(() => buildCoarseGraph(road))));
  const coarse = buildCoarseGraph(road);
  const trips = pickTrips(road, junctions(coarse), TRIP_COUNT, MIN_TRIP_M, createRandom(SEED));
  const { results: directResults, ...direct } = benchStrategy(trips, (trip) => findPath(road, trip.start, trip.goal));
  const { results: coarseResults, ...viaCoarse } = benchStrategy(trips, (trip) =>
    findCoarseRoute(coarse, trip.start, trip.goal),
  );
  const differences = trips.map((_, i) => relativeDifference(coarseResults[i].cost, directResults[i].cost));
  return {
    nodeSpacingM: spacingM,
    graphs: {
      lowLevel: { nodes: road.nodeCount, twoWayEdges: road.edges.reduce((sum, edges) => sum + edges.length, 0) / 2 },
      coarse: { nodes: coarse.nodeCount, twoWayLinks: coarse.edges.reduce((sum, links) => sum + links.length, 0) / 2 },
      coarseBuildMs,
    },
    trips: {
      medianCostSeconds: median(directResults.map((result) => result.cost)),
      medianLowLevelNodesInPath: median(directResults.map((result) => result.nodes.length)),
    },
    direct,
    coarse: viaCoarse,
    speedup: {
      nodesExpandedMedian: direct.nodesExpanded.median / viaCoarse.nodesExpanded.median,
      msPerQueryMedian: direct.msPerQuery.median / viaCoarse.msPerQuery.median,
    },
    costDifference: {
      maxPercent: 100 * Math.max(...differences),
      equalCostTolerance: EQUAL_COST_TOLERANCE,
      tripsWithEqualCost: differences.filter((difference) => difference < EQUAL_COST_TOLERANCE).length,
      tripsWithSameNodes: trips.filter((_, i) => directResults[i].nodes.join() === coarseResults[i].nodes.join()).length,
    },
  };
}

const bySpacing = SPACINGS_M.map(benchSpacing);
const headline = /** @type {ReturnType<typeof benchSpacing>} */ (
  bySpacing.find((result) => result.nodeSpacingM === NODE_SPACING_M)
);

writeResult('routes', {
  parameters: {
    trips: TRIP_COUNT,
    minStraightLineDistanceM: MIN_TRIP_M,
    startsAndGoals: 'junctions (intersections with 3+ open links, or dead ends); the same trips at every spacing',
    heuristic: 'straight-line distance / 50 km/h',
    headlineNodeSpacingM: NODE_SPACING_M,
    nodeSpacingsM: SPACINGS_M,
  },
  ...headline,
  spacingSweep: bySpacing.map((result) => ({
    nodeSpacingM: result.nodeSpacingM,
    lowLevelNodes: result.graphs.lowLevel.nodes,
    coarseNodes: result.graphs.coarse.nodes,
    directNodesExpandedMedian: result.direct.nodesExpanded.median,
    coarseNodesExpandedMedian: result.coarse.nodesExpanded.median,
    directMsMedian: result.direct.msPerQuery.median,
    coarseMsMedian: result.coarse.msPerQuery.median,
    speedup: result.speedup,
    costDifference: result.costDifference,
  })),
});
console.table(
  bySpacing.map((result) => ({
    spacingM: result.nodeSpacingM,
    directExpanded: result.direct.nodesExpanded.median,
    coarseExpanded: result.coarse.nodesExpanded.median,
    directMs: round(result.direct.msPerQuery.median, 4),
    coarseMs: round(result.coarse.msPerQuery.median, 4),
    equalCost: result.costDifference.tripsWithEqualCost,
    maxDiffPercent: result.costDifference.maxPercent,
  })),
);
