// @ts-check
// A binary min-heap of node ids keyed by priority: the A* open list.

export class MinHeap {
  /** @type {number[]} */ #items = [];
  /** @type {number[]} */ #priorities = [];

  get size() {
    return this.#items.length;
  }

  /** @param {number} item @param {number} priority */
  push(item, priority) {
    this.#items.push(item);
    this.#priorities.push(priority);
    this.#siftUp(this.#items.length - 1);
  }

  /** Removes and returns the item with the smallest priority. The heap must not be empty. */
  pop() {
    const top = this.#items[0];
    const lastItem = /** @type {number} */ (this.#items.pop());
    const lastPriority = /** @type {number} */ (this.#priorities.pop());
    if (this.#items.length > 0) {
      this.#items[0] = lastItem;
      this.#priorities[0] = lastPriority;
      this.#siftDown(0);
    }
    return top;
  }

  /** @param {number} index */
  #siftUp(index) {
    while (index > 0) {
      const parent = (index - 1) >> 1;
      if (this.#priorities[parent] <= this.#priorities[index]) return;
      this.#swap(index, parent);
      index = parent;
    }
  }

  /** @param {number} index */
  #siftDown(index) {
    for (;;) {
      const smallest = this.#smallestOf(index, 2 * index + 1, 2 * index + 2);
      if (smallest === index) return;
      this.#swap(index, smallest);
      index = smallest;
    }
  }

  /** @param {number} index @param {number[]} children */
  #smallestOf(index, ...children) {
    let smallest = index;
    for (const child of children) {
      if (child < this.#items.length && this.#priorities[child] < this.#priorities[smallest]) smallest = child;
    }
    return smallest;
  }

  /** @param {number} a @param {number} b */
  #swap(a, b) {
    [this.#items[a], this.#items[b]] = [this.#items[b], this.#items[a]];
    [this.#priorities[a], this.#priorities[b]] = [this.#priorities[b], this.#priorities[a]];
  }
}
