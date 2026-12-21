//! Hash utilities - md5sum, sha1sum, sha256sum, sha512sum, sha3sum, cksum, crc32, etc.
//!
//! Compute and check cryptographic hashes.

use super::get_arg;
use crate::io;

// MD5 implementation
mod md5 {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];

    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];

    pub struct Md5 {
        state: [u32; 4],
        count: u64,
        buffer: [u8; 64],
        buflen: usize,
    }

    impl Md5 {
        pub fn new() -> Self {
            Md5 {
                state: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476],
                count: 0,
                buffer: [0; 64],
                buflen: 0,
            }
        }

        pub fn update(&mut self, data: &[u8]) {
            self.count += data.len() as u64;
            let mut offset = 0;

            if self.buflen > 0 {
                let space = 64 - self.buflen;
                let copy = core::cmp::min(space, data.len());
                self.buffer[self.buflen..self.buflen + copy].copy_from_slice(&data[..copy]);
                self.buflen += copy;
                offset = copy;

                if self.buflen == 64 {
                    self.transform(&self.buffer.clone());
                    self.buflen = 0;
                }
            }

            while offset + 64 <= data.len() {
                let mut block = [0u8; 64];
                block.copy_from_slice(&data[offset..offset + 64]);
                self.transform(&block);
                offset += 64;
            }

            if offset < data.len() {
                self.buflen = data.len() - offset;
                self.buffer[..self.buflen].copy_from_slice(&data[offset..]);
            }
        }

        pub fn finalize(&mut self) -> [u8; 16] {
            let bit_len = self.count * 8;
            let pad_len = if self.buflen < 56 {
                56 - self.buflen
            } else {
                120 - self.buflen
            };

            let mut padding = [0u8; 128];
            padding[0] = 0x80;
            self.update(&padding[..pad_len]);

            let mut len_bytes = [0u8; 8];
            for i in 0..8 {
                len_bytes[i] = (bit_len >> (i * 8)) as u8;
            }
            self.update(&len_bytes);

            let mut result = [0u8; 16];
            for (i, &s) in self.state.iter().enumerate() {
                result[i * 4] = s as u8;
                result[i * 4 + 1] = (s >> 8) as u8;
                result[i * 4 + 2] = (s >> 16) as u8;
                result[i * 4 + 3] = (s >> 24) as u8;
            }
            result
        }

        fn transform(&mut self, block: &[u8; 64]) {
            let mut m = [0u32; 16];
            for i in 0..16 {
                m[i] = u32::from_le_bytes([
                    block[i * 4],
                    block[i * 4 + 1],
                    block[i * 4 + 2],
                    block[i * 4 + 3],
                ]);
            }

            let [mut a, mut b, mut c, mut d] = self.state;

            for i in 0..64 {
                let (f, g) = match i {
                    0..=15 => ((b & c) | ((!b) & d), i),
                    16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                    32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                    _ => (c ^ (b | (!d)), (7 * i) % 16),
                };

                let temp = d;
                d = c;
                c = b;
                b = b.wrapping_add(
                    a.wrapping_add(f)
                        .wrapping_add(K[i])
                        .wrapping_add(m[g])
                        .rotate_left(S[i]),
                );
                a = temp;
            }

            self.state[0] = self.state[0].wrapping_add(a);
            self.state[1] = self.state[1].wrapping_add(b);
            self.state[2] = self.state[2].wrapping_add(c);
            self.state[3] = self.state[3].wrapping_add(d);
        }
    }
}

// SHA256 implementation
mod sha256 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    pub struct Sha256 {
        state: [u32; 8],
        count: u64,
        buffer: [u8; 64],
        buflen: usize,
    }

    impl Sha256 {
        pub fn new() -> Self {
            Sha256 {
                state: [
                    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c,
                    0x1f83d9ab, 0x5be0cd19,
                ],
                count: 0,
                buffer: [0; 64],
                buflen: 0,
            }
        }

        pub fn new224() -> Self {
            Sha256 {
                state: [
                    0xc1059ed8, 0x367cd507, 0x3070dd17, 0xf70e5939, 0xffc00b31, 0x68581511,
                    0x64f98fa7, 0xbefa4fa4,
                ],
                count: 0,
                buffer: [0; 64],
                buflen: 0,
            }
        }

        pub fn update(&mut self, data: &[u8]) {
            self.count += data.len() as u64;
            let mut offset = 0;

            if self.buflen > 0 {
                let space = 64 - self.buflen;
                let copy = core::cmp::min(space, data.len());
                self.buffer[self.buflen..self.buflen + copy].copy_from_slice(&data[..copy]);
                self.buflen += copy;
                offset = copy;

                if self.buflen == 64 {
                    self.transform(&self.buffer.clone());
                    self.buflen = 0;
                }
            }

            while offset + 64 <= data.len() {
                let mut block = [0u8; 64];
                block.copy_from_slice(&data[offset..offset + 64]);
                self.transform(&block);
                offset += 64;
            }

            if offset < data.len() {
                self.buflen = data.len() - offset;
                self.buffer[..self.buflen].copy_from_slice(&data[offset..]);
            }
        }

        pub fn finalize(&mut self) -> [u8; 32] {
            let bit_len = self.count * 8;
            let pad_len = if self.buflen < 56 {
                56 - self.buflen
            } else {
                120 - self.buflen
            };

            let mut padding = [0u8; 128];
            padding[0] = 0x80;
            self.update(&padding[..pad_len]);

            let mut len_bytes = [0u8; 8];
            for i in 0..8 {
                len_bytes[7 - i] = (bit_len >> (i * 8)) as u8;
            }
            self.update(&len_bytes);

            let mut result = [0u8; 32];
            for (i, &s) in self.state.iter().enumerate() {
                result[i * 4] = (s >> 24) as u8;
                result[i * 4 + 1] = (s >> 16) as u8;
                result[i * 4 + 2] = (s >> 8) as u8;
                result[i * 4 + 3] = s as u8;
            }
            result
        }

        fn transform(&mut self, block: &[u8; 64]) {
            let mut w = [0u32; 64];
            for i in 0..16 {
                w[i] = u32::from_be_bytes([
                    block[i * 4],
                    block[i * 4 + 1],
                    block[i * 4 + 2],
                    block[i * 4 + 3],
                ]);
            }
            for i in 16..64 {
                let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
                let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
                w[i] = w[i - 16]
                    .wrapping_add(s0)
                    .wrapping_add(w[i - 7])
                    .wrapping_add(s1);
            }

            let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;

            for i in 0..64 {
                let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
                let ch = (e & f) ^ ((!e) & g);
                let temp1 = h
                    .wrapping_add(s1)
                    .wrapping_add(ch)
                    .wrapping_add(K[i])
                    .wrapping_add(w[i]);
                let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
                let maj = (a & b) ^ (a & c) ^ (b & c);
                let temp2 = s0.wrapping_add(maj);

                h = g;
                g = f;
                f = e;
                e = d.wrapping_add(temp1);
                d = c;
                c = b;
                b = a;
                a = temp1.wrapping_add(temp2);
            }

            self.state[0] = self.state[0].wrapping_add(a);
            self.state[1] = self.state[1].wrapping_add(b);
            self.state[2] = self.state[2].wrapping_add(c);
            self.state[3] = self.state[3].wrapping_add(d);
            self.state[4] = self.state[4].wrapping_add(e);
            self.state[5] = self.state[5].wrapping_add(f);
            self.state[6] = self.state[6].wrapping_add(g);
            self.state[7] = self.state[7].wrapping_add(h);
        }
    }
}

// SHA-512 implementation (SHA-384 uses other initial values and a shorter output)
mod sha512 {
    const K: [u64; 80] = [
        0x428a2f98d728ae22,
        0x7137449123ef65cd,
        0xb5c0fbcfec4d3b2f,
        0xe9b5dba58189dbbc,
        0x3956c25bf348b538,
        0x59f111f1b605d019,
        0x923f82a4af194f9b,
        0xab1c5ed5da6d8118,
        0xd807aa98a3030242,
        0x12835b0145706fbe,
        0x243185be4ee4b28c,
        0x550c7dc3d5ffb4e2,
        0x72be5d74f27b896f,
        0x80deb1fe3b1696b1,
        0x9bdc06a725c71235,
        0xc19bf174cf692694,
        0xe49b69c19ef14ad2,
        0xefbe4786384f25e3,
        0x0fc19dc68b8cd5b5,
        0x240ca1cc77ac9c65,
        0x2de92c6f592b0275,
        0x4a7484aa6ea6e483,
        0x5cb0a9dcbd41fbd4,
        0x76f988da831153b5,
        0x983e5152ee66dfab,
        0xa831c66d2db43210,
        0xb00327c898fb213f,
        0xbf597fc7beef0ee4,
        0xc6e00bf33da88fc2,
        0xd5a79147930aa725,
        0x06ca6351e003826f,
        0x142929670a0e6e70,
        0x27b70a8546d22ffc,
        0x2e1b21385c26c926,
        0x4d2c6dfc5ac42aed,
        0x53380d139d95b3df,
        0x650a73548baf63de,
        0x766a0abb3c77b2a8,
        0x81c2c92e47edaee6,
        0x92722c851482353b,
        0xa2bfe8a14cf10364,
        0xa81a664bbc423001,
        0xc24b8b70d0f89791,
        0xc76c51a30654be30,
        0xd192e819d6ef5218,
        0xd69906245565a910,
        0xf40e35855771202a,
        0x106aa07032bbd1b8,
        0x19a4c116b8d2d0c8,
        0x1e376c085141ab53,
        0x2748774cdf8eeb99,
        0x34b0bcb5e19b48a8,
        0x391c0cb3c5c95a63,
        0x4ed8aa4ae3418acb,
        0x5b9cca4f7763e373,
        0x682e6ff3d6b2b8a3,
        0x748f82ee5defb2fc,
        0x78a5636f43172f60,
        0x84c87814a1f0ab72,
        0x8cc702081a6439ec,
        0x90befffa23631e28,
        0xa4506cebde82bde9,
        0xbef9a3f7b2c67915,
        0xc67178f2e372532b,
        0xca273eceea26619c,
        0xd186b8c721c0c207,
        0xeada7dd6cde0eb1e,
        0xf57d4f7fee6ed178,
        0x06f067aa72176fba,
        0x0a637dc5a2c898a6,
        0x113f9804bef90dae,
        0x1b710b35131c471b,
        0x28db77f523047d84,
        0x32caab7b40c72493,
        0x3c9ebe0a15c9bebc,
        0x431d67c49c100d4c,
        0x4cc5d4becb3e42b6,
        0x597f299cfc657e2a,
        0x5fcb6fab3ad6faec,
        0x6c44198c4a475817,
    ];

    pub struct Sha512 {
        state: [u64; 8],
        count: u64,
        buffer: [u8; 128],
        buflen: usize,
    }

    impl Sha512 {
        pub fn new(state: [u64; 8]) -> Self {
            Sha512 {
                state,
                count: 0,
                buffer: [0; 128],
                buflen: 0,
            }
        }

        pub fn update(&mut self, data: &[u8]) {
            self.count += data.len() as u64;
            for &b in data {
                self.buffer[self.buflen] = b;
                self.buflen += 1;
                if self.buflen == 128 {
                    self.transform();
                    self.buflen = 0;
                }
            }
        }

        pub fn finalize(&mut self) -> [u8; 64] {
            let bit_len = self.count * 8;
            self.update(&[0x80]);
            while self.buflen != 112 {
                self.update(&[0]);
            }
            self.update(&[0; 8]);
            self.update(&bit_len.to_be_bytes());

            let mut result = [0u8; 64];
            for (i, &s) in self.state.iter().enumerate() {
                result[i * 8..i * 8 + 8].copy_from_slice(&s.to_be_bytes());
            }
            result
        }

        fn transform(&mut self) {
            let mut w = [0u64; 80];
            for i in 0..16 {
                let mut b = [0u8; 8];
                b.copy_from_slice(&self.buffer[i * 8..i * 8 + 8]);
                w[i] = u64::from_be_bytes(b);
            }
            for i in 16..80 {
                let s0 = w[i - 15].rotate_right(1) ^ w[i - 15].rotate_right(8) ^ (w[i - 15] >> 7);
                let s1 = w[i - 2].rotate_right(19) ^ w[i - 2].rotate_right(61) ^ (w[i - 2] >> 6);
                w[i] = w[i - 16]
                    .wrapping_add(s0)
                    .wrapping_add(w[i - 7])
                    .wrapping_add(s1);
            }

            let mut v = self.state;
            for i in 0..80 {
                let [a, b, c, d, e, f, g, h] = v;
                let s1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
                let ch = (e & f) ^ ((!e) & g);
                let temp1 = h
                    .wrapping_add(s1)
                    .wrapping_add(ch)
                    .wrapping_add(K[i])
                    .wrapping_add(w[i]);
                let s0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
                let maj = (a & b) ^ (a & c) ^ (b & c);
                v = [
                    temp1.wrapping_add(s0.wrapping_add(maj)),
                    a,
                    b,
                    c,
                    d.wrapping_add(temp1),
                    e,
                    f,
                    g,
                ];
            }
            for (s, x) in self.state.iter_mut().zip(v) {
                *s = s.wrapping_add(x);
            }
        }
    }
}

// SHA-3 (Keccak-f[1600] sponge)
mod sha3 {
    const RC: [u64; 24] = [
        0x0000000000000001,
        0x0000000000008082,
        0x800000000000808a,
        0x8000000080008000,
        0x000000000000808b,
        0x0000000080000001,
        0x8000000080008081,
        0x8000000000008009,
        0x000000000000008a,
        0x0000000000000088,
        0x0000000080008009,
        0x000000008000000a,
        0x000000008000808b,
        0x800000000000008b,
        0x8000000000008089,
        0x8000000000008003,
        0x8000000000008002,
        0x8000000000000080,
        0x000000000000800a,
        0x800000008000000a,
        0x8000000080008081,
        0x8000000000008080,
        0x0000000080000001,
        0x8000000080008008,
    ];
    const ROTC: [u32; 24] = [
        1, 3, 6, 10, 15, 21, 28, 36, 45, 55, 2, 14, 27, 41, 56, 8, 25, 43, 62, 18, 39, 61, 20, 44,
    ];
    const PILN: [usize; 24] = [
        10, 7, 11, 17, 18, 3, 5, 16, 8, 21, 24, 4, 15, 23, 19, 13, 12, 2, 20, 14, 22, 9, 6, 1,
    ];

    pub struct Sha3 {
        st: [u64; 25],
        pos: usize,
        rate: usize,
    }

    impl Sha3 {
        /// `len` is the digest size in bytes (28, 32, 48 or 64).
        pub fn new(len: usize) -> Self {
            Sha3 {
                st: [0; 25],
                pos: 0,
                rate: 200 - 2 * len,
            }
        }

        fn xor(&mut self, b: u8) {
            self.st[self.pos / 8] ^= (b as u64) << (8 * (self.pos % 8));
        }

        pub fn update(&mut self, data: &[u8]) {
            for &b in data {
                self.xor(b);
                self.pos += 1;
                if self.pos == self.rate {
                    self.keccakf();
                    self.pos = 0;
                }
            }
        }

        pub fn finalize(&mut self) -> [u8; 64] {
            self.xor(0x06);
            self.pos = self.rate - 1;
            self.xor(0x80);
            self.keccakf();
            let mut result = [0u8; 64];
            for i in 0..8 {
                result[i * 8..i * 8 + 8].copy_from_slice(&self.st[i].to_le_bytes());
            }
            result
        }

        fn keccakf(&mut self) {
            let st = &mut self.st;
            for rc in RC {
                let mut bc = [0u64; 5];
                for i in 0..5 {
                    bc[i] = st[i] ^ st[i + 5] ^ st[i + 10] ^ st[i + 15] ^ st[i + 20];
                }
                for i in 0..5 {
                    let t = bc[(i + 4) % 5] ^ bc[(i + 1) % 5].rotate_left(1);
                    for j in (0..25).step_by(5) {
                        st[j + i] ^= t;
                    }
                }
                let mut t = st[1];
                for i in 0..24 {
                    let j = PILN[i];
                    let tmp = st[j];
                    st[j] = t.rotate_left(ROTC[i]);
                    t = tmp;
                }
                for j in (0..25).step_by(5) {
                    bc.copy_from_slice(&st[j..j + 5]);
                    for i in 0..5 {
                        st[j + i] ^= (!bc[(i + 1) % 5]) & bc[(i + 2) % 5];
                    }
                }
                st[0] ^= rc;
            }
        }
    }
}

// SHA1 implementation
mod sha1 {
    pub struct Sha1 {
        state: [u32; 5],
        count: u64,
        buffer: [u8; 64],
        buflen: usize,
    }

    impl Sha1 {
        pub fn new() -> Self {
            Sha1 {
                state: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0],
                count: 0,
                buffer: [0; 64],
                buflen: 0,
            }
        }

        pub fn update(&mut self, data: &[u8]) {
            self.count += data.len() as u64;
            let mut offset = 0;

            if self.buflen > 0 {
                let space = 64 - self.buflen;
                let copy = core::cmp::min(space, data.len());
                self.buffer[self.buflen..self.buflen + copy].copy_from_slice(&data[..copy]);
                self.buflen += copy;
                offset = copy;

                if self.buflen == 64 {
                    self.transform(&self.buffer.clone());
                    self.buflen = 0;
                }
            }

            while offset + 64 <= data.len() {
                let mut block = [0u8; 64];
                block.copy_from_slice(&data[offset..offset + 64]);
                self.transform(&block);
                offset += 64;
            }

            if offset < data.len() {
                self.buflen = data.len() - offset;
                self.buffer[..self.buflen].copy_from_slice(&data[offset..]);
            }
        }

        pub fn finalize(&mut self) -> [u8; 20] {
            let bit_len = self.count * 8;
            let pad_len = if self.buflen < 56 {
                56 - self.buflen
            } else {
                120 - self.buflen
            };

            let mut padding = [0u8; 128];
            padding[0] = 0x80;
            self.update(&padding[..pad_len]);

            let mut len_bytes = [0u8; 8];
            for i in 0..8 {
                len_bytes[7 - i] = (bit_len >> (i * 8)) as u8;
            }
            self.update(&len_bytes);

            let mut result = [0u8; 20];
            for (i, &s) in self.state.iter().enumerate() {
                result[i * 4] = (s >> 24) as u8;
                result[i * 4 + 1] = (s >> 16) as u8;
                result[i * 4 + 2] = (s >> 8) as u8;
                result[i * 4 + 3] = s as u8;
            }
            result
        }

        fn transform(&mut self, block: &[u8; 64]) {
            let mut w = [0u32; 80];
            for i in 0..16 {
                w[i] = u32::from_be_bytes([
                    block[i * 4],
                    block[i * 4 + 1],
                    block[i * 4 + 2],
                    block[i * 4 + 3],
                ]);
            }
            for i in 16..80 {
                w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
            }

            let [mut a, mut b, mut c, mut d, mut e] = self.state;

            for i in 0..80 {
                let (f, k) = match i {
                    0..=19 => ((b & c) | ((!b) & d), 0x5a827999u32),
                    20..=39 => (b ^ c ^ d, 0x6ed9eba1u32),
                    40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1bbcdcu32),
                    _ => (b ^ c ^ d, 0xca62c1d6u32),
                };

                let temp = a
                    .rotate_left(5)
                    .wrapping_add(f)
                    .wrapping_add(e)
                    .wrapping_add(k)
                    .wrapping_add(w[i]);
                e = d;
                d = c;
                c = b.rotate_left(30);
                b = a;
                a = temp;
            }

            self.state[0] = self.state[0].wrapping_add(a);
            self.state[1] = self.state[1].wrapping_add(b);
            self.state[2] = self.state[2].wrapping_add(c);
            self.state[3] = self.state[3].wrapping_add(d);
            self.state[4] = self.state[4].wrapping_add(e);
        }
    }
}

/// Digest algorithm of a *sum applet.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Md5,
    Sha1,
    Sha256,
    Sha512,
    Sha3,
}

/// Call `f` on each block read from `fd`.
fn feed(fd: i32, mut f: impl FnMut(&[u8])) {
    let mut buf = [0u8; 4096];
    loop {
        let n = io::read(fd, &mut buf);
        if n <= 0 {
            break;
        }
        f(&buf[..n as usize]);
    }
}

/// Hash `fd` and return the digest as `2 * len` lowercase hex digits in `out`.
fn digest_hex(kind: Kind, len: usize, fd: i32, out: &mut [u8; 128]) -> usize {
    let mut d = [0u8; 64];
    match kind {
        Kind::Md5 => {
            let mut h = md5::Md5::new();
            feed(fd, |b| h.update(b));
            d[..16].copy_from_slice(&h.finalize());
        }
        Kind::Sha1 => {
            let mut h = sha1::Sha1::new();
            feed(fd, |b| h.update(b));
            d[..20].copy_from_slice(&h.finalize());
        }
        Kind::Sha256 => {
            let mut h = if len == 28 {
                sha256::Sha256::new224()
            } else {
                sha256::Sha256::new()
            };
            feed(fd, |b| h.update(b));
            d[..32].copy_from_slice(&h.finalize());
        }
        Kind::Sha512 => {
            let mut h = sha512::Sha512::new(if len == 48 { SHA384_IV } else { SHA512_IV });
            feed(fd, |b| h.update(b));
            d = h.finalize();
        }
        Kind::Sha3 => {
            let mut h = sha3::Sha3::new(len);
            feed(fd, |b| h.update(b));
            d = h.finalize();
        }
    }
    hex(&d[..len], out)
}

const SHA512_IV: [u64; 8] = [
    0x6a09e667f3bcc908,
    0xbb67ae8584caa73b,
    0x3c6ef372fe94f82b,
    0xa54ff53a5f1d36f1,
    0x510e527fade682d1,
    0x9b05688c2b3e6c1f,
    0x1f83d9abfb41bd6b,
    0x5be0cd19137e2179,
];
const SHA384_IV: [u64; 8] = [
    0xcbbb9d5dc1059ed8,
    0x629a292a367cd507,
    0x9159015a3070dd17,
    0x152fecd8f70e5939,
    0x67332667ffc00b31,
    0x8eb44a8768581511,
    0xdb0c2e0d64f98fa7,
    0x47b5481dbefa4fa4,
];

/// Write `bytes` as lowercase hex into `out`; return the hex length.
fn hex(bytes: &[u8], out: &mut [u8]) -> usize {
    const HEX: &[u8] = b"0123456789abcdef";
    for (i, b) in bytes.iter().enumerate() {
        out[i * 2] = HEX[(b >> 4) as usize];
        out[i * 2 + 1] = HEX[(b & 0xf) as usize];
    }
    bytes.len() * 2
}

/// Open `path` for reading ("-" is stdin); on error print
/// "NAME: can't open 'PATH': REASON" and return -1.
fn open_input(name: &[u8], path: &[u8]) -> i32 {
    if path == b"-" {
        return 0;
    }
    let fd = io::open(path, libc::O_RDONLY, 0);
    if fd < 0 {
        let s = unsafe { libc::strerror(crate::sys::errno()) };
        io::write_all(2, name);
        io::write_str(2, b": can't open '");
        io::write_all(2, path);
        io::write_str(2, b"': ");
        if !s.is_null() {
            io::write_all(2, unsafe { io::cstr_to_slice(s as *const u8) });
        }
        io::write_str(2, b"\n");
    }
    fd
}

fn close_input(fd: i32) {
    if fd > 0 {
        io::close(fd);
    }
}

/// Check the "HASH  NAME" lines read from `fd`, like BusyBox `md5sum -c`.
/// Return true when all lines match.
fn check_list(name: &[u8], kind: Kind, len: usize, fd: i32, silent: bool, warn: bool) -> bool {
    let data = io::read_all(fd);
    let body = data.strip_suffix(b"\n").unwrap_or(&data);
    let (mut total, mut failed) = (0u64, 0u64);
    for line in body.split(|&c| c == b'\n').filter(|_| !body.is_empty()) {
        total += 1;
        let sep = line.windows(2).position(|w| w == b"  " || w == b" *");
        let Some(p) = sep else {
            if warn {
                io::write_all(2, name);
                io::write_str(2, b": invalid format\n");
            }
            failed += 1;
            continue;
        };
        let path = &line[p + 2..];
        let f = open_input(name, path);
        let mut h = [0u8; 128];
        let ok = f >= 0 && {
            let n = digest_hex(kind, len, f, &mut h);
            h[..n] == line[..p]
        };
        close_input(f);
        if !silent {
            io::write_all(1, path);
            io::write_str(1, if ok { b": OK\n" } else { b": FAILED\n" });
        }
        failed += !ok as u64;
    }
    if failed > 0 && !silent {
        io::write_all(2, name);
        io::write_str(2, b": WARNING: ");
        io::write_num(2, failed);
        io::write_str(2, b" of ");
        io::write_num(2, total);
        io::write_str(2, b" computed checksums did NOT match\n");
    }
    failed == 0
}

/// Shared main of the *sum applets: [-c[sw]] [-a BITS] [FILE]...
/// `len` is the digest size in bytes; sha3sum changes it with -a.
fn hash_main(argc: i32, argv: *const *const u8, name: &[u8], kind: Kind, mut len: usize) -> i32 {
    let (mut check, mut silent, mut warn) = (false, false, false);
    let arg_at = |i: i32| {
        if i < argc {
            unsafe { get_arg(argv, i) }
        } else {
            None
        }
    };
    let mut i = 1;
    while let Some(arg) = arg_at(i) {
        if arg.len() < 2 || arg[0] != b'-' {
            break;
        }
        i += 1;
        if arg == b"--" {
            break;
        }
        for (k, &c) in arg.iter().enumerate().skip(1) {
            match c {
                b'c' => check = true,
                b's' => silent = true,
                b'w' => warn = true,
                b'a' if kind == Kind::Sha3 => {
                    let v = if k + 1 < arg.len() {
                        &arg[k + 1..]
                    } else {
                        i += 1;
                        arg_at(i - 1).unwrap_or(b"")
                    };
                    len = match v {
                        b"224" => 28,
                        b"256" => 32,
                        b"384" => 48,
                        b"512" => 64,
                        _ => {
                            io::write_all(2, name);
                            io::write_str(2, b": bad -a ");
                            io::write_all(2, v);
                            io::write_str(2, b"\n");
                            return 2;
                        }
                    };
                    break;
                }
                _ => {
                    io::write_all(2, name);
                    io::write_str(2, b": invalid option -- '");
                    io::write_all(2, &[c]);
                    io::write_str(2, b"'\n");
                    return 2;
                }
            }
        }
    }

    let mut ret = 0;
    loop {
        let path = arg_at(i).unwrap_or(b"-");
        let fd = open_input(name, path);
        if fd < 0 {
            ret = 1;
        } else if check {
            if !check_list(name, kind, len, fd, silent, warn) {
                ret = 1;
            }
        } else {
            let mut h = [0u8; 128];
            let n = digest_hex(kind, len, fd, &mut h);
            io::write_all(1, &h[..n]);
            io::write_str(1, b"  ");
            io::write_all(1, path);
            io::write_str(1, b"\n");
        }
        close_input(fd);
        i += 1;
        if i >= argc {
            return ret;
        }
    }
}

/// md5sum - compute MD5 message digest
pub fn md5sum(argc: i32, argv: *const *const u8) -> i32 {
    hash_main(argc, argv, b"md5sum", Kind::Md5, 16)
}

/// sha1sum - compute SHA1 message digest
pub fn sha1sum(argc: i32, argv: *const *const u8) -> i32 {
    hash_main(argc, argv, b"sha1sum", Kind::Sha1, 20)
}

/// sha256sum - compute SHA256 message digest
pub fn sha256sum(argc: i32, argv: *const *const u8) -> i32 {
    hash_main(argc, argv, b"sha256sum", Kind::Sha256, 32)
}

/// sha224sum - compute SHA224 message digest
pub fn sha224sum(argc: i32, argv: *const *const u8) -> i32 {
    hash_main(argc, argv, b"sha224sum", Kind::Sha256, 28)
}

/// sha384sum - compute SHA384 message digest
pub fn sha384sum(argc: i32, argv: *const *const u8) -> i32 {
    hash_main(argc, argv, b"sha384sum", Kind::Sha512, 48)
}

/// sha512sum - compute SHA512 message digest
pub fn sha512sum(argc: i32, argv: *const *const u8) -> i32 {
    hash_main(argc, argv, b"sha512sum", Kind::Sha512, 64)
}

/// sha3sum - compute SHA3 message digest (SHA3-224 unless -a BITS)
pub fn sha3sum(argc: i32, argv: *const *const u8) -> i32 {
    hash_main(argc, argv, b"sha3sum", Kind::Sha3, 28)
}

/// Shared main of cksum (POSIX CRC: "CRC SIZE NAME") and crc32
/// (zlib CRC-32: "%08x NAME"). With no FILE, read stdin and print no name.
fn crc_main(argc: i32, argv: *const *const u8, name: &[u8], posix: bool) -> i32 {
    let arg_at = |i: i32| {
        if i < argc {
            unsafe { get_arg(argv, i) }
        } else {
            None
        }
    };
    let mut i = if arg_at(1) == Some(b"--") { 2 } else { 1 };
    let mut ret = 0;
    loop {
        let arg = arg_at(i);
        let fd = open_input(name, arg.unwrap_or(b"-"));
        if fd < 0 {
            ret = 1;
        } else {
            let mut crc = if posix { 0 } else { !0u32 };
            let mut size = 0u64;
            feed(fd, |b| {
                size += b.len() as u64;
                for &c in b {
                    crc = crc_byte(crc, c, posix);
                }
            });
            if posix {
                let mut n = size;
                while n > 0 {
                    crc = crc_byte(crc, n as u8, true);
                    n >>= 8;
                }
                io::write_num(1, !crc as u64);
                io::write_str(1, b" ");
                io::write_num(1, size);
            } else {
                let mut h = [0u8; 8];
                hex(&(!crc).to_be_bytes(), &mut h);
                io::write_all(1, &h);
            }
            if let Some(path) = arg {
                io::write_str(1, b" ");
                io::write_all(1, path);
            }
            io::write_str(1, b"\n");
        }
        close_input(fd);
        i += 1;
        if i >= argc {
            return ret;
        }
    }
}

/// Add byte `b` to `crc`: MSB first for POSIX cksum, else reflected (zlib).
fn crc_byte(mut crc: u32, b: u8, posix: bool) -> u32 {
    if posix {
        crc ^= (b as u32) << 24;
        for _ in 0..8 {
            crc = (crc << 1) ^ if crc >> 31 != 0 { 0x04c11db7 } else { 0 };
        }
    } else {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 != 0 { 0xedb88320 } else { 0 };
        }
    }
    crc
}

/// cksum - POSIX CRC checksum and byte count
pub fn cksum(argc: i32, argv: *const *const u8) -> i32 {
    crc_main(argc, argv, b"cksum", true)
}

/// crc32 - zlib CRC-32 checksum
pub fn crc32(argc: i32, argv: *const *const u8) -> i32 {
    crc_main(argc, argv, b"crc32", false)
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::io::Write;

    use std::process::{Command, Stdio};

    use crate::test_utils::test_helpers::get_armybox_path;

    #[test]
    fn test_md5sum_empty() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let mut child = Command::new(&armybox)
            .args(["md5sum"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();

        drop(child.stdin.take());
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        // MD5 of empty string is d41d8cd98f00b204e9800998ecf8427e
        assert!(stdout.starts_with("d41d8cd98f00b204e9800998ecf8427e"));
    }

    #[test]
    fn test_sha256sum_hello() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let mut child = Command::new(&armybox)
            .args(["sha256sum"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();

        child.stdin.as_mut().unwrap().write_all(b"hello\n").unwrap();
        drop(child.stdin.take());

        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        // SHA256 of "hello\n"
        assert!(
            stdout.starts_with("5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03")
        );
    }
}
