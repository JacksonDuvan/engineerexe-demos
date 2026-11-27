//! CPython's `random.Random`: MT19937 seeded with `init_by_array` from the
//! absolute value of an int seed, `getrandbits`, `_randbelow`, `randint`,
//! `random` and `uniform`.

pub struct PyRandom {
    mt: [u32; 624],
    index: usize,
}

impl PyRandom {
    fn init_genrand(s: u32) -> PyRandom {
        let mut mt = [0u32; 624];
        mt[0] = s;
        for i in 1..624 {
            mt[i] = 1812433253u32.wrapping_mul(mt[i - 1] ^ (mt[i - 1] >> 30)).wrapping_add(i as u32);
        }
        PyRandom { mt, index: 624 }
    }

    fn init_by_array(key: &[u32]) -> PyRandom {
        let mut r = PyRandom::init_genrand(19650218);
        let n = 624usize;
        let key_length = key.len();
        let mut i = 1usize;
        let mut j = 0usize;
        let mut k = if n > key_length { n } else { key_length };
        while k > 0 {
            r.mt[i] = (r.mt[i] ^ (r.mt[i - 1] ^ (r.mt[i - 1] >> 30)).wrapping_mul(1664525))
                .wrapping_add(key[j])
                .wrapping_add(j as u32);
            i += 1;
            j += 1;
            if i >= n {
                r.mt[0] = r.mt[n - 1];
                i = 1;
            }
            if j >= key_length {
                j = 0;
            }
            k -= 1;
        }
        k = n - 1;
        while k > 0 {
            r.mt[i] = (r.mt[i] ^ (r.mt[i - 1] ^ (r.mt[i - 1] >> 30)).wrapping_mul(1566083941)).wrapping_sub(i as u32);
            i += 1;
            if i >= n {
                r.mt[0] = r.mt[n - 1];
                i = 1;
            }
            k -= 1;
        }
        r.mt[0] = 0x80000000;
        r.index = 624;
        r
    }

    /// `random.Random(seed)` for an int seed given as decimal text (sign
    /// allowed; the absolute value is used).
    pub fn from_int_text(text: &str) -> PyRandom {
        let digits = text.trim_start_matches(['-', '+']);
        // decimal -> base 2^32 little-endian words
        let mut words: Vec<u32> = vec![0];
        for c in digits.bytes() {
            let mut carry = (c - b'0') as u64;
            for w in words.iter_mut() {
                let v = (*w as u64) * 10 + carry;
                *w = v as u32;
                carry = v >> 32;
            }
            if carry > 0 {
                words.push(carry as u32);
            }
        }
        while words.len() > 1 && *words.last().unwrap() == 0 {
            words.pop();
        }
        PyRandom::init_by_array(&words)
    }

    /// `random.Random()` seeded from the OS (32 bytes of urandom, as CPython
    /// does when no seed is given).
    pub fn from_os() -> PyRandom {
        let mut buf = [0u8; 2496];
        let _ = getrandom::getrandom(&mut buf);
        let key: Vec<u32> = buf.chunks(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        PyRandom::init_by_array(&key)
    }

    pub fn genrand_u32(&mut self) -> u32 {
        const N: usize = 624;
        const M: usize = 397;
        if self.index >= N {
            for kk in 0..N {
                let y = (self.mt[kk] & 0x80000000) | (self.mt[(kk + 1) % N] & 0x7fffffff);
                let mut v = self.mt[(kk + M) % N] ^ (y >> 1);
                if y & 1 != 0 {
                    v ^= 0x9908b0df;
                }
                self.mt[kk] = v;
            }
            self.index = 0;
        }
        let mut y = self.mt[self.index];
        self.index += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c5680;
        y ^= (y << 15) & 0xefc60000;
        y ^= y >> 18;
        y
    }

    /// getrandbits(k) for 0 < k <= 32.
    pub fn getrandbits(&mut self, k: u32) -> u32 {
        self.genrand_u32() >> (32 - k)
    }

    /// _randbelow_with_getrandbits(n), n > 0 and < 2^32.
    pub fn randbelow(&mut self, n: u32) -> u32 {
        let k = 32 - n.leading_zeros();
        let mut r = self.getrandbits(k);
        while r >= n {
            r = self.getrandbits(k);
        }
        r
    }

    pub fn randint(&mut self, a: u32, b: u32) -> u32 {
        a + self.randbelow(b - a + 1)
    }

    pub fn random(&mut self) -> f64 {
        let a = (self.genrand_u32() >> 5) as f64;
        let b = (self.genrand_u32() >> 6) as f64;
        (a * 67108864.0 + b) * (1.0 / 9007199254740992.0)
    }

    pub fn uniform(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.random()
    }
}
