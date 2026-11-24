// @ts-check
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createRandom, SEED } from '../src/shared/random.js';
import {
  createCrowd,
  crowdFromPeople,
  separation,
  stepCrowd,
  AREA_PER_PERSON_M2,
  NEIGHBOR_RADIUS_M,
  CALM_THINK_EVERY,
  MAX_SPEED_MPS,
} from '../src/crowd/crowd.js';
import { createBruteForceSearch, createGridSearch } from '../src/crowd/neighbor-search.js';

/** @param {import('../src/crowd/neighbor-search.js').NeighborSearch} search @param {import('../src/crowd/crowd.js').Crowd} crowd */
function allNeighbors(search, crowd) {
  search.prepare(crowd);
  const sets = [];
  let checks = 0;
  for (let person = 0; person < crowd.count; person++) {
    const out = /** @type {number[]} */ ([]);
    checks += search.neighborsOf(crowd, person, NEIGHBOR_RADIUS_M, out);
    sets.push(out.sort((a, b) => a - b));
  }
  return { sets, checks };
}

test('constant density: 1 person per 25 m², so the square side is sqrt(25 N)', () => {
  assert.equal(AREA_PER_PERSON_M2, 25);
  assert.equal(NEIGHBOR_RADIUS_M, 2);
  const crowd = createCrowd(100, createRandom(SEED));
  assert.equal(crowd.count, 100);
  assert.equal(crowd.side, 50);
  for (let person = 0; person < crowd.count; person++) {
    assert.ok(crowd.x[person] >= 0 && crowd.x[person] < 50);
    assert.ok(crowd.y[person] >= 0 && crowd.y[person] < 50);
    const speed = Math.hypot(crowd.vx[person], crowd.vy[person]);
    assert.ok(speed >= 0.5 && speed <= MAX_SPEED_MPS);
  }
});

test('people start spread over the whole square, walking in every direction', () => {
  const crowd = createCrowd(1_000, createRandom(SEED));
  assert.ok(Math.min(...crowd.x) < 1 && Math.max(...crowd.x) > crowd.side - 1);
  assert.ok(Math.min(...crowd.y) < 1 && Math.max(...crowd.y) > crowd.side - 1);
  const headings = [...crowd.vx].map((vx, i) => Math.atan2(crowd.vy[i], vx)).sort((a, b) => a - b);
  const gaps = headings.map((heading, i) => (headings[i + 1] ?? headings[0] + 2 * Math.PI) - heading);
  assert.ok(Math.max(...gaps) < 0.1);
});

test('brute force and the uniform grid find exactly the same neighbours', () => {
  const crowd = createCrowd(2_000, createRandom(SEED));
  const brute = allNeighbors(createBruteForceSearch(), crowd);
  const grid = allNeighbors(createGridSearch(NEIGHBOR_RADIUS_M), crowd);
  assert.deepEqual(grid.sets, brute.sets);
  assert.ok(brute.sets.some((set) => set.length > 0));
});

test('brute force checks everyone else: N x (N - 1) distance checks', () => {
  const crowd = createCrowd(300, createRandom(SEED));
  assert.equal(allNeighbors(createBruteForceSearch(), crowd).checks, 300 * 299);
});

test('the grid only checks people in its own and the 8 surrounding cells', () => {
  const crowd = createCrowd(2_000, createRandom(SEED));
  const { checks } = allNeighbors(createGridSearch(NEIGHBOR_RADIUS_M), crowd);
  // 9 cells of 2 m x 2 m = 36 m² hold about 36 / 25 people, including yourself.
  assert.ok(checks > 2_000 * 0.2 && checks < 2_000 * 2);
});

test('the radius is inclusive, and a neighbour in the next cell is still found', () => {
  const crowd = crowdFromPeople(10, [
    { x: 3.5, y: 3.5, vx: 0, vy: 0 },
    { x: 5.5, y: 3.5, vx: 0, vy: 0 }, // exactly 2 m away, in the next cell
    { x: 3.5, y: 5.55, vx: 0, vy: 0 }, // 2.05 m away
    { x: 10, y: 10, vx: 0, vy: 0 }, // on the far edge
  ]);
  for (const search of [createBruteForceSearch(), createGridSearch(2)]) {
    assert.deepEqual(allNeighbors(search, crowd).sets, [[1], [0], [], []]);
  }
});

test('the grid finds people in the last cell, in the far corner', () => {
  const crowd = crowdFromPeople(10, [
    { x: 1, y: 1, vx: 0, vy: 0 }, // someone in the first cell, so the cell counts must add up
    { x: 10, y: 10, vx: 0, vy: 0 },
    { x: 10, y: 10, vx: 0, vy: 0 },
  ]);
  assert.deepEqual(allNeighbors(createGridSearch(2), crowd).sets, [[], [2], [1]]);
});

test('on the right edge the grid does not wrap around to the next row', () => {
  const crowd = crowdFromPeople(10, [
    { x: 10, y: 4, vx: 0, vy: 0 }, // last column, row 2
    { x: 0.5, y: 8.5, vx: 0, vy: 0 }, // first column, row 4: far away
  ]);
  const search = createGridSearch(2);
  search.prepare(crowd);
  assert.equal(search.neighborsOf(crowd, 0, 2, []), 0);
});

test('the grid checks the cells on every side, including diagonals', () => {
  const centre = { x: 5, y: 5, vx: 0, vy: 0 };
  const around = [[-1.2, -1.2], [0, -1.9], [1.2, -1.2], [-1.9, 0], [1.9, 0], [-1.2, 1.2], [0, 1.9], [1.2, 1.2]];
  const people = [centre, ...around.map(([dx, dy]) => ({ x: 5 + dx, y: 5 + dy, vx: 0, vy: 0 }))];
  const { sets } = allNeighbors(createGridSearch(2), crowdFromPeople(10, people));
  assert.deepEqual(sets[0], [1, 2, 3, 4, 5, 6, 7, 8]);
});

test('separation pushes away from close neighbours, more from closer ones', () => {
  const crowd = crowdFromPeople(10, [
    { x: 5, y: 5, vx: 0, vy: 0 },
    { x: 7, y: 5, vx: 0, vy: 0 }, // 2 m to the right: pushes left by 2 / 2² = 0.5
    { x: 4, y: 5, vx: 0, vy: 0 }, // 1 m to the left: pushes right by 1 / 1² = 1
    { x: 5, y: 3, vx: 0, vy: 0 }, // 2 m below: pushes up by 0.5
    { x: 5, y: 5, vx: 0, vy: 0 }, // same spot: no direction, ignored
  ]);
  assert.deepEqual(separation(crowd, 0, [1, 2, 3, 4]), { x: 0.5, y: 0.5 });
  assert.deepEqual(separation(crowd, 0, []), { x: 0, y: 0 });
});

test('calm mode: each frame about N/8 people think, and in 8 frames everyone thinks once', () => {
  const crowd = createCrowd(1_000, createRandom(SEED));
  const search = createGridSearch(NEIGHBOR_RADIUS_M);
  for (let frame = 0; frame < CALM_THINK_EVERY; frame++) {
    const stats = stepCrowd(crowd, search, { frame, thinkEvery: CALM_THINK_EVERY });
    assert.equal(stats.thinkers, 125);
    assert.ok(stats.checks > 0);
  }
  assert.equal(CALM_THINK_EVERY, 8);
});

test('panic mode: everyone thinks every frame', () => {
  const crowd = createCrowd(1_000, createRandom(SEED));
  const stats = stepCrowd(crowd, createBruteForceSearch(), { frame: 3, thinkEvery: 1 });
  assert.deepEqual(stats, { thinkers: 1_000, checks: 1_000 * 999 });
});

test('between thinks a person keeps walking with their last velocity', () => {
  const crowd = crowdFromPeople(20, [
    { x: 10, y: 10, vx: 1, vy: 0 },
    { x: 11, y: 10, vx: 0, vy: 1 }, // close by, but does not think on frame 0
  ]);
  stepCrowd(crowd, createGridSearch(2), { frame: 0, thinkEvery: 2, dt: 1 });
  assert.deepEqual([crowd.vx[1], crowd.vy[1]], [0, 1]);
  assert.deepEqual([crowd.x[1], crowd.y[1]], [11, 11]);
  assert.ok(crowd.vx[0] < 1); // person 0 thought and was pushed away from person 1
});

test('a push changes the velocity by half the separation vector', () => {
  const crowd = crowdFromPeople(20, [
    { x: 10, y: 10, vx: 0.2, vy: 0 },
    { x: 10, y: 9, vx: 0, vy: 0 }, // 1 m below: pushes person 0 up by (0, 1)
  ]);
  stepCrowd(crowd, createBruteForceSearch(), { frame: 0, thinkEvery: 2, dt: 0.5 });
  assert.deepEqual([crowd.vx[0], crowd.vy[0]], [0.2, 0.5]);
  assert.deepEqual([crowd.x[0], crowd.y[0]], [10.1, 10.25]);
});

test('thinking never makes anyone faster than the maximum walking speed', () => {
  const crowd = crowdFromPeople(20, [
    { x: 10, y: 10, vx: 1.4, vy: 0 },
    { x: 10.1, y: 10.1, vx: 0, vy: 0 }, // diagonal, so both velocity components are scaled
  ]);
  stepCrowd(crowd, createGridSearch(2), { frame: 0, thinkEvery: 1, dt: 0 });
  assert.ok(Math.abs(Math.hypot(crowd.vx[0], crowd.vy[0]) - MAX_SPEED_MPS) < 1e-12);
  assert.ok(Math.abs(Math.hypot(crowd.vx[1], crowd.vy[1]) - MAX_SPEED_MPS) < 1e-12);
});

test('people bounce off the edges and stay inside the square', () => {
  const crowd = crowdFromPeople(10, [
    { x: 0.5, y: 9.5, vx: -1, vy: 1 },
    { x: 9.5, y: 0.5, vx: 1, vy: -1 },
  ]);
  stepCrowd(crowd, createBruteForceSearch(), { frame: 1, thinkEvery: 2, dt: 1 });
  assert.deepEqual([crowd.x[0], crowd.y[0], crowd.vx[0], crowd.vy[0]], [0.5, 9.5, 1, -1]);
  assert.deepEqual([crowd.x[1], crowd.y[1], crowd.vx[1], crowd.vy[1]], [9.5, 0.5, -1, 1]);
});

test('a person walking exactly onto the edge keeps going', () => {
  const crowd = crowdFromPeople(10, [{ x: 9, y: 1, vx: 1, vy: -1 }]);
  stepCrowd(crowd, createBruteForceSearch(), { frame: 1, thinkEvery: 2, dt: 1 });
  assert.deepEqual([crowd.x[0], crowd.y[0], crowd.vx[0], crowd.vy[0]], [10, 0, 1, -1]);
});
