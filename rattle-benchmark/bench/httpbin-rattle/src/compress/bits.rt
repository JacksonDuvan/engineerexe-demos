//! A writer of bits, lowest first, which all four formats use.

pub struct BitWriter {
    pub bytes: Vec<u8>,
    pending: u64,
    count: u32,
}

impl BitWriter {
    pub fn new(bytes: Vec<u8>) -> BitWriter {
        BitWriter { bytes, pending: 0, count: 0 }
    }

    /// Appends the low `count` bits of `value`, at most 32.
    pub fn write(&mut self, value: u32, count: u32) {
        self.pending |= (value as u64) << self.count;
        self.count += count;
        while self.count >= 8 {
            self.bytes.push(self.pending as u8);
            self.pending >>= 8;
            self.count -= 8;
        }
    }

    /// Fills up the last byte with zeros.
    pub fn finish(mut self) -> Vec<u8> {
        if self.count > 0 {
            self.bytes.push(self.pending as u8);
        }
        self.bytes
    }
}
