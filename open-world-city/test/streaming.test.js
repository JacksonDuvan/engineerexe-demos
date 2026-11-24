// @ts-check
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createCity } from '../src/shared/city.js';
import { SEED } from '../src/shared/random.js';
import { Detail, detailFor, classifyBlocks, createStreaming, stepStreaming } from '../src/budget/streaming.js';

const city = createCity({ seed: SEED });

test('rings: full detail to 250 m, simplified to 600 m, a block box to 1,000 m, then unloaded', () => {
  assert.equal(detailFor(0), Detail.FULL);
  assert.equal(detailFor(250), Detail.FULL);
  assert.equal(detailFor(250.01), Detail.SIMPLIFIED);
  assert.equal(detailFor(600), Detail.SIMPLIFIED);
  assert.equal(detailFor(600.01), Detail.BOX);
  assert.equal(detailFor(1000), Detail.BOX);
  assert.equal(detailFor(1000.01), Detail.UNLOADED);
});

test('every one of the 1,024 blocks gets a level, by the distance to its centre', () => {
  const levels = classifyBlocks(city, { x: 50, y: 50 }); // centre of block 0
  assert.equal(levels.length, 1024);
  assert.equal(levels[0], Detail.FULL);
  assert.equal(levels[2], Detail.FULL); // centre (250, 50): 200 m away
  assert.equal(levels[3], Detail.SIMPLIFIED); // centre (350, 50): 300 m away
  assert.equal(levels[32 * 6], Detail.SIMPLIFIED); // centre (50, 650): 600 m away
  assert.equal(levels[32 * 7], Detail.BOX); // 700 m away
  assert.equal(levels[31], Detail.UNLOADED); // the far corner of the first row
});

test('the first frame loads everything near the player; standing still loads nothing more', () => {
  const streaming = createStreaming(city);
  const first = stepStreaming(streaming, { x: 1600, y: 1600 });
  const loadedOnFirstFrame = first.toLoad.length;
  assert.equal(first.toUnload.length, 0);
  assert.equal(loadedOnFirstFrame, [...streaming.levels].filter((level) => level !== Detail.UNLOADED).length);
  assert.deepEqual(stepStreaming(streaming, { x: 1600, y: 1600 }), { toLoad: [], toUnload: [] });
});

test('moving lists the blocks that gain detail to load and the ones that lose it to unload', () => {
  const streaming = createStreaming(city);
  stepStreaming(streaming, { x: 1650, y: 1650 });
  const moved = stepStreaming(streaming, { x: 1750, y: 1650 }); // one block east
  assert.ok(moved.toLoad.includes(16 * 32 + 19)); // 300 m -> 200 m ahead: simplified -> full
  assert.ok(moved.toUnload.includes(16 * 32 + 14)); // 200 m -> 300 m behind: full -> simplified
  assert.ok(moved.toLoad.every((block) => !moved.toUnload.includes(block)));
});
