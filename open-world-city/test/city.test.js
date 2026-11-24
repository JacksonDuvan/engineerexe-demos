// @ts-check
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  createCity,
  isConnected,
  intersectionPosition,
  AVENUE_SPEED_KMH,
  STREET_SPEED_KMH,
} from '../src/shared/city.js';
import { SEED } from '../src/shared/random.js';

const city = createCity({ seed: SEED });

test('the demo city is 32 x 32 blocks of 100 m, so 33 x 33 intersections', () => {
  assert.equal(city.blocksPerSide, 32);
  assert.equal(city.blockSizeM, 100);
  assert.equal(city.intersectionsPerSide, 33);
  assert.equal(city.intersectionCount, 33 * 33);
});

test('the full grid has 2 x 33 x 32 street segments, about 8 % of them closed', () => {
  assert.equal(city.openSegments.length + city.closedSegments.length, 2 * 33 * 32);
  assert.equal(city.closedSegments.length, Math.round(0.08 * 2 * 33 * 32));
});

test('every 4th street is an avenue at 50 km/h, the rest are 30 km/h streets', () => {
  const all = [...city.openSegments, ...city.closedSegments];
  const avenues = all.filter((segment) => segment.isAvenue);
  assert.equal(avenues.length, 2 * 9 * 32);
  assert.ok(avenues.every((segment) => segment.speedKmh === AVENUE_SPEED_KMH));
  assert.ok(all.filter((s) => !s.isAvenue).every((s) => s.speedKmh === STREET_SPEED_KMH));
  assert.equal(AVENUE_SPEED_KMH, 50);
  assert.equal(STREET_SPEED_KMH, 30);
});

test('a segment joins two neighbouring intersections 100 m apart', () => {
  for (const segment of city.openSegments) {
    const a = intersectionPosition(city, segment.from);
    const b = intersectionPosition(city, segment.to);
    assert.equal(Math.hypot(a.x - b.x, a.y - b.y), 100);
  }
});

test('the avenue on row 4 runs along y = 400 m', () => {
  const rowFour = city.openSegments.filter((segment) => {
    const a = intersectionPosition(city, segment.from);
    const b = intersectionPosition(city, segment.to);
    return a.y === 400 && b.y === 400;
  });
  assert.ok(rowFour.length > 0);
  assert.ok(rowFour.every((segment) => segment.isAvenue));
});

test('closing streets keeps every intersection reachable', () => {
  assert.equal(isConnected(city.intersectionCount, city.openSegments), true);
});

test('isConnected notices a cut-off intersection', () => {
  const segments = [{ from: 0, to: 1 }, { from: 1, to: 2 }];
  assert.equal(isConnected(4, segments), false);
  assert.equal(isConnected(3, segments), true);
});

test('the closures are deterministic for a seed and change with the seed', () => {
  const ids = (/** @type {import('../src/shared/city.js').City} */ c) =>
    c.closedSegments.map((segment) => segment.id).sort((a, b) => a - b);
  assert.deepEqual(ids(createCity({ seed: SEED })), ids(city));
  assert.notDeepEqual(ids(createCity({ seed: SEED + 1 })), ids(city));
});

test('a city that cannot lose that many streets closes only what keeps it connected', () => {
  // 2 x 2 blocks: 9 intersections and 12 segments; a spanning tree needs 8, so at most 4 close.
  const small = createCity({ seed: SEED, blocksPerSide: 2, closedFraction: 0.9 });
  assert.equal(small.closedSegments.length, 4);
  assert.equal(isConnected(small.intersectionCount, small.openSegments), true);
});

test('a city with no closures keeps every segment open', () => {
  const open = createCity({ seed: SEED, blocksPerSide: 4, closedFraction: 0 });
  assert.equal(open.closedSegments.length, 0);
  assert.equal(open.openSegments.length, 2 * 5 * 4);
});
