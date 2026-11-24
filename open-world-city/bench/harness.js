// @ts-check
// Shared benchmark plumbing: timing, repetitions, machine info and the JSON result files.
import os from 'node:os';
import { mkdirSync, writeFileSync } from 'node:fs';
import { performance } from 'node:perf_hooks';
import { SEED } from '../src/shared/random.js';

export const REPETITIONS = 7;
export const WARMUPS = 1;

/** Run `fn(i)` for i = 0 .. times - 1 and collect the results. @template T @param {number} times @param {(i: number) => T} fn */
export function repeat(times, fn) {
  return Array.from({ length: times }, (_, i) => fn(i));
}

/** Warm up (results thrown away), then collect REPETITIONS measured runs. @template T @param {() => T} run */
export function measure(run) {
  repeat(WARMUPS, run);
  return repeat(REPETITIONS, run);
}

/** Milliseconds `fn` takes, by performance.now(). @param {() => void} fn */
export function timeMs(fn) {
  const start = performance.now();
  fn();
  return performance.now() - start;
}

export function machineInfo() {
  const cpus = os.cpus();
  return {
    cpu: cpus[0].model,
    logicalCores: cpus.length,
    threadsUsed: 1,
    node: process.version,
    os: `${os.type()} ${os.release()} (${os.arch()})`,
    memoryGb: Math.round(os.totalmem() / 2 ** 30),
  };
}

/**
 * Write results/<name>.json with the machine, seed and repetitions next to the data.
 * @param {string} name @param {object} data
 */
export function writeResult(name, data) {
  const url = new URL(`../results/${name}.json`, import.meta.url);
  mkdirSync(new URL('.', url), { recursive: true });
  const result = {
    benchmark: name,
    date: new Date().toISOString(),
    machine: machineInfo(),
    seed: SEED,
    repetitions: REPETITIONS,
    warmups: WARMUPS,
    timer: 'performance.now()',
    ...data,
  };
  writeFileSync(url, `${JSON.stringify(result, null, 2)}\n`);
  console.log(`wrote ${url.pathname}`);
}

/** Round for printing. @param {number} value @param {number} [digits] */
export const round = (value, digits = 3) => Number(value.toFixed(digits));
