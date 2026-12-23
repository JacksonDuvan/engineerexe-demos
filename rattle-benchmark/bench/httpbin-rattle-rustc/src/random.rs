//! Python's `random.Random`, a Mersenne Twister, and bytes from the operating system.

use crate::text::hex;

unsafe extern "C" {
    #[link_name = "getrandom"]
    fn libc_getrandom(buffer: *mut u8, size: usize, flags: u32) -> isize;
}

/// Stands in for Rattle's `std::os::linux::getrandom`, which Rust's library doesn't have.
fn getrandom(buffer: &mut [u8], flags: u32) -> isize {
    unsafe { libc_getrandom(buffer.as_mut_ptr(), buffer.len(), flags) }
}

const SIZE: usize = 624;
const MIDDLE: usize = 397;

pub struct Random {
    state: Vec<u32>,
    at: usize,
}

pub fn os_random(count: usize) -> Vec<u8> {
    let mut bytes = vec![0; count];
    let mut filled = 0;
    while filled < count {
        let got = getrandom(&mut bytes[filled..], 0);
        if got > 0 {
            filled += got as usize;
        }
    }
    bytes
}

impl Random {
    /// `random.Random(seed)`, for the magnitude of an integer in words of 32 bits, lowest first.
    pub fn from_seed(key: &[u32]) -> Random {
        let mut state = vec![0u32; SIZE];
        state[0] = 19650218;
        for at in 1..SIZE {
            let last = state[at - 1];
            state[at] = (last ^ last >> 30).wrapping_mul(1812433253).wrapping_add(at as u32);
        }
        let (mut at, mut place) = (1, 0);
        for _ in 0..SIZE.max(key.len()) {
            let last = state[at - 1];
            state[at] = (state[at] ^ (last ^ last >> 30).wrapping_mul(1664525))
                .wrapping_add(key[place])
                .wrapping_add(place as u32);
            place = (place + 1) % key.len();
            at += 1;
            if at == SIZE {
                state[0] = state[SIZE - 1];
                at = 1;
            }
        }
        for _ in 1..SIZE {
            let last = state[at - 1];
            state[at] =
                (state[at] ^ (last ^ last >> 30).wrapping_mul(1566083941)).wrapping_sub(at as u32);
            at += 1;
            if at == SIZE {
                state[0] = state[SIZE - 1];
                at = 1;
            }
        }
        state[0] = 0x80000000;
        Random { state, at: SIZE }
    }

    /// `random.Random()`.
    pub fn from_system() -> Random {
        let words: Vec<u32> = os_random(SIZE * 4)
            .chunks_exact(4)
            .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
            .collect();
        Random::from_seed(&words)
    }

    fn refill(&mut self) {
        for at in 0..SIZE {
            let mixed = self.state[at] & 0x80000000 | self.state[(at + 1) % SIZE] & 0x7fffffff;
            let odd = if mixed & 1 == 1 { 0x9908b0df } else { 0 };
            self.state[at] = self.state[(at + MIDDLE) % SIZE] ^ mixed >> 1 ^ odd;
        }
        self.at = 0;
    }

    fn next_word(&mut self) -> u32 {
        if self.at == SIZE {
            self.refill();
        }
        let mut word = self.state[self.at];
        self.at += 1;
        word ^= word >> 11;
        word ^= word << 7 & 0x9d2c5680;
        word ^= word << 15 & 0xefc60000;
        word ^ word >> 18
    }

    /// `randint(0, 255)`: nine bits, drawn again until they fit.
    pub fn byte(&mut self) -> u8 {
        loop {
            let bits = self.next_word() >> 23;
            if bits < 256 {
                return bits as u8;
            }
        }
    }

    /// `random()`, from 0 to just below 1.
    pub fn fraction(&mut self) -> f64 {
        let high = (self.next_word() >> 5) as f64;
        let low = (self.next_word() >> 6) as f64;
        (high * 67108864.0 + low) / 9007199254740992.0
    }
}

/// The 32 hexadecimal digits of a random (version 4) UUID.
pub fn uuid4_hex() -> String {
    let mut bytes = os_random(16);
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    hex(&bytes)
}

pub fn uuid4() -> String {
    let digits = uuid4_hex();
    [&digits[..8], &digits[8..12], &digits[12..16], &digits[16..20], &digits[20..]].join("-")
}
