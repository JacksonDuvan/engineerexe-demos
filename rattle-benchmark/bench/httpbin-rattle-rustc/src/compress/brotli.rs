//! Brotli (RFC 7932). One meta-block with one code of each kind: it uses neither the format's static
//! dictionary nor its context modelling, so its output is larger than Google's encoder makes.

use super::bits::BitWriter;
use super::huffman::{lengths, reversed_codes};
use super::matches::{Effort, sequences};

/// The default window of Google's encoder, 2^22 bytes.
const WINDOW_BITS: u32 = 22;

const EFFORT: Effort = Effort {
    shortest: 4,
    longest: 1 << 20,
    window: (1 << WINDOW_BITS) - 16,
    chain: 256,
    nice: 512,
    lazy: 64,
};

/// The first value and the number of extra bits of each class of insert lengths.
const INSERT_CLASSES: [(u32, u32); 24] = [
    (0, 0), (1, 0), (2, 0), (3, 0), (4, 0), (5, 0), (6, 1), (8, 1), (10, 2), (14, 2), (18, 3), (26, 3),
    (34, 4), (50, 4), (66, 5), (98, 5), (130, 6), (194, 7), (322, 8), (578, 9), (1090, 10), (2114, 12),
    (6210, 14), (22594, 24),
];

/// The same for copy lengths.
const COPY_CLASSES: [(u32, u32); 24] = [
    (2, 0), (3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 1), (12, 1), (14, 2), (18, 2),
    (22, 3), (30, 3), (38, 4), (54, 4), (70, 5), (102, 5), (134, 6), (198, 7), (326, 8), (582, 9),
    (1094, 10), (2118, 24),
];

/// The order in which the lengths of the codes for code lengths are sent.
const HEADER_ORDER: [usize; 18] = [1, 2, 3, 4, 0, 5, 17, 6, 16, 7, 8, 9, 10, 11, 12, 13, 14, 15];
/// The fixed code for those lengths, as bits and their count.
const HEADER_CODE: [(u32, u32); 6] = [(0, 2), (7, 4), (3, 3), (2, 2), (1, 2), (15, 4)];

struct Command {
    symbol: usize,
    insert_extra: (u32, u32),
    copy_extra: (u32, u32),
    literals: usize,
    length: usize,
    /// The symbol and extra bits of a distance that isn't implied.
    distance: Option<(usize, u32, u32)>,
}

pub fn brotli(text: &[u8]) -> Vec<u8> {
    let mut out = BitWriter::new(Vec::with_capacity(text.len() / 2 + 64));
    out.write((WINDOW_BITS - 17) << 1 | 1, 4);
    if text.is_empty() {
        out.write(3, 2);
        return out.finish();
    }

    let commands = commands(text);
    let mut literal_counts = [0u32; 256];
    let mut command_counts = [0u32; 704];
    let mut distance_counts = [0u32; 64];
    let mut at = 0;
    for command in &commands {
        command_counts[command.symbol] += 1;
        for &byte in &text[at..at + command.literals] {
            literal_counts[byte as usize] += 1;
        }
        at += command.literals + command.length;
        if let Some((symbol, _, _)) = command.distance {
            distance_counts[symbol] += 1;
        }
    }

    // The last meta-block, which isn't empty.
    out.write(1, 2);
    let size = text.len() as u32 - 1;
    let nibbles = if size < 1 << 16 { 4 } else if size < 1 << 20 { 5 } else { 6 };
    out.write(nibbles - 4, 2);
    out.write(size, nibbles * 4);
    // One block type of each kind, no postfix or direct distances, one context mode, one tree each.
    out.write(0, 3 + 6 + 2 + 2);
    let literal_code = write_code(&mut out, &literal_counts, 8);
    let command_code = write_code(&mut out, &command_counts, 10);
    let distance_code = write_code(&mut out, &distance_counts, 6);

    let mut at = 0;
    for command in &commands {
        command_code.write(&mut out, command.symbol);
        out.write(command.insert_extra.0, command.insert_extra.1);
        out.write(command.copy_extra.0, command.copy_extra.1);
        for &byte in &text[at..at + command.literals] {
            literal_code.write(&mut out, byte as usize);
        }
        at += command.literals + command.length;
        if let Some((symbol, extra, extra_bits)) = command.distance {
            distance_code.write(&mut out, symbol);
            out.write(extra, extra_bits);
        }
    }
    out.finish()
}

fn class_of(classes: &[(u32, u32); 24], value: usize) -> usize {
    classes.iter().rposition(|&(first, _)| first as usize <= value).unwrap_or(0)
}

fn commands(text: &[u8]) -> Vec<Command> {
    let mut last_distance = 4;
    sequences(text, &EFFORT)
        .into_iter()
        .map(|sequence| {
            let insert = class_of(&INSERT_CLASSES, sequence.literals);
            let copy = class_of(&COPY_CLASSES, sequence.length);
            let is_copy = sequence.length > 0;
            let repeats = is_copy && sequence.distance == last_distance;
            if is_copy {
                last_distance = sequence.distance;
            }
            let cell = match (insert / 8, copy / 8) {
                (0, half @ (0 | 1)) if repeats => half * 64,
                (0, 0) => 128,
                (0, 1) => 192,
                (1, 0) => 256,
                (1, 1) => 320,
                (0, _) => 384,
                (2, 0) => 448,
                (1, _) => 512,
                (2, 1) => 576,
                _ => 640,
            };
            let distance = if !is_copy || cell < 128 {
                None
            } else if repeats {
                Some((0, 0, 0))
            } else {
                Some(distance_symbol(sequence.distance))
            };
            let extra = |(first, bits): (u32, u32), value: usize| (value as u32 - first, bits);
            Command {
                symbol: cell + (insert % 8) * 8 + copy % 8,
                insert_extra: extra(INSERT_CLASSES[insert], sequence.literals),
                // Trailing literals need a copy length too, which the decoder then ignores.
                copy_extra: if is_copy { extra(COPY_CLASSES[copy], sequence.length) } else { (0, 0) },
                literals: sequence.literals,
                length: sequence.length,
                distance,
            }
        })
        .collect()
}

fn distance_symbol(distance: usize) -> (usize, u32, u32) {
    let shifted = distance + 3;
    let bits = usize::BITS - 2 - shifted.leading_zeros();
    let half = shifted >> bits & 1;
    let symbol = 16 + 2 * (bits as usize - 1) + half;
    (symbol, (shifted - ((2 + half) << bits)) as u32, bits)
}

/// A prefix code that is ready to write. A code with one symbol takes no bits.
struct Code {
    lengths: Vec<u8>,
    codes: Vec<u32>,
}

impl Code {
    fn write(&self, out: &mut BitWriter, symbol: usize) {
        out.write(self.codes[symbol], self.lengths[symbol] as u32);
    }
}

/// Builds a code for these counts and sends it.
fn write_code(out: &mut BitWriter, counts: &[u32], alphabet_bits: u32) -> Code {
    let lengths = lengths(counts, 15);
    let mut used: Vec<usize> = (0..lengths.len()).filter(|&symbol| lengths[symbol] > 0).collect();
    if used.len() <= 1 {
        let symbol = used.first().copied().unwrap_or(0);
        out.write(1, 4);
        out.write(symbol as u32, alphabet_bits);
        return Code { codes: vec![0; counts.len()], lengths: vec![0; counts.len()] };
    }
    if used.len() <= 4 {
        used.sort_by(|&a, &b| lengths[a].cmp(&lengths[b]).then(a.cmp(&b)));
        out.write(1 | (used.len() as u32 - 1) << 2, 4);
        for &symbol in &used {
            out.write(symbol as u32, alphabet_bits);
        }
        if used.len() == 4 {
            out.write((lengths[used[0]] == 1) as u32, 1);
        }
    } else {
        write_lengths(out, &lengths);
    }
    Code { codes: reversed_codes(&lengths), lengths }
}

/// Sends the lengths of a code with more than four symbols, run-length coded under another code.
fn write_lengths(out: &mut BitWriter, lengths_of: &[u8]) {
    let end = lengths_of.iter().rposition(|&length| length > 0).map_or(0, |last| last + 1);
    let runs = run_lengths(&lengths_of[..end]);
    let mut counts = [0u32; 18];
    for &(symbol, _) in &runs {
        counts[symbol] += 1;
    }
    let mut header = lengths(&counts, 5);
    let is_lone = header.iter().filter(|&&length| length > 0).count() == 1;
    // The simple codes are marked by 1 here. This one skips no lengths.
    out.write(0, 2);
    let sent = if is_lone {
        HEADER_ORDER.len()
    } else {
        HEADER_ORDER.iter().rposition(|&symbol| header[symbol] > 0).map_or(0, |last| last + 1)
    };
    for &symbol in &HEADER_ORDER[..sent] {
        let (bits, count) = HEADER_CODE[header[symbol] as usize];
        out.write(bits, count);
    }
    let codes = reversed_codes(&header);
    if is_lone {
        header.fill(0);
    }
    for &(symbol, extra) in &runs {
        out.write(codes[symbol], header[symbol] as u32);
        match symbol {
            16 => out.write(extra, 2),
            17 => out.write(extra, 3),
            _ => {}
        }
    }
}

/// Symbol 16 repeats the last nonzero length and 17 repeats 0. Several in a row multiply up, as the
/// digits of a number do.
fn run_lengths(lengths: &[u8]) -> Vec<(usize, u32)> {
    let mut out = Vec::new();
    let mut last = 8;
    let mut at = 0;
    while at < lengths.len() {
        let value = lengths[at];
        let mut run = lengths[at..].iter().take_while(|&&length| length == value).count();
        at += run;
        if value != 0 && value != last {
            out.push((value as usize, 0));
            last = value;
            run -= 1;
        }
        let (repeat, bits) = if value == 0 { (17, 3) } else { (16, 2) };
        if run < 3 {
            for _ in 0..run {
                out.push((value as usize, 0));
            }
            continue;
        }
        let mut left = run - 3;
        let mut digits = Vec::new();
        loop {
            digits.push((repeat, (left & ((1 << bits) - 1)) as u32));
            left >>= bits;
            if left == 0 {
                break;
            }
            left -= 1;
        }
        digits.reverse();
        out.extend(digits);
    }
    out
}
