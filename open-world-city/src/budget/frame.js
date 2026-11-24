// @ts-check
// One simulated frame of the demo city on one CPU thread, without rendering:
// the crowd thinks and walks, the cars drive and replan, and streaming decides
// which blocks the player needs. The benchmark times each system separately.
import { createCity } from '../shared/city.js';
import { buildRoadGraph } from '../shared/road-graph.js';
import { createRandom, SEED } from '../shared/random.js';
import { buildCoarseGraph } from '../routes/coarse-graph.js';
import { createCrowd, stepCrowd, CALM_THINK_EVERY, NEIGHBOR_RADIUS_M, FRAME_SECONDS } from '../crowd/crowd.js';
import { createGridSearch } from '../crowd/neighbor-search.js';
import { createTraffic, stepTraffic, carPosition } from './traffic.js';
import { createStreaming, stepStreaming } from './streaming.js';

export const SYSTEM_NAMES = Object.freeze(['crowd', 'traffic', 'streamingBookkeeping']);

/**
 * @typedef {object} System
 * @property {string} name
 * @property {(frame: number) => Record<string, number>} step  returns what it did, for checking
 */

/**
 * @typedef {object} FrameOptions
 * @property {number} [seed]
 * @property {number} [pedestrians]
 * @property {number} [cars]
 * @property {number} [thinkEvery]  8 = calm (time sliced), 1 = panic
 */

/** @param {FrameOptions} options */
export function createFrameWorld({ seed = SEED, pedestrians = 5_000, cars = 300, thinkEvery = CALM_THINK_EVERY }) {
  const city = createCity({ seed });
  const road = buildRoadGraph(city);
  const random = createRandom(seed);
  const crowd = createCrowd(pedestrians, random);
  const search = createGridSearch(NEIGHBOR_RADIUS_M);
  const traffic = createTraffic(road, buildCoarseGraph(road), cars, random);
  const streaming = createStreaming(city);
  const [player] = traffic.cars; // the player drives one of the cars

  /** @type {System[]} */
  const systems = [
    { name: 'crowd', step: (frame) => stepCrowd(crowd, search, { frame, thinkEvery }) },
    { name: 'traffic', step: (frame) => stepTraffic(traffic, frame, FRAME_SECONDS) },
    {
      name: 'streamingBookkeeping', // which blocks to load/unload; no I/O, no decompression
      step: () => {
        const { toLoad, toUnload } = stepStreaming(streaming, carPosition(road, player));
        return { toLoad: toLoad.length, toUnload: toUnload.length };
      },
    },
  ];
  return { crowd, traffic, streaming, thinkEvery, systems };
}
