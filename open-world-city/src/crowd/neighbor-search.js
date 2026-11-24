// @ts-check
// Two ways to answer "who is within r metres of person i?".
//  - Brute force: check every other person. N people -> N x (N - 1) checks a frame.
//  - Uniform grid (Reynolds 2000, "bin-lattice spatial subdivision"): drop everyone
//    into square cells of side r; a neighbour can only be in your cell or the 8 around it.

/**
 * @typedef {object} NeighborSearch
 * @property {(crowd: import('./crowd.js').Crowd) => void} prepare
 *   called once per frame, after people moved
 * @property {(crowd: import('./crowd.js').Crowd, person: number, radius: number, out: number[]) => number}
 *   neighborsOf  fills `out` with the neighbours of `person` and returns how many distances it checked
 */

/**
 * Is `other` within `radius` of `person`? (Squared distances: no square root needed.)
 * @param {import('./crowd.js').Crowd} crowd @param {number} person @param {number} other @param {number} radius
 */
function isWithin(crowd, person, other, radius) {
  const dx = crowd.x[person] - crowd.x[other];
  const dy = crowd.y[person] - crowd.y[other];
  return dx * dx + dy * dy <= radius * radius;
}

/** @returns {NeighborSearch} */
export function createBruteForceSearch() {
  return {
    prepare() {},
    neighborsOf(crowd, person, radius, out) {
      out.length = 0;
      for (let other = 0; other < crowd.count; other++) {
        if (other !== person && isWithin(crowd, person, other, radius)) out.push(other);
      }
      return crowd.count - 1;
    },
  };
}

/**
 * @param {number} cellSize  use the search radius
 * @returns {NeighborSearch}
 */
export function createGridSearch(cellSize) {
  /** @type {Lattice | undefined} */
  let lattice;

  return {
    prepare(crowd) {
      lattice = buildLattice(crowd, cellSize);
    },
    neighborsOf(crowd, person, radius, out) {
      const { columns, cellStart, people } = /** @type {Lattice} */ (lattice); // prepare() runs first
      out.length = 0;
      let checks = 0;
      const column = Math.floor(crowd.x[person] / cellSize);
      const row = Math.floor(crowd.y[person] / cellSize);
      for (const cell of cellsAround(column, row, columns)) {
        for (let slot = cellStart[cell]; slot < cellStart[cell + 1]; slot++) {
          const other = people[slot];
          if (other === person) continue;
          checks++;
          if (isWithin(crowd, person, other, radius)) out.push(other);
        }
      }
      return checks;
    },
  };
}

/**
 * The bin lattice: `columns` x `columns` square cells; cell c holds
 * people[cellStart[c]] .. people[cellStart[c + 1] - 1].
 * @typedef {{ columns: number, cellStart: Int32Array, people: Int32Array }} Lattice
 */

/**
 * Sort everyone into cells with a counting sort: count per cell, add up, place.
 * @param {import('./crowd.js').Crowd} crowd
 * @param {number} cellSize
 * @returns {Lattice}
 */
function buildLattice(crowd, cellSize) {
  const columns = Math.floor(crowd.side / cellSize) + 1;
  const cellCount = columns * columns;
  const cells = new Int32Array(crowd.count);
  const cellStart = new Int32Array(cellCount + 1);
  for (let person = 0; person < crowd.count; person++) {
    cells[person] = Math.floor(crowd.y[person] / cellSize) * columns + Math.floor(crowd.x[person] / cellSize);
    cellStart[cells[person] + 1]++;
  }
  for (let cell = 1; cell <= cellCount; cell++) cellStart[cell] += cellStart[cell - 1];
  const next = cellStart.slice(0, cellCount);
  const people = new Int32Array(crowd.count);
  for (let person = 0; person < crowd.count; person++) people[next[cells[person]]++] = person;
  return { columns, cellStart, people };
}

/**
 * The ids of the (up to) 9 cells around (column, row) that lie inside the grid.
 * @param {number} column @param {number} row @param {number} columns
 */
function cellsAround(column, row, columns) {
  const cells = [];
  for (let r = Math.max(row - 1, 0); r <= Math.min(row + 1, columns - 1); r++) {
    for (let c = Math.max(column - 1, 0); c <= Math.min(column + 1, columns - 1); c++) {
      cells.push(r * columns + c);
    }
  }
  return cells;
}
