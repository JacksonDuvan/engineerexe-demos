// @ts-check
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { median, percentile, summarize, budgetShare, relativeDifference } from '../src/shared/stats.js';

test('median of an odd and of an even number of values', () => {
  assert.equal(median([5, 1, 3]), 3);
  assert.equal(median([4, 1, 3, 2]), 2.5);
});

test('percentile uses the nearest rank', () => {
  const values = [10, 20, 30, 40, 50, 60, 70, 80, 90, 100];
  assert.equal(percentile(values, 50), 50);
  assert.equal(percentile(values, 90), 90);
  assert.equal(percentile(values, 95), 100);
  assert.equal(percentile(values, 0), 10);
  assert.equal(percentile([3, 1, 2], 100), 3);
});

test('summarize keeps every run and reports median, min, max and mean', () => {
  const runs = [3, 1, 2, 10];
  assert.deepEqual(summarize(runs), { runs: [3, 1, 2, 10], median: 2.5, min: 1, max: 10, mean: 4 });
});

test('budget share: how much of a 30 fps or 60 fps frame some milliseconds take', () => {
  assert.deepEqual(budgetShare(10), { percentOf30Fps: 30, percentOf60Fps: 60 });
});

test('relative difference: tiny for costs that differ only by rounding, 0 for equal ones', () => {
  assert.equal(relativeDifference(225.6, 225.6), 0);
  assert.ok(relativeDifference(0.1 + 0.2, 0.3) < 1e-9);
  assert.equal(relativeDifference(110, 100), 0.1);
  assert.equal(relativeDifference(100, 110), 10 / 110); // relative to the reference, the second argument
});
