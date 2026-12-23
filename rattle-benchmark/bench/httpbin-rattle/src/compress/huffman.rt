//! Huffman codes with a limit on their length.

/// The length of each symbol's code, or 0 for one that isn't used. A lone symbol gets length 1.
pub fn lengths(counts: &[u32], limit: u8) -> Vec<u8> {
    let used: Vec<usize> = (0..counts.len()).filter(|&symbol| counts[symbol] > 0).collect();
    let mut lengths = vec![0u8; counts.len()];
    if used.len() < 2 {
        for &symbol in &used {
            lengths[symbol] = 1;
        }
        return lengths;
    }
    // Rounding small counts up flattens the tree until it fits, as Brotli's encoder does.
    let mut floor = 1;
    loop {
        let weights: Vec<u32> = used.iter().map(|&symbol| counts[symbol].max(floor)).collect();
        let depths = tree_depths(&weights);
        if depths.iter().all(|&depth| depth <= limit as u32) {
            for (&symbol, &depth) in used.iter().zip(&depths) {
                lengths[symbol] = depth as u8;
            }
            return lengths;
        }
        floor *= 2;
    }
}

/// The depth of each leaf in a Huffman tree, built with two queues.
fn tree_depths(weights: &[u32]) -> Vec<u32> {
    let count = weights.len();
    let mut leaves: Vec<usize> = (0..count).collect();
    leaves.sort_by(|&a, &b| weights[a].cmp(&weights[b]).then(b.cmp(&a)));
    // Nodes from `count` on are inner ones, in order of weight.
    let mut totals: Vec<u64> = weights.iter().map(|&weight| weight as u64).collect();
    let mut parents = vec![0usize; 2 * count - 1];
    let (mut next_leaf, mut next_inner) = (0, count);
    for inner in count..2 * count - 1 {
        let mut total = 0;
        for _ in 0..2 {
            let takes_leaf = next_leaf < count
                && (next_inner >= inner || totals[leaves[next_leaf]] <= totals[next_inner]);
            let node = if takes_leaf {
                next_leaf += 1;
                leaves[next_leaf - 1]
            } else {
                next_inner += 1;
                next_inner - 1
            };
            parents[node] = inner;
            total += totals[node];
        }
        totals.push(total);
    }
    let mut depths = vec![0u32; 2 * count - 1];
    for node in (0..2 * count - 2).rev() {
        depths[node] = depths[parents[node]] + 1;
    }
    depths.truncate(count);
    depths
}

/// The canonical codes for these lengths, with their bits reversed, as Deflate and Brotli send them.
pub fn reversed_codes(lengths: &[u8]) -> Vec<u32> {
    let mut starts = [0u32; 17];
    for &length in lengths {
        if length > 0 {
            starts[length as usize + 1] += 1;
        }
    }
    let mut code = 0;
    for length in 1..17 {
        code = (code + starts[length]) << 1;
        starts[length] = code;
    }
    lengths
        .iter()
        .map(|&length| {
            if length == 0 {
                return 0;
            }
            let code = starts[length as usize];
            starts[length as usize] += 1;
            code.reverse_bits() >> (32 - length as u32)
        })
        .collect()
}
