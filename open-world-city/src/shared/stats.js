// @ts-check
// Small statistics helpers for the benchmark results.

/** @param {number[]} values */
const sorted = (values) => [...values].sort((a, b) => a - b);

/** @param {number[]} values */
export function median(values) {
  const order = sorted(values);
  const middle = Math.floor(order.length / 2);
  return order.length % 2 === 1 ? order[middle] : (order[middle - 1] + order[middle]) / 2;
}

/**
 * Nearest-rank percentile: the smallest value with at least p % of the values at or below it.
 * @param {number[]} values @param {number} p  0..100
 */
export function percentile(values, p) {
  const rank = Math.max(1, Math.ceil((p / 100) * values.length));
  return sorted(values)[rank - 1];
}

/** Every run, plus median, min, max and mean. @param {number[]} runs */
export function summarize(runs) {
  const total = runs.reduce((sum, value) => sum + value, 0);
  return {
    runs: [...runs],
    median: median(runs),
    min: Math.min(...runs),
    max: Math.max(...runs),
    mean: total / runs.length,
  };
}

/**
 * Share of one frame at 30 fps (33.3 ms) and at 60 fps (16.7 ms), in percent.
 * ms / (1000 / fps) * 100 = ms * fps / 10.
 * @param {number} ms
 */
export function budgetShare(ms) {
  return { percentOf30Fps: (ms * 30) / 10, percentOf60Fps: (ms * 60) / 10 };
}

/**
 * |a - b| relative to b: how far apart two costs are, ignoring float rounding scale.
 * @param {number} a @param {number} b  b must not be 0
 */
export function relativeDifference(a, b) {
  return Math.abs(a - b) / Math.abs(b);
}
