// @ts-check
// The demo city: a square grid of blocks whose streets meet at intersections.
// Every 4th street is a faster avenue, and a seeded handful of street segments
// are closed, without ever cutting the city in two.
import { createRandom } from './random.js';

export const BLOCKS_PER_SIDE = 32;
export const BLOCK_SIZE_M = 100;
export const AVENUE_EVERY = 4;
export const AVENUE_SPEED_KMH = 50;
export const STREET_SPEED_KMH = 30;
export const CLOSED_FRACTION = 0.08;

/**
 * One street between two neighbouring intersections (one block long).
 * @typedef {object} StreetSegment
 * @property {number} id
 * @property {number} from  intersection id
 * @property {number} to    intersection id
 * @property {boolean} isAvenue
 * @property {number} speedKmh
 */

/**
 * @typedef {object} City
 * @property {number} blocksPerSide
 * @property {number} blockSizeM
 * @property {number} intersectionsPerSide
 * @property {number} intersectionCount
 * @property {StreetSegment[]} openSegments
 * @property {StreetSegment[]} closedSegments
 */

/**
 * @typedef {object} CityOptions
 * @property {number} seed
 * @property {number} [blocksPerSide]
 * @property {number} [blockSizeM]
 * @property {number} [closedFraction]
 */

/**
 * @param {CityOptions} options
 * @returns {City}
 */
export function createCity({
  seed,
  blocksPerSide = BLOCKS_PER_SIDE,
  blockSizeM = BLOCK_SIZE_M,
  closedFraction = CLOSED_FRACTION,
}) {
  const intersectionsPerSide = blocksPerSide + 1;
  const intersectionCount = intersectionsPerSide * intersectionsPerSide;
  const segments = gridSegments(intersectionsPerSide);
  const closedCount = Math.round(closedFraction * segments.length);
  const { open, closed } = closeStreets(segments, intersectionCount, closedCount, createRandom(seed));
  return {
    blocksPerSide,
    blockSizeM,
    intersectionsPerSide,
    intersectionCount,
    openSegments: open,
    closedSegments: closed,
  };
}

/**
 * Intersection ids run row by row: id = row * intersectionsPerSide + column.
 * @param {City} city
 * @param {number} id
 */
export function intersectionPosition(city, id) {
  const column = id % city.intersectionsPerSide;
  const row = Math.floor(id / city.intersectionsPerSide);
  return { x: column * city.blockSizeM, y: row * city.blockSizeM };
}

/**
 * Every horizontal and vertical segment of the full grid.
 * @param {number} perSide  intersections per side
 * @returns {StreetSegment[]}
 */
function gridSegments(perSide) {
  /** @type {StreetSegment[]} */
  const segments = [];
  /** @param {number} from @param {number} to @param {number} line */
  const add = (from, to, line) => {
    const isAvenue = line % AVENUE_EVERY === 0;
    const speedKmh = isAvenue ? AVENUE_SPEED_KMH : STREET_SPEED_KMH;
    segments.push({ id: segments.length, from, to, isAvenue, speedKmh });
  };
  for (let line = 0; line < perSide; line++) {
    for (let step = 0; step + 1 < perSide; step++) {
      add(line * perSide + step, line * perSide + step + 1, line); // along row `line`
      add(step * perSide + line, (step + 1) * perSide + line, line); // along column `line`
    }
  }
  return segments;
}

/**
 * Close up to `count` segments in seeded random order, skipping any closure
 * that would disconnect the city.
 * @param {StreetSegment[]} segments
 * @param {number} nodeCount
 * @param {number} count
 * @param {import('./random.js').Random} random
 */
function closeStreets(segments, nodeCount, count, random) {
  const closedIds = new Set();
  for (const candidate of random.shuffle([...segments])) {
    if (closedIds.size === count) break;
    closedIds.add(candidate.id);
    const remaining = segments.filter((segment) => !closedIds.has(segment.id));
    if (!isConnected(nodeCount, remaining)) closedIds.delete(candidate.id);
  }
  return {
    open: segments.filter((segment) => !closedIds.has(segment.id)),
    closed: segments.filter((segment) => closedIds.has(segment.id)),
  };
}

/**
 * True when every node can reach every other node through the segments.
 * @param {number} nodeCount
 * @param {{ from: number, to: number }[]} segments
 */
export function isConnected(nodeCount, segments) {
  /** @type {number[][]} */
  const links = Array.from({ length: nodeCount }, () => []);
  for (const { from, to } of segments) {
    links[from].push(to);
    links[to].push(from);
  }
  const seen = new Uint8Array(nodeCount);
  const stack = [0];
  seen[0] = 1;
  let reached = 1;
  while (stack.length > 0) {
    for (const next of links[/** @type {number} */ (stack.pop())]) {
      if (seen[next]) continue;
      seen[next] = 1;
      reached++;
      stack.push(next);
    }
  }
  return reached === nodeCount;
}
