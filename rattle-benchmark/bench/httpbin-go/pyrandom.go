package main

import (
	"crypto/rand"
	"encoding/binary"
	"math/big"
)

// pyRandom reproduces CPython's random.Random (MT19937) so that /bytes and
// /stream-bytes give the same bytes as httpbin for a given ?seed.
type pyRandom struct {
	mt  [624]uint32
	mti int
}

func (r *pyRandom) initGenrand(s uint32) {
	r.mt[0] = s
	for i := 1; i < 624; i++ {
		r.mt[i] = 1812433253*(r.mt[i-1]^(r.mt[i-1]>>30)) + uint32(i)
	}
	r.mti = 624
}

func (r *pyRandom) initByArray(key []uint32) {
	r.initGenrand(19650218)
	i, j := 1, 0
	k := max(624, len(key))
	for ; k > 0; k-- {
		r.mt[i] = (r.mt[i] ^ ((r.mt[i-1] ^ (r.mt[i-1] >> 30)) * 1664525)) + key[j] + uint32(j)
		i++
		j++
		if i >= 624 {
			r.mt[0] = r.mt[623]
			i = 1
		}
		if j >= len(key) {
			j = 0
		}
	}
	for k = 623; k > 0; k-- {
		r.mt[i] = (r.mt[i] ^ ((r.mt[i-1] ^ (r.mt[i-1] >> 30)) * 1566083941)) - uint32(i)
		i++
		if i >= 624 {
			r.mt[0] = r.mt[623]
			i = 1
		}
	}
	r.mt[0] = 0x80000000
}

// newPyRandom seeds like random.Random(seed) for an int seed: the absolute
// value split into 32-bit words, least significant first.
func newPyRandom(seed *big.Int) *pyRandom {
	r := &pyRandom{}
	if seed == nil {
		var b [2496]byte
		rand.Read(b[:])
		key := make([]uint32, 624)
		for i := range key {
			key[i] = binary.LittleEndian.Uint32(b[i*4:])
		}
		r.initByArray(key)
		return r
	}
	n := new(big.Int).Abs(seed)
	var key []uint32
	mask := big.NewInt(0xFFFFFFFF)
	for n.Sign() > 0 {
		key = append(key, uint32(new(big.Int).And(n, mask).Uint64()))
		n.Rsh(n, 32)
	}
	if len(key) == 0 {
		key = []uint32{0}
	}
	r.initByArray(key)
	return r
}

func (r *pyRandom) genrandUint32() uint32 {
	const upperMask, lowerMask = 0x80000000, 0x7fffffff
	mag01 := [2]uint32{0, 0x9908b0df}
	if r.mti >= 624 {
		kk := 0
		for ; kk < 624-397; kk++ {
			y := (r.mt[kk] & upperMask) | (r.mt[kk+1] & lowerMask)
			r.mt[kk] = r.mt[kk+397] ^ (y >> 1) ^ mag01[y&1]
		}
		for ; kk < 623; kk++ {
			y := (r.mt[kk] & upperMask) | (r.mt[kk+1] & lowerMask)
			r.mt[kk] = r.mt[kk+(397-624)] ^ (y >> 1) ^ mag01[y&1]
		}
		y := (r.mt[623] & upperMask) | (r.mt[0] & lowerMask)
		r.mt[623] = r.mt[396] ^ (y >> 1) ^ mag01[y&1]
		r.mti = 0
	}
	y := r.mt[r.mti]
	r.mti++
	y ^= y >> 11
	y ^= (y << 7) & 0x9d2c5680
	y ^= (y << 15) & 0xefc60000
	y ^= y >> 18
	return y
}

// randByte is randint(0, 255): getrandbits(9) with rejection of 256..511.
func (r *pyRandom) randByte() byte {
	for {
		v := r.genrandUint32() >> (32 - 9)
		if v < 256 {
			return byte(v)
		}
	}
}
