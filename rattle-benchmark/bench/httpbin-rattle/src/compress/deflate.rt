//! Deflate (RFC 1951) in its gzip and zlib wrappings.

use super::bits::BitWriter;
use super::huffman::{lengths, reversed_codes};
use super::matches::{Effort, Sequence, sequences};
use crate::hash::{adler32, crc32};
use std::time::{SystemTime, UNIX_EPOCH};

/// zlib's settings for level 4, which `/gzip` asks for.
const LEVEL_4: Effort =
    Effort { shortest: 3, longest: 258, window: 32768, chain: 16, nice: 16, lazy: 4 };
/// Its settings for level 6, the default.
const LEVEL_6: Effort =
    Effort { shortest: 3, longest: 258, window: 32768, chain: 128, nice: 128, lazy: 16 };

/// The order in which a block's header gives the lengths of the codes for code lengths.
const HEADER_ORDER: [usize; 19] =
    [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

const END_OF_BLOCK: usize = 256;

pub fn gzip(text: &[u8]) -> Vec<u8> {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs());
    let mut out = vec![0x1f, 0x8b, 8, 0];
    out.extend_from_slice(&(seconds as u32).to_le_bytes());
    out.extend_from_slice(&[0, 255]);
    let mut out = deflate(text, &LEVEL_4, out);
    out.extend_from_slice(&crc32(text).to_le_bytes());
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out
}

pub fn zlib(text: &[u8]) -> Vec<u8> {
    let mut out = deflate(text, &LEVEL_6, vec![0x78, 0x9c]);
    out.extend_from_slice(&adler32(text).to_be_bytes());
    out
}

/// A symbol with the extra bits that follow it.
#[derive(Clone, Copy)]
struct Coded {
    symbol: usize,
    extra: u32,
    extra_bits: u32,
}

/// Codes `value`, counted from 0, in classes that double every `1 << shift` symbols.
fn classed(value: usize, shift: u32) -> Coded {
    if value < 2 << shift {
        return Coded { symbol: value, extra: 0, extra_bits: 0 };
    }
    let extra_bits = usize::BITS - 1 - value.leading_zeros() - shift;
    let symbol = (extra_bits as usize) * (1 << shift) + (value >> extra_bits);
    Coded { symbol, extra: (value & ((1 << extra_bits) - 1)) as u32, extra_bits }
}

fn length_code(length: usize) -> Coded {
    if length == 258 {
        return Coded { symbol: 285, extra: 0, extra_bits: 0 };
    }
    let coded = classed(length - 3, 2);
    Coded { symbol: 257 + coded.symbol, ..coded }
}

fn distance_code(distance: usize) -> Coded {
    classed(distance - 1, 1)
}

fn deflate(text: &[u8], effort: &Effort, header: Vec<u8>) -> Vec<u8> {
    let found = sequences(text, effort);
    let mut literal_counts = [0u32; 286];
    let mut distance_counts = [0u32; 30];
    let mut at = 0;
    for sequence in &found {
        for &byte in &text[at..at + sequence.literals] {
            literal_counts[byte as usize] += 1;
        }
        at += sequence.literals + sequence.length;
        if sequence.length > 0 {
            literal_counts[length_code(sequence.length).symbol] += 1;
            distance_counts[distance_code(sequence.distance).symbol] += 1;
        }
    }
    literal_counts[END_OF_BLOCK] = 1;

    let literal_lengths = lengths(&literal_counts, 15);
    let distance_lengths = lengths(&distance_counts, 15);
    let table = Table::new(&literal_lengths, &distance_lengths);

    let mut fixed_literals = [8u8; 288];
    fixed_literals[144..256].fill(9);
    fixed_literals[256..280].fill(7);
    let fixed_distances = [5u8; 30];

    let dynamic_size =
        table.size() + size(&literal_counts, &literal_lengths) + size(&distance_counts, &distance_lengths);
    let fixed_size =
        size(&literal_counts, &fixed_literals) + size(&distance_counts, &fixed_distances);

    let mut out = BitWriter::new(header);
    out.write(1, 1);
    if fixed_size <= dynamic_size {
        out.write(1, 2);
        write_body(&mut out, text, &found, &fixed_literals, &fixed_distances);
    } else {
        out.write(2, 2);
        table.write(&mut out);
        write_body(&mut out, text, &found, &literal_lengths, &distance_lengths);
    }
    out.finish()
}

/// The bits that the symbols take, without their extra bits.
fn size(counts: &[u32], lengths: &[u8]) -> usize {
    counts.iter().zip(lengths).map(|(&count, &length)| count as usize * length as usize).sum()
}

fn write_body(
    out: &mut BitWriter,
    text: &[u8],
    found: &[Sequence],
    literal_lengths: &[u8],
    distance_lengths: &[u8],
) {
    let literal_codes = reversed_codes(literal_lengths);
    let distance_codes = reversed_codes(distance_lengths);
    let mut at = 0;
    for sequence in found {
        for &byte in &text[at..at + sequence.literals] {
            out.write(literal_codes[byte as usize], literal_lengths[byte as usize] as u32);
        }
        at += sequence.literals + sequence.length;
        if sequence.length > 0 {
            let coded = length_code(sequence.length);
            out.write(literal_codes[coded.symbol], literal_lengths[coded.symbol] as u32);
            out.write(coded.extra, coded.extra_bits);
            let coded = distance_code(sequence.distance);
            out.write(distance_codes[coded.symbol], distance_lengths[coded.symbol] as u32);
            out.write(coded.extra, coded.extra_bits);
        }
    }
    out.write(literal_codes[END_OF_BLOCK], literal_lengths[END_OF_BLOCK] as u32);
}

/// A dynamic block's two codes, as run-length coded lengths under a third code.
struct Table {
    literals: usize,
    distances: usize,
    runs: Vec<Coded>,
    lengths: Vec<u8>,
    /// How many of `lengths` are sent.
    sent: usize,
}

impl Table {
    fn new(literal_lengths: &[u8], distance_lengths: &[u8]) -> Table {
        let used = |lengths: &[u8], least: usize| {
            lengths.iter().rposition(|&length| length > 0).map_or(least, |last| least.max(last + 1))
        };
        let literals = used(literal_lengths, 257);
        let distances = used(distance_lengths, 1);
        let mut all = literal_lengths[..literals].to_vec();
        all.extend_from_slice(&distance_lengths[..distances]);
        let runs = run_lengths(&all);
        let mut counts = [0u32; 19];
        for run in &runs {
            counts[run.symbol] += 1;
        }
        let lengths = lengths(&counts, 7);
        let last = HEADER_ORDER.iter().rposition(|&symbol| lengths[symbol] > 0).unwrap_or(0);
        Table { literals, distances, runs, lengths, sent: 4.max(last + 1) }
    }

    fn size(&self) -> usize {
        let runs: usize = self
            .runs
            .iter()
            .map(|run| self.lengths[run.symbol] as usize + run.extra_bits as usize)
            .sum();
        14 + 3 * self.sent + runs
    }

    fn write(&self, out: &mut BitWriter) {
        out.write(self.literals as u32 - 257, 5);
        out.write(self.distances as u32 - 1, 5);
        out.write(self.sent as u32 - 4, 4);
        for &symbol in &HEADER_ORDER[..self.sent] {
            out.write(self.lengths[symbol] as u32, 3);
        }
        let codes = reversed_codes(&self.lengths);
        for run in &self.runs {
            out.write(codes[run.symbol], self.lengths[run.symbol] as u32);
            out.write(run.extra, run.extra_bits);
        }
    }
}

fn run_lengths(lengths: &[u8]) -> Vec<Coded> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < lengths.len() {
        let value = lengths[at];
        let mut run = lengths[at..].iter().take_while(|&&length| length == value).count();
        at += run;
        if value == 0 {
            while run >= 3 {
                let taken = run.min(138);
                out.push(if taken < 11 {
                    Coded { symbol: 17, extra: taken as u32 - 3, extra_bits: 3 }
                } else {
                    Coded { symbol: 18, extra: taken as u32 - 11, extra_bits: 7 }
                });
                run -= taken;
            }
        } else {
            out.push(Coded { symbol: value as usize, extra: 0, extra_bits: 0 });
            run -= 1;
            while run >= 3 {
                let taken = run.min(6);
                out.push(Coded { symbol: 16, extra: taken as u32 - 3, extra_bits: 2 });
                run -= taken;
            }
        }
        for _ in 0..run {
            out.push(Coded { symbol: value as usize, extra: 0, extra_bits: 0 });
        }
    }
    out
}
