// @ts-check
// Demo 3: one simulated frame of the demo city on one CPU thread (no rendering).
// Average ms per system per frame, and the share of a 30 fps and a 60 fps frame.
// Run: node bench/budget.js
import { createFrameWorld, SYSTEM_NAMES } from '../src/budget/frame.js';
import { CALM_THINK_EVERY, PANIC_THINK_EVERY } from '../src/crowd/crowd.js';
import { summarize, budgetShare } from '../src/shared/stats.js';
import { measure, repeat, timeMs, writeResult, round } from './harness.js';

const WARMUP_FRAMES = 60;
const MEASURED_FRAMES = 300;
const PEDESTRIANS = 5_000;
const CARS = 300;
const VARIANTS = { calm: CALM_THINK_EVERY, panic: PANIC_THINK_EVERY };

/**
 * A fresh world (not timed), warm-up frames, then MEASURED_FRAMES frames with each
 * system timed on its own. Returns the average ms per frame of each system.
 * @param {number} thinkEvery
 */
function runWorld(thinkEvery) {
  const world = createFrameWorld({ pedestrians: PEDESTRIANS, cars: CARS, thinkEvery });
  const stepAll = (/** @type {number} */ frame) => world.systems.map((system) => timeMs(() => system.step(frame)));
  repeat(WARMUP_FRAMES, stepAll);
  const frames = repeat(MEASURED_FRAMES, (i) => stepAll(WARMUP_FRAMES + i));
  return world.systems.map((_, s) => frames.reduce((sum, frame) => sum + frame[s], 0) / MEASURED_FRAMES);
}

/** @param {keyof typeof VARIANTS} variant */
function benchVariant(variant) {
  const runs = measure(() => runWorld(VARIANTS[variant]));
  const systems = Object.fromEntries(SYSTEM_NAMES.map((name, s) => [name, summarize(runs.map((run) => run[s]))]));
  const total = summarize(runs.map((run) => run.reduce((sum, ms) => sum + ms, 0)));
  return { thinkEvery: VARIANTS[variant], msPerFrame: { ...systems, total }, totalShare: budgetShare(total.median) };
}

const calm = benchVariant('calm');
const panic = benchVariant('panic');

writeResult('budget', {
  parameters: {
    pedestrians: PEDESTRIANS,
    crowdSearch: 'uniform grid, cell = 2 m',
    cars: CARS,
    carsReplanningPerFrame: CARS / 60,
    routing: 'coarse graph A* + refine',
    streamingBlocks: 1024,
    streamingRingsM: [250, 600, 1000],
    warmupFrames: WARMUP_FRAMES,
    measuredFrames: MEASURED_FRAMES,
    frameBudgetsMs: { fps30: 1000 / 30, fps60: 1000 / 60 },
    note: 'one CPU thread, simulation only: no rendering, physics, audio or animation',
  },
  calm,
  panic,
});
console.table(
  Object.fromEntries(
    Object.entries({ calm, panic }).map(([name, result]) => [
      name,
      {
        ...Object.fromEntries(Object.entries(result.msPerFrame).map(([system, ms]) => [system, round(ms.median)])),
        pctOf30fps: round(result.totalShare.percentOf30Fps, 1),
        pctOf60fps: round(result.totalShare.percentOf60Fps, 1),
      },
    ]),
  ),
);
