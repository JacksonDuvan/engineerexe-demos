// @ts-check
// Seeded pseudo-random numbers, so every run of every demo is identical.

/** The seed every demo and benchmark uses. */
export const SEED = 2026;

/**
 * @typedef {object} Random
 * @property {() => number} next              uniform in [0, 1)
 * @property {(n: number) => number} integer  whole number in [0, n)
 * @property {(min: number, max: number) => number} between  uniform in [min, max)
 * @property {<T>(items: T[]) => T[]} shuffle  Fisher-Yates, in place; returns the same array
 */

/**
 * mulberry32: a tiny 32-bit generator by Tommy Ettinger. Good enough for demos,
 * not for cryptography.
 * @param {number} seed
 * @returns {Random}
 */
export function createRandom(seed) {
  let state = seed >>> 0;

  function next() {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  }

  /** @param {number} n */
  const integer = (n) => Math.floor(next() * n);

  /** @param {number} min @param {number} max */
  const between = (min, max) => min + next() * (max - min);

  /** @template T @param {T[]} items */
  function shuffle(items) {
    for (let i = items.length - 1; i > 0; i--) {
      const j = integer(i + 1);
      [items[i], items[j]] = [items[j], items[i]];
    }
    return items;
  }

  return { next, integer, between, shuffle };
}
