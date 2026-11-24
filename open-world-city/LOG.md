# Work log

Short log of what was done and why (ub-mode: "keep a log of every action and the reason").

## Make it work

1. **Project skeleton** (`package.json`, `jsconfig.json`, root `.gitignore`). Plain ES modules with JSDoc and
   `// @ts-check`, so the same files run in Node 24 and in a browser. `@types/node` is the only (dev) dependency,
   needed so `tsc` can check the tests and benchmarks. Reason: no build step, nothing to install at runtime.
2. **Seeded PRNG first** (`src/shared/random.js`, mulberry32, seed 2026). Test written first, failed with
   "module not found", then passed. Reason: every later phase (city, crowd, trips) needs determinism, so it
   goes first ("do first whatever helps every later phase").
3. **City data shape** (`src/shared/city.js`): intersections are ids `row * 33 + column`; a street segment is
   `{ id, from, to, isAvenue, speedKmh }`; the city keeps `openSegments` and `closedSegments`. Tests first
   (sizes, 576 avenues, 169 closures = 8 % of 2,112, connectivity, determinism, a tiny city that cannot lose
   that many streets). Closures are tried in seeded order and a closure that would disconnect the city is
   skipped, so connectivity holds by construction and is also tested.
4. **Low-level road graph** (`src/shared/road-graph.js`): one `Graph` shape (`nodeCount`, `x`, `y`, `edges[][]`,
   `maxSpeedMps`) that both A* searches share. Intersections keep their city ids; 9 intermediate nodes per open
   segment; edge cost = seconds. Tests first (node count, 10 m edges in both directions, 1.2 s / 0.72 s, closed
   segments have no road).
5. **Min-heap + A*** (`src/shared/min-heap.js`, `src/shared/astar.js`). One generic A* that returns the path, the
   edges taken, the cost and the nodes expanded. Tests: a hand-made graph where the cheapest path is not the
   shortest in links, start = goal, unreachable goal, and A* = Dijkstra (same A* with heuristic 0) on the city.
6. **Coarse graph + refine** (`src/routes/coarse-graph.js`) and **trips** (`src/routes/trips.js`). The coarse graph
   has the same `Graph` shape (its edges carry `via`), so it reuses the same A*: one decision in one place. Tests:
   a 2 × 2 city with known junctions/links/costs, link costs equal the sum of their low-level edges, and coarse
   cost = direct cost on 60 seeded trips. Decision: trips start/end at junctions (a corner with 2 links is
   folded into a link, so it is not a valid coarse start).
7. **Crowd** (`src/crowd/crowd.js`, `src/crowd/neighbor-search.js`): structure of arrays (`x`, `y`, `vx`, `vy`);
   a `NeighborSearch` interface (`prepare`, `neighborsOf` returning its distance checks) with two
   implementations. Tests first: same neighbour sets on 2,000 people, N(N-1) brute checks, inclusive radius,
   all 8 surrounding cells, calm/panic thinker counts, keep-walking between thinks, speed cap, bouncing.
   One test failed for a float reason (5.9 - 3.9 != 2 exactly): the test data was changed to exact binary
   values (3.5 / 5.5); the code was right.
8. **Streaming, traffic, frame world** (`src/budget/`). Tests first for each. The player drives one of the
   cars, so streaming reuses the traffic code. Two test expectations were wrong (block ids, a non-junction
   start) and were fixed in the tests after checking the geometry by hand. Removed a `|| 0` fallback in
   `carPosition` that could never fire (arrived cars divide by an Infinity cost, which is already 0).
9. **Stats** (`src/shared/stats.js`): median, nearest-rank percentile, summarize (keeps every run), budget share.
   Kept in `src/` so it is tested; the `bench/` scripts only orchestrate and have no branches.
10. **Benchmarks** (`bench/*.js` + `bench/harness.js`): 1 warm-up + 7 measured repetitions, all runs kept,
    machine info, seed and parameters in `results/*.json`. `tsc` caught `keyof STRATEGIES` (should be
    `keyof typeof STRATEGIES`); fixed.

## Make it right

11. **crapper** (`npm run coverage` → `coverage/lcov.info`, then `crapper`): every function under 10 on the first
    run; worst `findPath` 6.0 (CC 6, 100 % covered). `bench/` scripts are untested on purpose, so they were written
    without branches (CC 1, CRAP 2).
12. **dryer**: it only reads `.ts`, so it was run on a `.ts`-renamed copy of `src/` and `bench/` (the TypeScript
    parser reads plain JS) instead of changing the tool. No candidates at 0.8, nor at 0.6.
13. **mutator, first run:** 243 killed, 46 survived. What was done about them:
    - Real test gaps, now covered: vertical steering and its 0.5 gain, the y half of car interpolation (diagonal
      edge from a non-zero y), a car reaching the exact end of an edge, replanning never moves the car, replanning
      from the junction with coarse id 0, `stepTraffic` with no cars, a stale A* entry expanded only once, shuffle
      reaching all 6 orders of 3 items, crowd spread over the whole square in every direction, the grid's last
      cell with someone in the first cell, no wrap-around from the last column to the next row, separation
      weighted by 1/d² with neighbours at 1 m and 2 m.
    - Dead or redundant code removed: `seed + 1` for traffic (one seeded generator now feeds the world),
      `maxSpeedMps = 0` running max (now `Math.max` over segment speeds), index loops in `buildRoadGraph` and
      `classifyBlocks` (now a node list and `Uint8Array.map`), placeholder lattice values in `createGridSearch`
      (the lattice is built in `prepare`).
    - A real bug found on the way: `pickTrips` insisted on distinct pairs, so 60 cars in a 5-junction city looped
      forever. Uniqueness was not needed; removed (subtract before you add).
14. **A regression the benchmark caught:** to kill loop mutants, `walk` and `buildLattice` were rewritten with
    `forEach` / `Int32Array.from` callbacks. Crowd frames got 2.5× slower (calm, 5,000 people: 0.19 → 0.50 ms).
    Both were put back to plain loops; the mutants they leave are equivalent (below).
15. **mutator, final full run (`--mutate-all`):** 264 killed, 11 survived, 0 uncovered (96 %). All 11 are
    equivalent mutants, kept and explained here instead of bent code:
    - `<` → `<=` on loops over typed arrays (`walk`, brute force, lattice counting/placing, prefix sum): reading or
      writing one past the end of a typed array is a silent no-op in JS, and the extra index fails the distance
      test.
    - Prefix sum `cell = 1` → `0`, placing loop `person = 0` → `1`: adds `cellStart[-1]` (undefined → 0), and
      person 0's slot already holds 0 in a zero-filled `Int32Array`.
    - `columns - 1` → `columns + 1` / `columns - 0` in `cellsAround`: rows past the grid index past `cellStart`,
      so they are empty.
    - `side / cellSize` → `side * cellSize`: a bigger lattice with the same answers (only memory changes).
    - A* `>=` → `>`: on an equal-cost tie it switches to the other, equally cheap parent; cost and expanded count
      do not change.
    - Shuffle `i > 0` → `i >= 0`: swaps the first item with itself and draws one extra number; the city draws
      nothing after its shuffle.
16. **Final benchmarks** run after all changes, on an idle machine (the mutator was not running). Results are in
    `results/*.json` and the README tables.

## Final state

- 84 tests pass at that point (86 after the review fixes below; `npm test`, ~0.5 s); `tsc` (strict, checkJs) clean.
- crapper: worst 6.0 (`findPath`), all < 10. dryer: no candidates ≥ 0.8. mutator: 264 killed / 11 equivalent.
- Nothing committed (as asked).

## Review fixes (independent reviewer)

17. **Equal cost with a tolerance.** `tripsWithIdenticalCost` used `===` on floats and published 2/200. Test first for
    `relativeDifference` in `src/shared/stats.js` (one test expectation was wrong: the function is relative to the
    reference, the direct A* cost). The bench now reports `tripsWithEqualCost` (relative difference < 1e-9):
    200/200; `maxPercent` kept (1.3e-12 %).
18. **Rename `streaming` → `streamingBookkeeping`** in `SYSTEM_NAMES` and results (test changed first, failed, then
    passed). README says it does no I/O and no decompression.
19. **Node spacing sweep.** `buildRoadGraph(city, nodeSpacingM = 10)` (test first: 25 m → 3 in-between nodes,
    5 m → 19). `bench/routes.js` runs the same 200 trips at 5, 10 and 25 m; 10 m stays the headline. The speed-up
    goes 37× / 18× / 6.7× (nodes expanded) because the coarse graph's work does not depend on the spacing.
20. **Measured `npm run bench`:** 28 s on the M1 Pro (README updated).
21. Rechecked: 86 tests, tsc 0 errors, crapper worst 6.0, dryer no candidates at 0.8, mutator on the changed files
    38 killed / 0 survived. Benchmarks rerun on an idle machine; results/*.json and README tables updated.
