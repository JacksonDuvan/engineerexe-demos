// @ts-check
// A crowd of pedestrians at constant density. Each "think" finds the neighbours
// within 2 m and steers away from them (separation). Time slicing: in calm mode a
// person thinks on 1 frame out of `thinkEvery` and keeps walking in between.

export const AREA_PER_PERSON_M2 = 25;
export const NEIGHBOR_RADIUS_M = 2;
export const MIN_SPEED_MPS = 0.5;
export const MAX_SPEED_MPS = 1.5;
export const SEPARATION_GAIN = 0.5;
export const CALM_THINK_EVERY = 8;
export const PANIC_THINK_EVERY = 1;
export const FRAME_SECONDS = 1 / 30;

/**
 * Structure of arrays: person i is at (x[i], y[i]) walking at (vx[i], vy[i]) m/s.
 * Everyone stays inside the square [0, side] x [0, side].
 * @typedef {object} Crowd
 * @property {number} count
 * @property {number} side  metres
 * @property {Float64Array} x
 * @property {Float64Array} y
 * @property {Float64Array} vx
 * @property {Float64Array} vy
 */

/** @typedef {{ x: number, y: number, vx: number, vy: number }} Person */

/**
 * `count` people at seeded random spots, each walking in a random direction.
 * @param {number} count
 * @param {import('../shared/random.js').Random} random
 */
export function createCrowd(count, random) {
  const side = Math.sqrt(AREA_PER_PERSON_M2 * count);
  const people = Array.from({ length: count }, () => {
    const heading = random.between(0, 2 * Math.PI);
    const speed = random.between(MIN_SPEED_MPS, MAX_SPEED_MPS);
    return {
      x: random.between(0, side),
      y: random.between(0, side),
      vx: speed * Math.cos(heading),
      vy: speed * Math.sin(heading),
    };
  });
  return crowdFromPeople(side, people);
}

/**
 * @param {number} side
 * @param {Person[]} people
 * @returns {Crowd}
 */
export function crowdFromPeople(side, people) {
  /** @param {(person: Person) => number} pick */
  const column = (pick) => Float64Array.from(people, pick);
  return {
    count: people.length,
    side,
    x: column((person) => person.x),
    y: column((person) => person.y),
    vx: column((person) => person.vx),
    vy: column((person) => person.vy),
  };
}

/**
 * Sum of the vectors pointing away from each neighbour, weighted by 1 / distance²,
 * so closer neighbours push harder. A neighbour on the exact same spot is ignored.
 * @param {Crowd} crowd
 * @param {number} person
 * @param {number[]} neighbors
 */
export function separation(crowd, person, neighbors) {
  let x = 0;
  let y = 0;
  for (const other of neighbors) {
    const dx = crowd.x[person] - crowd.x[other];
    const dy = crowd.y[person] - crowd.y[other];
    const distanceSquared = dx * dx + dy * dy;
    if (distanceSquared === 0) continue;
    x += dx / distanceSquared;
    y += dy / distanceSquared;
  }
  return { x, y };
}

/**
 * @typedef {object} StepOptions
 * @property {number} frame
 * @property {number} thinkEvery  8 for calm (time sliced), 1 for panic
 * @property {number} [dt]        seconds per frame
 */

/**
 * One frame: the people whose turn it is think, then everyone walks.
 * @param {Crowd} crowd
 * @param {import('./neighbor-search.js').NeighborSearch} search
 * @param {StepOptions} options
 * @returns {{ thinkers: number, checks: number }}
 */
export function stepCrowd(crowd, search, { frame, thinkEvery, dt = FRAME_SECONDS }) {
  search.prepare(crowd);
  /** @type {number[]} */
  const neighbors = [];
  let thinkers = 0;
  let checks = 0;
  for (let person = frame % thinkEvery; person < crowd.count; person += thinkEvery) {
    checks += search.neighborsOf(crowd, person, NEIGHBOR_RADIUS_M, neighbors);
    steer(crowd, person, separation(crowd, person, neighbors));
    thinkers++;
  }
  walk(crowd, dt);
  return { thinkers, checks };
}

/**
 * @param {Crowd} crowd @param {number} person @param {{ x: number, y: number }} push
 */
function steer(crowd, person, push) {
  const vx = crowd.vx[person] + SEPARATION_GAIN * push.x;
  const vy = crowd.vy[person] + SEPARATION_GAIN * push.y;
  const scale = Math.min(1, MAX_SPEED_MPS / Math.hypot(vx, vy));
  crowd.vx[person] = vx * scale;
  crowd.vy[person] = vy * scale;
}

/** @param {Crowd} crowd @param {number} dt */
function walk(crowd, dt) {
  for (let person = 0; person < crowd.count; person++) {
    crowd.x[person] += crowd.vx[person] * dt;
    crowd.y[person] += crowd.vy[person] * dt;
    bounce(crowd.x, crowd.vx, person, crowd.side);
    bounce(crowd.y, crowd.vy, person, crowd.side);
  }
}

/**
 * Reflect a position that left [0, side] back inside and reverse its velocity.
 * @param {Float64Array} position @param {Float64Array} velocity @param {number} person @param {number} side
 */
function bounce(position, velocity, person, side) {
  const inside = Math.min(Math.max(position[person], -position[person]), 2 * side - position[person]);
  if (inside === position[person]) return;
  position[person] = inside;
  velocity[person] = -velocity[person];
}
