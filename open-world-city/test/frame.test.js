// @ts-check
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createFrameWorld, SYSTEM_NAMES } from '../src/budget/frame.js';
import { Detail } from '../src/budget/streaming.js';

const small = { pedestrians: 400, cars: 120 };

test('a frame runs three systems: crowd, traffic and streaming bookkeeping', () => {
  assert.deepEqual(SYSTEM_NAMES, ['crowd', 'traffic', 'streamingBookkeeping']);
  const world = createFrameWorld({ ...small, thinkEvery: 8 });
  assert.deepEqual(world.systems.map((system) => system.name), SYSTEM_NAMES);
});

test('the defaults are the demo city: 5,000 pedestrians, 300 cars, calm crowd', () => {
  const world = createFrameWorld({});
  assert.equal(world.crowd.count, 5_000);
  assert.equal(world.traffic.cars.length, 300);
  assert.equal(world.thinkEvery, 8);
});

test('calm: 1/8 of the crowd thinks per frame; panic: all of it', () => {
  const calm = createFrameWorld({ ...small, thinkEvery: 8 });
  const panic = createFrameWorld({ ...small, thinkEvery: 1 });
  assert.equal(calm.systems[0].step(0).thinkers, 50);
  assert.equal(panic.systems[0].step(0).thinkers, 400);
});

test('traffic replans 1/60 of the cars each frame', () => {
  const world = createFrameWorld({ ...small, thinkEvery: 8 });
  assert.equal(world.systems[1].step(0).replans, 2);
});

test('streaming follows the player car: the first frame loads the blocks around it', () => {
  const world = createFrameWorld({ ...small, thinkEvery: 8 });
  const first = world.systems[2].step(0);
  assert.ok(first.toLoad > 0);
  assert.equal(first.toUnload, 0);
  const loaded = [...world.streaming.levels].filter((level) => level !== Detail.UNLOADED).length;
  assert.equal(first.toLoad, loaded);
});

test('the same options give the same world', () => {
  const a = createFrameWorld({ ...small, thinkEvery: 8 });
  const b = createFrameWorld({ ...small, thinkEvery: 8 });
  for (let frame = 0; frame < 5; frame++) {
    for (const [i, system] of a.systems.entries()) assert.deepEqual(system.step(frame), b.systems[i].step(frame));
  }
  assert.deepEqual(a.crowd.x, b.crowd.x);
});
