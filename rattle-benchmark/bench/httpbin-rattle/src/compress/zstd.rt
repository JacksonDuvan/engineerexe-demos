//! Zstandard (RFC 8878), with Huffman-coded literals and the format's predefined codes for sequences.

use super::bits::BitWriter;
use super::huffman::lengths;
use super::matches::{Effort, Sequence, sequences};

const BLOCK_LIMIT: usize = 1 << 17;

const EFFORT: Effort = Effort {
    shortest: 4,
    longest: BLOCK_LIMIT - 1,
    window: BLOCK_LIMIT,
    chain: 16,
    nice: 64,
    lazy: 16,
};

/// The first value and the number of extra bits of the classes of literal lengths from 16 on.
const LITERAL_CLASSES: [(u32, u32); 20] = [
    (16, 1), (18, 1), (20, 1), (22, 1), (24, 2), (28, 2), (32, 3), (40, 3), (48, 4), (64, 6), (128, 7),
    (256, 8), (512, 9), (1024, 10), (2048, 11), (4096, 12), (8192, 13), (16384, 14), (32768, 15),
    (65536, 16),
];

/// The same for match lengths, from class 32 on.
const MATCH_CLASSES: [(u32, u32); 21] = [
    (35, 1), (37, 1), (39, 1), (41, 1), (43, 2), (47, 2), (51, 3), (59, 3), (67, 4), (83, 4), (99, 5),
    (131, 7), (259, 8), (515, 9), (1027, 10), (2051, 11), (4099, 12), (8195, 13), (16387, 14),
    (32771, 15), (65539, 16),
];

/// How many of a table's states each class gets. A -1 is a class that is rarer than one state.
const LITERAL_SHARES: [i8; 36] = [
    4, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 1, 1, 1, 1, 1, -1, -1,
    -1, -1,
];
const MATCH_SHARES: [i8; 53] = [
    1, 4, 3, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1, -1, -1,
];
const OFFSET_SHARES: [i8; 29] =
    [1, 1, 1, 1, 1, 1, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1];

pub fn zstd(text: &[u8]) -> Vec<u8> {
    let mut out = vec![0x28, 0xb5, 0x2f, 0xfd];
    // A single segment, whose size takes as few bytes as it can.
    match text.len() {
        size @ 0..=255 => out.extend_from_slice(&[0x20, size as u8]),
        size @ 256..=65791 => {
            out.push(0x60);
            out.extend_from_slice(&(size as u16 - 256).to_le_bytes());
        }
        size => {
            out.push(0xa0);
            out.extend_from_slice(&(size as u32).to_le_bytes());
        }
    }
    if text.is_empty() {
        out.extend_from_slice(&[1, 0, 0]);
        return out;
    }
    let mut repeated = 1;
    let count = text.len().div_ceil(BLOCK_LIMIT);
    for (at, block) in text.chunks(BLOCK_LIMIT).enumerate() {
        let is_last = (at + 1 == count) as usize;
        let mut last_offset = repeated;
        let packed = compress_block(block, &mut last_offset);
        let (kind, content) = if packed.len() < block.len() {
            repeated = last_offset;
            (2, packed.as_slice())
        } else {
            (0, block)
        };
        let header = is_last | kind << 1 | content.len() << 3;
        out.extend_from_slice(&(header as u32).to_le_bytes()[..3]);
        out.extend_from_slice(content);
    }
    out
}

fn compress_block(block: &[u8], repeated: &mut usize) -> Vec<u8> {
    let mut found = sequences(block, &EFFORT);
    let mut literals = Vec::with_capacity(block.len());
    let mut at = 0;
    for sequence in &found {
        literals.extend_from_slice(&block[at..at + sequence.literals]);
        at += sequence.literals + sequence.length;
    }
    // Literals after the last match aren't a sequence here.
    if found.last().map_or(false, |last| last.length == 0) {
        found.pop();
    }
    let mut out = Vec::new();
    write_literals(&mut out, &literals);
    write_sequences(&mut out, &found, repeated);
    out
}

/// Zstandard's codes start with the longest ones, so they aren't those of `reversed_codes`.
struct LiteralCode {
    longest: u8,
    codes: [(u32, u32); 128],
    lengths: Vec<u8>,
}

impl LiteralCode {
    /// `None` if the text isn't ASCII, whose codes the short form of the header can't give, or if it
    /// repeats one byte.
    fn new(literals: &[u8]) -> Option<LiteralCode> {
        if !literals.is_ascii() {
            return None;
        }
        let mut counts = [0u32; 128];
        for &byte in literals {
            counts[byte as usize] += 1;
        }
        let lengths = lengths(&counts, 11);
        if lengths.iter().filter(|&&length| length > 0).count() < 2 {
            return None;
        }
        let longest = lengths.iter().copied().max().unwrap_or(1);
        let mut codes = [(0, 0); 128];
        let mut start = 0u32;
        for length in (1..=longest).rev() {
            for (code, _) in codes.iter_mut().zip(&lengths).filter(|(_, own)| **own == length) {
                *code = (start >> (longest - length), length as u32);
                start += 1 << (longest - length);
            }
        }
        Some(LiteralCode { longest, codes, lengths })
    }

    /// The weights of all symbols but the last, which the others imply, in four bits each.
    fn header(&self) -> Vec<u8> {
        let last = self.lengths.iter().rposition(|&length| length > 0).unwrap_or(0);
        let weights: Vec<u8> = self.lengths[..last]
            .iter()
            .map(|&length| if length == 0 { 0 } else { self.longest + 1 - length })
            .collect();
        let mut out = vec![127 + last as u8];
        for pair in weights.chunks(2) {
            out.push(pair[0] << 4 | pair.get(1).copied().unwrap_or(0));
        }
        out
    }

    /// The stream is read from its end, so the last byte goes first.
    fn encode(&self, literals: &[u8]) -> Vec<u8> {
        let mut out = BitWriter::new(Vec::with_capacity(literals.len()));
        for &byte in literals.iter().rev() {
            let (code, length) = self.codes[byte as usize];
            out.write(code, length);
        }
        out.write(1, 1);
        out.finish()
    }
}

fn write_literals(out: &mut Vec<u8>, literals: &[u8]) {
    let size = literals.len();
    if let Some(code) = LiteralCode::new(literals) {
        let mut packed = code.header();
        let is_short = size < 1024;
        if is_short {
            packed.extend(code.encode(literals));
        } else {
            let streams: Vec<Vec<u8>> =
                literals.chunks(size.div_ceil(4)).map(|part| code.encode(part)).collect();
            for stream in &streams[..3] {
                packed.extend_from_slice(&(stream.len() as u16).to_le_bytes());
            }
            for stream in &streams {
                packed.extend_from_slice(stream);
            }
        }
        if packed.len() < size {
            let (format, bits, bytes) = match size {
                _ if is_short => (0, 10, 3),
                0..=16383 => (2, 14, 4),
                _ => (3, 18, 5),
            };
            let header =
                2 | format << 2 | (size as u64) << 4 | (packed.len() as u64) << (4 + bits);
            out.extend_from_slice(&header.to_le_bytes()[..bytes]);
            out.extend_from_slice(&packed);
            return;
        }
    }
    match size {
        0..=31 => out.push((size << 3) as u8),
        32..=4095 => out.extend_from_slice(&((size << 4 | 4) as u16).to_le_bytes()),
        _ => out.extend_from_slice(&((size << 4 | 12) as u32).to_le_bytes()[..3]),
    }
    out.extend_from_slice(literals);
}

/// One state of a decoder: what it stands for, and how the next state is read.
#[derive(Clone, Copy, Default)]
struct State {
    class: usize,
    bits: u32,
    base: usize,
}

/// The table that a decoder builds from the shares of its classes.
fn decoder_states(shares: &[i8], log: u32) -> Vec<State> {
    let size = 1usize << log;
    let mut states = vec![State::default(); size];
    let mut high = size;
    for (class, &share) in shares.iter().enumerate() {
        if share == -1 {
            high -= 1;
            states[high].class = class;
        }
    }
    let step = (size >> 1) + (size >> 3) + 3;
    let mut at = 0;
    for (class, &share) in shares.iter().enumerate() {
        for _ in 0..share.max(0) {
            states[at].class = class;
            at = (at + step) % size;
            while at >= high {
                at = (at + step) % size;
            }
        }
    }
    let mut next: Vec<usize> = shares.iter().map(|share| share.unsigned_abs() as usize).collect();
    for state in states.iter_mut() {
        let value = next[state.class];
        next[state.class] += 1;
        state.bits = log - value.ilog2();
        state.base = (value << state.bits) - size;
    }
    states
}

/// An encoder for one kind of class. It runs backwards, so it knows the state that comes next.
struct StateCoder {
    states: Vec<State>,
    log: u32,
    current: usize,
}

impl StateCoder {
    fn new(shares: &[i8], log: u32) -> StateCoder {
        StateCoder { states: decoder_states(shares, log), log, current: 0 }
    }

    fn start(&mut self, class: usize) {
        self.current = self.states.iter().position(|state| state.class == class).unwrap_or(0);
    }

    /// Goes to the state for `class` that can lead to the current one, and writes how.
    fn step(&mut self, class: usize, out: &mut BitWriter) {
        let target = self.current;
        let leads = |state: &State| {
            state.class == class && state.base <= target && target < state.base + (1 << state.bits)
        };
        if let Some(at) = self.states.iter().position(leads) {
            let state = self.states[at];
            out.write((target - state.base) as u32, state.bits);
            self.current = at;
        }
    }

    fn finish(&self, out: &mut BitWriter) {
        out.write(self.current as u32, self.log);
    }
}

/// A class with its extra bits.
type Classed = (usize, u32, u32);

fn classed(value: usize, direct: usize, first: usize, classes: &[(u32, u32)]) -> Classed {
    if value < first + direct {
        return (value - first, 0, 0);
    }
    let at = classes.iter().rposition(|&(start, _)| start as usize <= value).unwrap_or(0);
    (direct + at, value as u32 - classes[at].0, classes[at].1)
}

fn write_sequences(out: &mut Vec<u8>, found: &[Sequence], repeated: &mut usize) {
    match found.len() {
        count @ 0..=127 => out.push(count as u8),
        count @ 128..=32511 => out.extend_from_slice(&[(count >> 8) as u8 + 128, count as u8]),
        count => {
            out.push(255);
            out.extend_from_slice(&((count - 32512) as u16).to_le_bytes());
        }
    }
    if found.is_empty() {
        return;
    }
    // All three codes are the predefined ones.
    out.push(0);
    let classes: Vec<[Classed; 3]> = found
        .iter()
        .map(|sequence| {
            // An offset of 1 stands for the last one, but only after some literals.
            let value = if sequence.distance == *repeated && sequence.literals > 0 {
                1
            } else {
                sequence.distance + 3
            };
            *repeated = sequence.distance;
            let bits = value.ilog2();
            [
                classed(sequence.literals, 16, 0, &LITERAL_CLASSES),
                classed(sequence.length, 32, 3, &MATCH_CLASSES),
                (bits as usize, (value - (1 << bits)) as u32, bits),
            ]
        })
        .collect();

    let mut literals = StateCoder::new(&LITERAL_SHARES, 6);
    let mut matches = StateCoder::new(&MATCH_SHARES, 6);
    let mut offsets = StateCoder::new(&OFFSET_SHARES, 5);
    let mut bits = BitWriter::new(std::mem::take(out));
    for (at, [literal, length, offset]) in classes.iter().rev().enumerate() {
        if at == 0 {
            literals.start(literal.0);
            matches.start(length.0);
            offsets.start(offset.0);
        } else {
            offsets.step(offset.0, &mut bits);
            matches.step(length.0, &mut bits);
            literals.step(literal.0, &mut bits);
        }
        bits.write(literal.1, literal.2);
        bits.write(length.1, length.2);
        bits.write(offset.1, offset.2);
    }
    matches.finish(&mut bits);
    offsets.finish(&mut bits);
    literals.finish(&mut bits);
    bits.write(1, 1);
    *out = bits.finish();
}
