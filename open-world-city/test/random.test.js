// @ts-check
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createRandom, SEED } from '../src/shared/random.js';

test('the demo seed is 2026', () => {
  assert.equal(SEED, 2026);
});

test('the same seed gives the same sequence', () => {
  const a = createRandom(SEED);
  const b = createRandom(SEED);
  const first = [a.next(), a.next(), a.next()];
  assert.deepEqual([b.next(), b.next(), b.next()], first);
});

test('different seeds give different sequences', () => {
  assert.notEqual(createRandom(1).next(), createRandom(2).next());
});

test('mulberry32 reproduces its reference values for seed 1', () => {
  const random = createRandom(1);
  assert.equal(random.next(), 0.6270739405881613);
  assert.equal(random.next(), 0.002735721180215478);
});

test('next() stays in [0, 1)', () => {
  const random = createRandom(SEED);
  for (let i = 0; i < 10_000; i++) {
    const value = random.next();
    assert.ok(value >= 0 && value < 1);
  }
});

test('integer(n) returns every whole number in [0, n)', () => {
  const random = createRandom(SEED);
  const seen = new Set();
  for (let i = 0; i < 1_000; i++) seen.add(random.integer(4));
  assert.deepEqual([...seen].sort(), [0, 1, 2, 3]);
});

test('between(min, max) stays in [min, max)', () => {
  const random = createRandom(SEED);
  for (let i = 0; i < 1_000; i++) {
    const value = random.between(5, 7);
    assert.ok(value >= 5 && value < 7);
  }
});

test('shuffle can produce every order, including leaving items in place', () => {
  const random = createRandom(SEED);
  const orders = new Set();
  for (let i = 0; i < 300; i++) orders.add(random.shuffle([0, 1, 2]).join(''));
  assert.equal(orders.size, 6);
});

test('shuffle keeps every item and is deterministic', () => {
  const items = [1, 2, 3, 4, 5, 6, 7, 8];
  const once = createRandom(SEED).shuffle([...items]);
  const twice = createRandom(SEED).shuffle([...items]);
  assert.deepEqual(once, twice);
  assert.deepEqual([...once].sort(), items);
  assert.notDeepEqual(once, items);
});
