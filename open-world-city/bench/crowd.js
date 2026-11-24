// @ts-check
// Demo 1: crowd neighbour search (brute force vs uniform grid) and time slicing (calm vs panic).
// Run: node bench/crowd.js
import { createRandom, SEED } from '../src/shared/random.js';
import { summarize } from '../src/shared/stats.js';
import {
  createCrowd,
  stepCrowd,
  NEIGHBOR_RADIUS_M,
  CALM_THINK_EVERY,
  PANIC_THINK_EVERY,
} from '../src/crowd/crowd.js';
import { createBruteForceSearch, createGridSearch } from '../src/crowd/neighbor-search.js';
import { measure, repeat, timeMs, writeResult, round } from './harness.js';

/** Fewer frames for the slow cases, so every case takes a similar time. */
const SEARCH_CASES = [
  { pedestrians: 100, framesPerRepetition: 500 },
  { pedestrians: 1_000, framesPerRepetition: 50 },
  { pedestrians: 10_000, framesPerRepetition: 5 },
];
const STRATEGIES = {
  bruteForce: createBruteForceSearch,
  grid: () => createGridSearch(NEIGHBOR_RADIUS_M),
};
const SLICING_PEDESTRIANS = [5_000, 10_000];
const SLICING_FRAMES = 240;
const MODES = { calm: CALM_THINK_EVERY, panic: PANIC_THINK_EVERY };

/**
 * A fresh seeded crowd (not timed), then `frames` timed frames.
 * @param {number} pedestrians @param {() => import('../src/crowd/neighbor-search.js').NeighborSearch} makeSearch
 * @param {number} thinkEvery @param {number} frames
 */
function runFrames(pedestrians, makeSearch, thinkEvery, frames) {
  const crowd = createCrowd(pedestrians, createRandom(SEED));
  const search = makeSearch();
  let checks = 0;
  const ms = timeMs(() =>
    repeat(frames, (frame) => {
      checks += stepCrowd(crowd, search, { frame, thinkEvery }).checks;
    }),
  );
  return { msPerFrame: ms / frames, checksPerFrame: checks / frames };
}

/** @param {{ pedestrians: number, framesPerRepetition: number }} testCase @param {keyof typeof STRATEGIES} strategy */
function benchSearch({ pedestrians, framesPerRepetition }, strategy) {
  const samples = measure(() => runFrames(pedestrians, STRATEGIES[strategy], PANIC_THINK_EVERY, framesPerRepetition));
  return {
    pedestrians,
    strategy,
    framesPerRepetition,
    msPerFrame: summarize(samples.map((sample) => sample.msPerFrame)),
    distanceChecksPerFrame: samples[0].checksPerFrame,
  };
}

/** @param {number} pedestrians @param {keyof typeof MODES} mode */
function benchSlicing(pedestrians, mode) {
  const samples = measure(() => runFrames(pedestrians, STRATEGIES.grid, MODES[mode], SLICING_FRAMES));
  return {
    pedestrians,
    mode,
    thinkEvery: MODES[mode],
    frames: SLICING_FRAMES,
    msPerFrame: summarize(samples.map((sample) => sample.msPerFrame)),
    distanceChecksPerFrame: samples[0].checksPerFrame,
  };
}

const search = SEARCH_CASES.map((testCase) => {
  const bruteForce = benchSearch(testCase, 'bruteForce');
  const grid = benchSearch(testCase, 'grid');
  return {
    pedestrians: testCase.pedestrians,
    bruteForce,
    grid,
    speedup: bruteForce.msPerFrame.median / grid.msPerFrame.median,
    checksRatio: bruteForce.distanceChecksPerFrame / grid.distanceChecksPerFrame,
  };
});
const slicing = SLICING_PEDESTRIANS.map((pedestrians) => {
  const calm = benchSlicing(pedestrians, 'calm');
  const panic = benchSlicing(pedestrians, 'panic');
  return { pedestrians, calm, panic, panicOverCalm: panic.msPerFrame.median / calm.msPerFrame.median };
});

writeResult('crowd', {
  parameters: {
    areaPerPersonM2: 25,
    neighborRadiusM: NEIGHBOR_RADIUS_M,
    gridCellSizeM: NEIGHBOR_RADIUS_M,
    searchThinkEvery: PANIC_THINK_EVERY,
    calmThinkEvery: CALM_THINK_EVERY,
    frameSeconds: 1 / 30,
    note: 'ms per frame = neighbour search + separation for the people who think + everyone walks (+ grid rebuild for grid)',
  },
  neighborSearch: search,
  timeSlicing: slicing,
});
console.table(
  search.map((row) => ({
    N: row.pedestrians,
    bruteMs: round(row.bruteForce.msPerFrame.median),
    gridMs: round(row.grid.msPerFrame.median),
    speedup: round(row.speedup, 1),
    bruteChecks: row.bruteForce.distanceChecksPerFrame,
    gridChecks: row.grid.distanceChecksPerFrame,
  })),
);
console.table(
  slicing.map((row) => ({
    N: row.pedestrians,
    calmMs: round(row.calm.msPerFrame.median),
    panicMs: round(row.panic.msPerFrame.median),
    panicOverCalm: round(row.panicOverCalm, 2),
  })),
);
