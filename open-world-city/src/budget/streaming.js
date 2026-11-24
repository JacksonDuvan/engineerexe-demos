// @ts-check
// Streaming bookkeeping: every frame, give each block a level of detail by its
// distance to the player, and list the blocks that must be loaded or unloaded.
// (Only the bookkeeping: no files are read and nothing is drawn.)

/** Lower number = more detail. */
export const Detail = Object.freeze({ FULL: 0, SIMPLIFIED: 1, BOX: 2, UNLOADED: 3 });

/** Outer edge of each ring, in metres, from the most detailed level outwards. */
export const RING_EDGES_M = Object.freeze([250, 600, 1000]);

/** @param {number} distanceM */
export function detailFor(distanceM) {
  const ring = RING_EDGES_M.findIndex((edge) => distanceM <= edge);
  return ring === -1 ? Detail.UNLOADED : ring;
}

/** @typedef {{ blocksPerSide: number, blockSizeM: number }} BlockLayout */
/** @typedef {{ x: number, y: number }} Point */

/**
 * Block ids run row by row: id = row * blocksPerSide + column.
 * @param {BlockLayout} layout
 * @param {Point} player
 */
export function classifyBlocks(layout, player) {
  const { blocksPerSide, blockSizeM } = layout;
  return new Uint8Array(blocksPerSide * blocksPerSide).map((_, block) => {
    const centreX = ((block % blocksPerSide) + 0.5) * blockSizeM;
    const centreY = (Math.floor(block / blocksPerSide) + 0.5) * blockSizeM;
    return detailFor(Math.hypot(centreX - player.x, centreY - player.y));
  });
}

/**
 * @typedef {object} Streaming
 * @property {BlockLayout} layout
 * @property {Uint8Array} levels  the level each block has now
 */

/** Nothing is loaded before the first frame. @param {BlockLayout} layout @returns {Streaming} */
export function createStreaming(layout) {
  const levels = new Uint8Array(layout.blocksPerSide * layout.blocksPerSide).fill(Detail.UNLOADED);
  return { layout, levels };
}

/**
 * Reclassify every block and report what changed: gaining detail means load,
 * losing detail means unload.
 * @param {Streaming} streaming
 * @param {Point} player
 */
export function stepStreaming(streaming, player) {
  const next = classifyBlocks(streaming.layout, player);
  /** @type {number[]} */ const toLoad = [];
  /** @type {number[]} */ const toUnload = [];
  next.forEach((level, block) => {
    if (level < streaming.levels[block]) toLoad.push(block);
    if (level > streaming.levels[block]) toUnload.push(block);
  });
  streaming.levels = next;
  return { toLoad, toUnload };
}
