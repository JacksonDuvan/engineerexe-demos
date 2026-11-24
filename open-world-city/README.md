# Open-world city: three measured demos

> **Disclaimer.** Our own demos of general open-world techniques. Not Rockstar or GTA VI code; nothing here comes
> from the game. The city, the numbers and the code are ours, written to explain the ideas in a video.

Three small JavaScript demos on one shared toy city, each with tests and a benchmark that writes its raw
numbers to [`results/`](results/):

1. **`crowd`**: finding the people near each pedestrian, by brute force vs a uniform grid, and *time slicing*
   (calm vs panic).
2. **`routes`**: A* on the full road graph vs A* on a *coarse* graph of junctions, refined back to the road.
3. **`budget`**: one simulated frame of the city (crowd + traffic + streaming bookkeeping) on one CPU thread,
   as a share of a 30 fps and a 60 fps frame.

Everything is deterministic: one seeded generator (mulberry32, seed `2026`), no `Math.random`.

## Run it

Node 24 or newer. No runtime dependencies (`@types/node` is only for the type checker).

```bash
cd open-world-city
npm install          # only needed for `npm run typecheck`
npm test             # node:test, about half a second
npm run coverage     # writes coverage/lcov.info
npm run typecheck    # tsc over the JSDoc types (// @ts-check)
npm run bench        # all three benchmarks (28 s on an Apple M1 Pro); writes results/*.json
node bench/crowd.js  # or one at a time: crowd.js, routes.js, budget.js
```

The files under `src/` are plain ES modules with no Node imports, so they also run in a browser as-is
(`<script type="module">`). Only `bench/` uses Node (`node:os`, `node:fs`).

## The shared city

The same city as the earlier short video: **32 × 32 blocks of 100 m** (3.2 km a side), so the streets form
**33 × 33 = 1,089 intersections** and **2,112 street segments**.

- **Avenues:** every 4th street (rows and columns 0, 4, 8, … 32) is an avenue at **50 km/h**; the rest are
  streets at **30 km/h**. 576 of the 2,112 segments are avenue.
- **Closed streets:** a seeded **8 %** of the segments (169) are closed, so routes are not trivial. A closure that
  would cut the city in two is skipped; a test checks the city stays connected.
- **Low-level road graph:** a node every **10 m** along each open street, so a 100 m segment is
  intersection + 9 intermediate nodes + intersection. Edge cost = travel time in seconds
  (1.2 s per 10 m on a street, 0.72 s on an avenue).

Code: [`src/shared/city.js`](src/shared/city.js), [`src/shared/road-graph.js`](src/shared/road-graph.js).

## What each demo measures

### 1. Crowd neighbour search (`src/crowd/`, `bench/crowd.js`)

Pedestrians at constant density, **1 person per 25 m²** (the square's side is √(25·N)), at seeded positions,
each walking at 0.5–1.5 m/s. A *think* = find every neighbour within **2 m** and steer away from them
(separation, weighted by 1/distance²).

- **Brute force:** every person checks every other person: N × (N − 1) distance checks per frame.
- **Uniform grid** (Reynolds 2000, *bin-lattice spatial subdivision*): drop everyone into 2 m × 2 m cells
  (cell = radius), then check only your own cell and the 8 around it. The grid is rebuilt every frame with a
  counting sort (O(N)).

A test checks both strategies return **exactly the same neighbour sets**. The benchmark measures ms per frame
with everyone thinking, for N = 100, 1,000 and 10,000, and counts the distance checks.

**Time slicing:** in *calm* mode each person thinks on 1 frame out of **k = 8** (staggered: person i thinks when
`i mod 8 == frame mod 8`, so each frame ~N/8 think) and keeps walking with their last velocity in between; in
*panic* mode everyone thinks every frame. Measured with the grid at N = 5,000 and 10,000, 240 frames.

### 2. Routing (`src/routes/`, `bench/routes.js`)

- **Direct A*** (Hart, Nilsson & Raphael 1968) on the low-level graph. Heuristic: straight-line distance / 50 km/h
  (the fastest speed), which never overestimates, so A* returns the cheapest path.
- **Coarse graph:** keep only junctions (nodes with 3 or more links, or dead ends) and fold each chain of in-between
  nodes into one link that stores its total cost and the low-level nodes it contains. Run the same A* on that small
  graph, then expand each link back into its low-level nodes (*refine*).

Trips start and end at junctions. A test checks both give **the same cost** on many seeded random trips. The
benchmark runs **200 seeded trips at least 1.5 km apart** (straight line) and reports nodes expanded (popped from
the open list), ms per query and the cost difference.

This is the idea described in the Take-Two Interactive patent
[US11071916B2](https://patents.google.com/patent/US11071916B2/en) (a coarse graph over the road network) and,
more generally, hierarchical pathfinding (Botea, Müller & Schaeffer 2004, HPA*). **A patent does not prove that any
game uses it**; we only implement the general idea.

Here the coarse graph is exact, because folding a chain of 2-link nodes loses no choices. HPA* in general
trades a little optimality for speed; this demo does not.

### 3. Frame budget (`src/budget/`, `bench/budget.js`)

One simulated frame of the demo city, **one CPU thread, no rendering**:

- **crowd:** 5,000 pedestrians, uniform grid, time slicing k = 8 (calm);
- **traffic:** 300 cars following their routes; each frame 1/60 of the cars (5) ask for a new route, planned on the
  coarse graph from the next junction ahead of them;
- **streaming bookkeeping** (as in the short video): the player drives one of the cars; every frame each of the
  1,024 blocks gets a level by the distance from the player to its centre: up to **250 m full detail**, **600 m
  simplified**, **1,000 m block box**, beyond that **unloaded**; blocks that gain detail are listed to load, blocks
  that lose it to unload. The system is called `streamingBookkeeping` in the code and results: it does **no I/O
  and no decompression**, only the decision of what to load.

The benchmark averages ms per system per frame over **300 frames** (after 60 warm-up frames), and reports the
total as a share of the **33.3 ms** (30 fps) and **16.7 ms** (60 fps) budgets. It also runs a **panic** variant
(crowd thinks every frame).

## Results

Measured on **Apple M1 Pro, Node v24.22.2, macOS (Darwin 25.6.0, arm64), one thread**, seed 2026.
Median of 7 repetitions (after 1 warm-up); min–max in brackets. Raw runs: [`results/`](results/).

### 1. Crowd: brute force vs uniform grid (everyone thinks every frame)

| Pedestrians | Brute force ms/frame | Grid ms/frame | Speed-up | Brute distance checks/frame | Grid distance checks/frame |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 100 | 0.027 [0.027–0.030] | 0.014 [0.014–0.019] | 1.9× | 9,900 | 97 |
| 1,000 | 2.18 [2.17–2.33] | 0.138 [0.137–0.147] | 16× | 999,000 | 1,267 |
| 10,000 | 212 [210–225] | 1.57 [1.55–1.66] | 135× | 99,990,000 | 14,334 |

Brute-force checks grow as N²; grid checks grow as N (about 1.4 per person). The ms include walking and, for
the grid, rebuilding it every frame, which is why the speed-up is smaller than the ratio of checks.

### 1b. Crowd: time slicing with the grid (240 frames)

| Pedestrians | Calm, k = 8 (ms/frame) | Panic, k = 1 (ms/frame) | Panic / calm | Checks/frame calm → panic |
| ---: | ---: | ---: | ---: | ---: |
| 5,000 | 0.188 [0.184–0.198] | 0.689 [0.678–0.705] | 3.7× | 755 → 5,453 |
| 10,000 | 0.384 [0.377–0.399] | 1.37 [1.37–1.56] | 3.6× | 1,503 → 10,836 |

Panic does 8× the thinking but costs 3.6×, because walking and rebuilding the grid happen every frame in both modes.

### 2. Routes: direct A* vs coarse graph + refine (200 trips ≥ 1.5 km apart)

Low-level graph: **18,576 nodes**, 19,430 two-way edges. Coarse graph: **1,026 junctions**, 1,880 two-way links,
built once in 1.0 ms. Median trip: 226 s of driving, 291 low-level nodes.

| | Nodes expanded: median (p90, max) | ms per query: median (p90, p99) |
| --- | ---: | ---: |
| Direct A* (low-level) | 3,859 (7,928, 14,278) | 0.915 (1.94, 3.51) |
| Coarse A* + refine | 216 (439, 783) | 0.051 (0.103, 0.174) |
| Ratio | **17.9× fewer** | **18.1× faster** |

**Cost difference: 0 %.** All 200 trips have equal cost (relative difference below 10⁻⁹; the largest is
1.3 × 10⁻¹² %, the same seconds added in a different order, so an exact `===` would wrongly call most of them
different). 148 of 200 trips return the very same nodes; the others are different paths of equal cost.

**The ratio depends on the node spacing.** With a node every 10 m, 9 of every 10 low-level nodes are mid-street
points that offer no choice; the coarse graph skips them, so its work does not change with the spacing while
direct A* grows with it. Same 200 trips, medians:

| Node spacing | Low-level nodes | Expanded: direct / coarse | ms per query: direct / coarse | Speed-up (ms) |
| ---: | ---: | ---: | ---: | ---: |
| 5 m | 38,006 | 7,919 / 216 (37×) | 1.84 / 0.053 | 35× |
| **10 m (headline)** | 18,576 | 3,859 / 216 (18×) | 0.915 / 0.051 | 18× |
| 25 m | 6,918 | 1,440 / 216 (6.7×) | 0.295 / 0.049 | 6.0× |

All three spacings give equal costs on all 200 trips. The honest claim is therefore "the coarse graph removes
the nodes that offer no choice"; how big the win is depends on how many such nodes the low-level graph has.

### 3. Frame budget: one simulated frame, one thread (300 frames)

| System | Calm (ms/frame) | Panic (ms/frame) |
| --- | ---: | ---: |
| Crowd: 5,000 pedestrians, grid | 0.185 [0.185–0.189] | 0.660 [0.654–0.723] |
| Traffic: 300 cars, 5 coarse replans/frame | 0.232 [0.225–0.242] | 0.232 [0.223–0.262] |
| Streaming bookkeeping (`streamingBookkeeping`): 1,024 blocks | 0.132 [0.131–0.139] | 0.133 [0.131–0.139] |
| **Total** | **0.549** [0.542–0.570] | **1.02** [1.01–1.12] |
| Share of 33.3 ms (30 fps) | **1.6 %** | **3.1 %** |
| Share of 16.7 ms (60 fps) | 3.3 % | 6.1 % |

This is the simulation logic only, on a toy city: no rendering, physics, animation or audio. The streaming row is
**bookkeeping only**: it classifies blocks by distance and lists what to load or unload; it does no disk I/O and
no decompression, which in a real game run on other threads and cost far more.

## Method

- Benchmarks are separate scripts in `bench/`. Each case runs **1 warm-up repetition, then 7 measured
  repetitions**; the JSON keeps **every run** plus median, min, max and mean. Timing uses `performance.now()`.
- Single thread: no workers. The machine is recorded in every results file (`os.cpus()[0].model`, Node version).
- Inputs come from seed 2026; parameters are written next to the numbers.
- Your numbers will differ on another machine; the *ratios* are the point.

Code quality: tests written first (`node:test`), JSDoc types checked by `tsc` with `strict`, every function under
CRAP 10 ([crapper](https://github.com/unclebob/crapper)), no duplication at 0.8 or above
([dryer](https://github.com/unclebob/dryer)), mutation tested ([mutator](https://github.com/unclebob/mutator)).
See [`LOG.md`](LOG.md).

## Glossary

| Term | Meaning here |
| --- | --- |
| block | One 100 m × 100 m square of the city; 1,024 of them. |
| intersection | A street crossing, 33 × 33 of them; id = row × 33 + column. |
| segment | The street between two neighbouring intersections (100 m). |
| junction | An intersection with 3+ open links, or a dead end: a node of the coarse graph. |
| low-level graph | The road graph with a node every 10 m. |
| coarse graph | Junctions only; each link folds a chain of low-level nodes. |
| refine | Expanding a coarse path back into low-level nodes. |
| expanded | A node popped from A*'s open list (and not already done). |
| think | A pedestrian's neighbour search + steering for one frame. |
| time slicing | Spreading thinks over k frames: each person thinks on 1 frame out of k. |
| calm / panic | k = 8 / k = 1. |
| distance check | One "is this person within 2 m?" test. |

## References

- C. W. Reynolds (2000). *Interaction with Groups of Autonomous Characters*. GDC 2000.
  [PDF](https://www.cs.princeton.edu/courses/archive/spr01/cs598b/papers/reynolds00.pdf)
- P. E. Hart, N. J. Nilsson, B. Raphael (1968). *A Formal Basis for the Heuristic Determination of Minimum Cost
  Paths*. IEEE Transactions on Systems Science and Cybernetics 4(2): 100–107.
  [doi:10.1109/TSSC.1968.300136](https://doi.org/10.1109/TSSC.1968.300136)
- A. Botea, M. Müller, J. Schaeffer (2004). *Near Optimal Hierarchical Path-Finding*. Journal of Game Development
  1(1). [PDF](https://sites.ualberta.ca/~mmueller/ps/hpastar.pdf)
- US patent [US11071916B2](https://patents.google.com/patent/US11071916B2/en) (Take-Two Interactive): a coarse
  graph over the road network. A patent describes an invention; it does not show that a game uses it.
- Unreal Engine documentation, *World Partition* (grid-based streaming of a large world by distance):
  [dev.epicgames.com/documentation/en-us/unreal-engine/world-partition-in-unreal-engine](https://dev.epicgames.com/documentation/en-us/unreal-engine/world-partition-in-unreal-engine)

## En español

**Aviso.** Son demos nuestras de técnicas generales de mundo abierto. No es código de Rockstar ni de GTA VI; nada de
esto viene del juego.

Tres demos pequeñas sobre la misma ciudad de juguete (32 × 32 manzanas de 100 m, avenidas cada 4 calles a 50 km/h,
calles a 30 km/h y un 8 % de tramos cerrados sin partir la ciudad):

1. **Multitud:** buscar a los vecinos a menos de 2 m de cada peatón, comparando fuerza bruta con una cuadrícula
   uniforme, y repartir el «pensar» entre fotogramas (calma: cada persona piensa 1 de cada 8 fotogramas; pánico:
   todos, siempre).
2. **Rutas:** A* sobre el grafo completo de calles (un nodo cada 10 m) frente a A* sobre un grafo «grueso» solo de
   cruces, que luego se expande al detalle. Mismo coste (diferencia solo de redondeo), muchos menos nodos.
3. **Presupuesto de un fotograma:** multitud + tráfico + streaming en un solo hilo de CPU, como porcentaje de un
   fotograma a 30 fps (33,3 ms) y a 60 fps (16,7 ms).

Resultados en un Apple M1 Pro, un solo hilo: con 10.000 peatones la cuadrícula es 135 veces más rápida que la
fuerza bruta (1,6 ms frente a 212 ms por fotograma); el grafo grueso expande 18 veces menos nodos (216 frente a
3.859) con el mismo coste, con un nodo cada 10 m (37 veces con uno cada 5 m, 6,7 con uno cada 25 m: la ventaja
depende de cuántos nodos sin cruce tenga el grafo); y el fotograma simulado completo ocupa 0,55 ms, el 1,6 % de un
fotograma a 30 fps (1,0 ms y 3,1 % en pánico). El streaming medido es solo la contabilidad (qué cargar), sin leer
ni descomprimir nada.

Para correrlo: `npm test` y `npm run bench` dentro de `open-world-city/`. Los números de tu máquina serán otros;
lo que importa son las proporciones.
