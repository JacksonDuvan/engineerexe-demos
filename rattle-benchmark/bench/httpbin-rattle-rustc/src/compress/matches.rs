//! LZ77: finds repeated text with hash chains and lazy matching, as zlib does.

/// Some literals, and then a copy of `length` bytes from `distance` bytes back. The last sequence of
/// a text has a length of 0.
pub struct Sequence {
    pub literals: usize,
    pub length: usize,
    pub distance: usize,
}

pub struct Effort {
    pub shortest: usize,
    pub longest: usize,
    pub window: usize,
    /// How many earlier places are tried.
    pub chain: usize,
    /// A match of this length is taken without looking further.
    pub nice: usize,
    /// A match shorter than this is dropped for a longer one at the next byte.
    pub lazy: usize,
}

const HASH_BITS: u32 = 15;
const NONE: u32 = u32::MAX;

struct Finder<'a> {
    text: &'a [u8],
    effort: &'a Effort,
    heads: Vec<u32>,
    links: Vec<u32>,
}

impl<'a> Finder<'a> {
    fn hash(&self, at: usize) -> usize {
        let text = self.text;
        let mut word = text[at] as u32 | (text[at + 1] as u32) << 8 | (text[at + 2] as u32) << 16;
        if self.effort.shortest > 3 {
            word |= (text[at + 3] as u32) << 24;
        }
        (word.wrapping_mul(0x9e3779b1) >> (32 - HASH_BITS)) as usize
    }

    fn insert(&mut self, at: usize) {
        if at + self.effort.shortest <= self.text.len() {
            let hash = self.hash(at);
            self.links[at] = self.heads[hash];
            self.heads[hash] = at as u32;
        }
    }

    /// The longest match at `at` that is longer than `best`, as its length and distance.
    fn find(&self, at: usize, mut best: usize) -> Option<(usize, usize)> {
        let text = self.text;
        if at + self.effort.shortest > text.len() {
            return None;
        }
        let limit = self.effort.longest.min(text.len() - at);
        best = best.max(self.effort.shortest - 1);
        let mut found = None;
        let mut candidate = self.heads[self.hash(at)];
        for _ in 0..self.effort.chain {
            if candidate == NONE || at - candidate as usize > self.effort.window || best >= limit {
                break;
            }
            let from = candidate as usize;
            if text[from + best] == text[at + best] {
                let length =
                    text[from..].iter().zip(&text[at..at + limit]).take_while(|(a, b)| a == b).count();
                if length > best {
                    best = length;
                    found = Some((length, at - from));
                    if length >= self.effort.nice {
                        break;
                    }
                }
            }
            candidate = self.links[from];
        }
        found
    }
}

pub fn sequences(text: &[u8], effort: &Effort) -> Vec<Sequence> {
    let mut finder = Finder {
        text,
        effort,
        heads: vec![NONE; 1 << HASH_BITS],
        links: vec![NONE; text.len()],
    };
    let mut out = Vec::new();
    let mut literals_start = 0;
    let mut at = 0;
    while at < text.len() {
        let Some((mut length, mut distance)) = finder.find(at, 0) else {
            finder.insert(at);
            at += 1;
            continue;
        };
        finder.insert(at);
        while length < effort.lazy {
            let Some((longer, other)) = finder.find(at + 1, length) else { break };
            at += 1;
            finder.insert(at);
            (length, distance) = (longer, other);
        }
        out.push(Sequence { literals: at - literals_start, length, distance });
        for inside in at + 1..at + length {
            finder.insert(inside);
        }
        at += length;
        literals_start = at;
    }
    if literals_start < text.len() {
        out.push(Sequence { literals: text.len() - literals_start, length: 0, distance: 0 });
    }
    out
}
