// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fdrm/fx_crypt_sha.cpp, fx_crypt_sha.h

//! SHA-1, SHA-256, SHA-384 and SHA-512.

use std::fmt;

/// `SHA_Core_Init`
const SHA1_INITIAL_STATE: [u32; 5] = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0];

/// `SHATransform`
fn sha_transform(digest: &mut [u32; 5], block: &[u32; 16]) {
    let mut w = [0u32; 80];
    w[..16].copy_from_slice(block);
    for t in 16..80 {
        let tmp = w[t - 3] ^ w[t - 8] ^ w[t - 14] ^ w[t - 16];
        w[t] = tmp.rotate_left(1);
    }
    let mut a = digest[0];
    let mut b = digest[1];
    let mut c = digest[2];
    let mut d = digest[3];
    let mut e = digest[4];
    for &word in &w[0..20] {
        let tmp = a
            .rotate_left(5)
            .wrapping_add((b & c) | (d & !b))
            .wrapping_add(e)
            .wrapping_add(word)
            .wrapping_add(0x5a827999);
        e = d;
        d = c;
        c = b.rotate_left(30);
        b = a;
        a = tmp;
    }
    for &word in &w[20..40] {
        let tmp = a
            .rotate_left(5)
            .wrapping_add(b ^ c ^ d)
            .wrapping_add(e)
            .wrapping_add(word)
            .wrapping_add(0x6ed9eba1);
        e = d;
        d = c;
        c = b.rotate_left(30);
        b = a;
        a = tmp;
    }
    for &word in &w[40..60] {
        let tmp = a
            .rotate_left(5)
            .wrapping_add((b & c) | (b & d) | (c & d))
            .wrapping_add(e)
            .wrapping_add(word)
            .wrapping_add(0x8f1bbcdc);
        e = d;
        d = c;
        c = b.rotate_left(30);
        b = a;
        a = tmp;
    }
    for &word in &w[60..80] {
        let tmp = a
            .rotate_left(5)
            .wrapping_add(b ^ c ^ d)
            .wrapping_add(e)
            .wrapping_add(word)
            .wrapping_add(0xca62c1d6);
        e = d;
        d = c;
        c = b.rotate_left(30);
        b = a;
        a = tmp;
    }
    digest[0] = digest[0].wrapping_add(a);
    digest[1] = digest[1].wrapping_add(b);
    digest[2] = digest[2].wrapping_add(c);
    digest[3] = digest[3].wrapping_add(d);
    digest[4] = digest[4].wrapping_add(e);
}

/// `CryptSha1Context`: a SHA-1 digest in progress.
#[derive(Clone)]
pub struct Sha1Context {
    total_bytes: u64,
    /// Constrained to [0, 64).
    blkused: usize,
    h: [u32; 5],
    block: [u8; 64],
}

impl Sha1Context {
    /// `CryptSha1Start`
    pub fn new() -> Self {
        Self {
            total_bytes: 0,
            blkused: 0,
            h: SHA1_INITIAL_STATE,
            block: [0; 64],
        }
    }

    /// `CryptSha1Update`
    pub fn update(&mut self, mut data: &[u8]) {
        self.total_bytes = self.total_bytes.wrapping_add(data.len() as u64);
        if self.blkused != 0 && data.len() < 64 - self.blkused {
            self.block[self.blkused..self.blkused + data.len()].copy_from_slice(data);
            self.blkused += data.len();
            return;
        }
        let mut wordblock = [0u32; 16];
        while data.len() >= 64 - self.blkused {
            let (head, rest) = data.split_at(64 - self.blkused);
            self.block[self.blkused..].copy_from_slice(head);
            data = rest;
            for (word, bytes) in wordblock.iter_mut().zip(self.block.as_chunks::<4>().0) {
                *word = u32::from_be_bytes(*bytes);
            }
            sha_transform(&mut self.h, &wordblock);
            self.blkused = 0;
        }
        self.block[..data.len()].copy_from_slice(data);
        self.blkused = data.len();
    }

    /// `CryptSha1Finish`: pads the message and returns the digest. The C++
    /// leaves a used-up context behind; here the context is consumed (clone
    /// it first to go on hashing).
    pub fn finish(mut self) -> [u8; 20] {
        // Prior to padding.
        let total_bits = self.total_bytes.wrapping_mul(8);
        let pad = if self.blkused >= 56 {
            56 + 64 - self.blkused
        } else {
            56 - self.blkused
        };
        let mut data = [0u8; 64];
        data[0] = 0x80;
        self.update(&data[..pad]);
        self.update(&total_bits.to_be_bytes());

        let mut digest = [0u8; 20];
        for (bytes, word) in digest.as_chunks_mut::<4>().0.iter_mut().zip(self.h) {
            *bytes = word.to_be_bytes();
        }
        digest
    }
}

impl Default for Sha1Context {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for Sha1Context {
    /// The state may be derived from a key, so it is not printed.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sha1Context").finish_non_exhaustive()
    }
}

/// `CryptSha1Generate`: the SHA-1 digest of `data`.
pub fn crypt_sha1_generate(data: &[u8]) -> [u8; 20] {
    let mut context = Sha1Context::new();
    context.update(data);
    context.finish()
}

/// `CryptSha2Context`: the state that PDFium shares between SHA-256, SHA-384
/// and SHA-512. SHA-256 keeps its 32-bit words in the low halves of `state`;
/// what a sum carries into the high halves is never read.
///
/// In C++ the functions called on the context decide which digest it is. Here
/// that is the type: [`Sha256Context`], [`Sha384Context`], [`Sha512Context`].
#[derive(Clone)]
struct Sha2Context {
    total_bytes: u64,
    state: [u64; 8],
    buffer: [u8; 128],
}

/// `sha256_process`
fn sha256_process(state: &mut [u64; 8], data: &[u8; 64]) {
    #[inline(always)]
    fn s0(x: u32) -> u32 {
        x.rotate_right(7) ^ x.rotate_right(18) ^ (x >> 3)
    }
    #[inline(always)]
    fn s1(x: u32) -> u32 {
        x.rotate_right(17) ^ x.rotate_right(19) ^ (x >> 10)
    }
    #[inline(always)]
    fn s2(x: u32) -> u32 {
        x.rotate_right(2) ^ x.rotate_right(13) ^ x.rotate_right(22)
    }
    #[inline(always)]
    fn s3(x: u32) -> u32 {
        x.rotate_right(6) ^ x.rotate_right(11) ^ x.rotate_right(25)
    }
    #[inline(always)]
    fn f0(x: u32, y: u32, z: u32) -> u32 {
        (x & y) | (z & (x | y))
    }
    #[inline(always)]
    fn f1(x: u32, y: u32, z: u32) -> u32 {
        z ^ (x & (y ^ z))
    }

    let mut w = [0u32; 64];
    for (word, bytes) in w.iter_mut().zip(data.as_chunks::<4>().0) {
        *word = u32::from_be_bytes(*bytes);
    }

    macro_rules! r {
        ($t:expr) => {{
            w[$t] = s1(w[$t - 2])
                .wrapping_add(w[$t - 7])
                .wrapping_add(s0(w[$t - 15]))
                .wrapping_add(w[$t - 16]);
            w[$t]
        }};
    }
    macro_rules! ps {
        ($a:ident, $b:ident, $c:ident, $d:ident, $e:ident, $f:ident, $g:ident, $h:ident, $x:expr, $k:expr) => {{
            let temp1 = $h
                .wrapping_add(s3($e))
                .wrapping_add(f1($e, $f, $g))
                .wrapping_add($k)
                .wrapping_add($x);
            let temp2 = s2($a).wrapping_add(f0($a, $b, $c));
            $d = $d.wrapping_add(temp1);
            $h = temp1.wrapping_add(temp2);
        }};
    }

    // `pdfium::truncated_cast<uint32_t>`
    let mut a = state[0] as u32;
    let mut b = state[1] as u32;
    let mut c = state[2] as u32;
    let mut d = state[3] as u32;
    let mut e = state[4] as u32;
    let mut f = state[5] as u32;
    let mut g = state[6] as u32;
    let mut h = state[7] as u32;

    ps!(a, b, c, d, e, f, g, h, w[0], 0x428A2F98);
    ps!(h, a, b, c, d, e, f, g, w[1], 0x71374491);
    ps!(g, h, a, b, c, d, e, f, w[2], 0xB5C0FBCF);
    ps!(f, g, h, a, b, c, d, e, w[3], 0xE9B5DBA5);
    ps!(e, f, g, h, a, b, c, d, w[4], 0x3956C25B);
    ps!(d, e, f, g, h, a, b, c, w[5], 0x59F111F1);
    ps!(c, d, e, f, g, h, a, b, w[6], 0x923F82A4);
    ps!(b, c, d, e, f, g, h, a, w[7], 0xAB1C5ED5);
    ps!(a, b, c, d, e, f, g, h, w[8], 0xD807AA98);
    ps!(h, a, b, c, d, e, f, g, w[9], 0x12835B01);
    ps!(g, h, a, b, c, d, e, f, w[10], 0x243185BE);
    ps!(f, g, h, a, b, c, d, e, w[11], 0x550C7DC3);
    ps!(e, f, g, h, a, b, c, d, w[12], 0x72BE5D74);
    ps!(d, e, f, g, h, a, b, c, w[13], 0x80DEB1FE);
    ps!(c, d, e, f, g, h, a, b, w[14], 0x9BDC06A7);
    ps!(b, c, d, e, f, g, h, a, w[15], 0xC19BF174);
    ps!(a, b, c, d, e, f, g, h, r!(16), 0xE49B69C1);
    ps!(h, a, b, c, d, e, f, g, r!(17), 0xEFBE4786);
    ps!(g, h, a, b, c, d, e, f, r!(18), 0x0FC19DC6);
    ps!(f, g, h, a, b, c, d, e, r!(19), 0x240CA1CC);
    ps!(e, f, g, h, a, b, c, d, r!(20), 0x2DE92C6F);
    ps!(d, e, f, g, h, a, b, c, r!(21), 0x4A7484AA);
    ps!(c, d, e, f, g, h, a, b, r!(22), 0x5CB0A9DC);
    ps!(b, c, d, e, f, g, h, a, r!(23), 0x76F988DA);
    ps!(a, b, c, d, e, f, g, h, r!(24), 0x983E5152);
    ps!(h, a, b, c, d, e, f, g, r!(25), 0xA831C66D);
    ps!(g, h, a, b, c, d, e, f, r!(26), 0xB00327C8);
    ps!(f, g, h, a, b, c, d, e, r!(27), 0xBF597FC7);
    ps!(e, f, g, h, a, b, c, d, r!(28), 0xC6E00BF3);
    ps!(d, e, f, g, h, a, b, c, r!(29), 0xD5A79147);
    ps!(c, d, e, f, g, h, a, b, r!(30), 0x06CA6351);
    ps!(b, c, d, e, f, g, h, a, r!(31), 0x14292967);
    ps!(a, b, c, d, e, f, g, h, r!(32), 0x27B70A85);
    ps!(h, a, b, c, d, e, f, g, r!(33), 0x2E1B2138);
    ps!(g, h, a, b, c, d, e, f, r!(34), 0x4D2C6DFC);
    ps!(f, g, h, a, b, c, d, e, r!(35), 0x53380D13);
    ps!(e, f, g, h, a, b, c, d, r!(36), 0x650A7354);
    ps!(d, e, f, g, h, a, b, c, r!(37), 0x766A0ABB);
    ps!(c, d, e, f, g, h, a, b, r!(38), 0x81C2C92E);
    ps!(b, c, d, e, f, g, h, a, r!(39), 0x92722C85);
    ps!(a, b, c, d, e, f, g, h, r!(40), 0xA2BFE8A1);
    ps!(h, a, b, c, d, e, f, g, r!(41), 0xA81A664B);
    ps!(g, h, a, b, c, d, e, f, r!(42), 0xC24B8B70);
    ps!(f, g, h, a, b, c, d, e, r!(43), 0xC76C51A3);
    ps!(e, f, g, h, a, b, c, d, r!(44), 0xD192E819);
    ps!(d, e, f, g, h, a, b, c, r!(45), 0xD6990624);
    ps!(c, d, e, f, g, h, a, b, r!(46), 0xF40E3585);
    ps!(b, c, d, e, f, g, h, a, r!(47), 0x106AA070);
    ps!(a, b, c, d, e, f, g, h, r!(48), 0x19A4C116);
    ps!(h, a, b, c, d, e, f, g, r!(49), 0x1E376C08);
    ps!(g, h, a, b, c, d, e, f, r!(50), 0x2748774C);
    ps!(f, g, h, a, b, c, d, e, r!(51), 0x34B0BCB5);
    ps!(e, f, g, h, a, b, c, d, r!(52), 0x391C0CB3);
    ps!(d, e, f, g, h, a, b, c, r!(53), 0x4ED8AA4A);
    ps!(c, d, e, f, g, h, a, b, r!(54), 0x5B9CCA4F);
    ps!(b, c, d, e, f, g, h, a, r!(55), 0x682E6FF3);
    ps!(a, b, c, d, e, f, g, h, r!(56), 0x748F82EE);
    ps!(h, a, b, c, d, e, f, g, r!(57), 0x78A5636F);
    ps!(g, h, a, b, c, d, e, f, r!(58), 0x84C87814);
    ps!(f, g, h, a, b, c, d, e, r!(59), 0x8CC70208);
    ps!(e, f, g, h, a, b, c, d, r!(60), 0x90BEFFFA);
    ps!(d, e, f, g, h, a, b, c, r!(61), 0xA4506CEB);
    ps!(c, d, e, f, g, h, a, b, r!(62), 0xBEF9A3F7);
    ps!(b, c, d, e, f, g, h, a, r!(63), 0xC67178F2);

    // The sums are 64-bit in C++ as well; only the low halves matter.
    state[0] = state[0].wrapping_add(u64::from(a));
    state[1] = state[1].wrapping_add(u64::from(b));
    state[2] = state[2].wrapping_add(u64::from(c));
    state[3] = state[3].wrapping_add(u64::from(d));
    state[4] = state[4].wrapping_add(u64::from(e));
    state[5] = state[5].wrapping_add(u64::from(f));
    state[6] = state[6].wrapping_add(u64::from(g));
    state[7] = state[7].wrapping_add(u64::from(h));
}

/// `kSha256Padding`
const SHA256_PADDING: [u8; 64] = {
    let mut padding = [0u8; 64];
    padding[0] = 0x80;
    padding
};

/// `kSha384Padding`
const SHA384_PADDING: [u8; 128] = {
    let mut padding = [0u8; 128];
    padding[0] = 0x80;
    padding
};

/// `constants`
const CONSTANTS: [u64; 80] = [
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

/// `sha384_process`
fn sha384_process(state: &mut [u64; 8], data: &[u8; 128]) {
    #[inline(always)]
    fn f0(x: u64, y: u64, z: u64) -> u64 {
        (x & y) | (z & (x | y))
    }
    #[inline(always)]
    fn f1(x: u64, y: u64, z: u64) -> u64 {
        z ^ (x & (y ^ z))
    }
    #[inline(always)]
    fn s0(x: u64) -> u64 {
        x.rotate_right(1) ^ x.rotate_right(8) ^ (x >> 7)
    }
    #[inline(always)]
    fn s1(x: u64) -> u64 {
        x.rotate_right(19) ^ x.rotate_right(61) ^ (x >> 6)
    }
    #[inline(always)]
    fn s2(x: u64) -> u64 {
        x.rotate_right(28) ^ x.rotate_right(34) ^ x.rotate_right(39)
    }
    #[inline(always)]
    fn s3(x: u64) -> u64 {
        x.rotate_right(14) ^ x.rotate_right(18) ^ x.rotate_right(41)
    }

    let mut w = [0u64; 80];
    for (word, bytes) in w.iter_mut().zip(data.as_chunks::<8>().0) {
        *word = u64::from_be_bytes(*bytes);
    }

    // `SHA384_P`
    macro_rules! p {
        ($a:ident, $b:ident, $c:ident, $d:ident, $e:ident, $f:ident, $g:ident, $h:ident, $x:expr, $k:expr) => {{
            let temp1 = $h
                .wrapping_add(s3($e))
                .wrapping_add(f1($e, $f, $g))
                .wrapping_add($k)
                .wrapping_add($x);
            let temp2 = s2($a).wrapping_add(f0($a, $b, $c));
            $d = $d.wrapping_add(temp1);
            $h = temp1.wrapping_add(temp2);
        }};
    }

    let mut a = state[0];
    let mut b = state[1];
    let mut c = state[2];
    let mut d = state[3];
    let mut e = state[4];
    let mut f = state[5];
    let mut g = state[6];
    let mut h = state[7];
    for i in 0..10 {
        let mut temp = [0u64; 8];
        if i < 2 {
            temp.copy_from_slice(&w[i * 8..i * 8 + 8]);
        } else {
            for (j, value) in temp.iter_mut().enumerate() {
                // `SHA384_R`
                let t = i * 8 + j;
                w[t] = s1(w[t - 2])
                    .wrapping_add(w[t - 7])
                    .wrapping_add(s0(w[t - 15]))
                    .wrapping_add(w[t - 16]);
                *value = w[t];
            }
        }
        p!(a, b, c, d, e, f, g, h, temp[0], CONSTANTS[i * 8]);
        p!(h, a, b, c, d, e, f, g, temp[1], CONSTANTS[i * 8 + 1]);
        p!(g, h, a, b, c, d, e, f, temp[2], CONSTANTS[i * 8 + 2]);
        p!(f, g, h, a, b, c, d, e, temp[3], CONSTANTS[i * 8 + 3]);
        p!(e, f, g, h, a, b, c, d, temp[4], CONSTANTS[i * 8 + 4]);
        p!(d, e, f, g, h, a, b, c, temp[5], CONSTANTS[i * 8 + 5]);
        p!(c, d, e, f, g, h, a, b, temp[6], CONSTANTS[i * 8 + 6]);
        p!(b, c, d, e, f, g, h, a, temp[7], CONSTANTS[i * 8 + 7]);
    }
    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
    state[4] = state[4].wrapping_add(e);
    state[5] = state[5].wrapping_add(f);
    state[6] = state[6].wrapping_add(g);
    state[7] = state[7].wrapping_add(h);
}

impl Sha2Context {
    /// `CryptSha256Start`, `CryptSha384Start`, `CryptSha512Start`
    fn start(state: [u64; 8]) -> Self {
        Self {
            total_bytes: 0,
            state,
            buffer: [0; 128],
        }
    }

    /// `CryptSha256Update`
    fn sha256_update(&mut self, mut data: &[u8]) {
        if data.is_empty() {
            return;
        }
        let mut left = (self.total_bytes & 0x3F) as usize;
        let fill = 64 - left;
        self.total_bytes = self.total_bytes.wrapping_add(data.len() as u64);
        if left != 0 && data.len() >= fill {
            let (head, rest) = data.split_at(fill);
            self.buffer[left..64].copy_from_slice(head);
            if let Some(block) = self.buffer.first_chunk::<64>() {
                sha256_process(&mut self.state, block);
            }
            data = rest;
            left = 0;
        }
        while let Some((block, rest)) = data.split_first_chunk::<64>() {
            sha256_process(&mut self.state, block);
            data = rest;
        }
        if !data.is_empty() {
            self.buffer[left..left + data.len()].copy_from_slice(data);
        }
    }

    /// `CryptSha256Finish`
    fn sha256_finish(&mut self) -> [u8; 32] {
        // Prior to padding.
        let total_bits = self.total_bytes.wrapping_mul(8);
        let msglen = total_bits.to_be_bytes();
        let last = (self.total_bytes & 0x3F) as usize;
        let padn = if last < 56 { 56 - last } else { 120 - last };
        self.sha256_update(&SHA256_PADDING[..padn]);
        self.sha256_update(&msglen);

        let mut digest = [0u8; 32];
        for (bytes, word) in digest.as_chunks_mut::<4>().0.iter_mut().zip(self.state) {
            // `SHA_PUT_UINT32` writes the low half of the 64-bit word.
            *bytes = (word as u32).to_be_bytes();
        }
        digest
    }

    /// `CryptSha384Update`, and `CryptSha512Update`, which calls it.
    fn sha384_update(&mut self, mut data: &[u8]) {
        if data.is_empty() {
            return;
        }
        let mut left = (self.total_bytes & 0x7F) as usize;
        let fill = 128 - left;
        self.total_bytes = self.total_bytes.wrapping_add(data.len() as u64);
        if left != 0 && data.len() >= fill {
            let (head, rest) = data.split_at(fill);
            self.buffer[left..].copy_from_slice(head);
            sha384_process(&mut self.state, &self.buffer);
            data = rest;
            left = 0;
        }
        while let Some((block, rest)) = data.split_first_chunk::<128>() {
            sha384_process(&mut self.state, block);
            data = rest;
        }
        if !data.is_empty() {
            self.buffer[left..left + data.len()].copy_from_slice(data);
        }
    }

    /// The part that `CryptSha384Finish` and `CryptSha512Finish` share: the
    /// padding and the 128-bit length, of which PDFium fills the low 64 bits.
    fn sha384_pad(&mut self) {
        // Prior to padding.
        let total_bits = self.total_bytes.wrapping_mul(8);
        let mut msglen = [0u8; 16];
        msglen[8..].copy_from_slice(&total_bits.to_be_bytes());
        let last = (self.total_bytes & 0x7F) as usize;
        let padn = if last < 112 { 112 - last } else { 240 - last };
        self.sha384_update(&SHA384_PADDING[..padn]);
        self.sha384_update(&msglen);
    }

    /// `CryptSha384Finish`
    fn sha384_finish(&mut self) -> [u8; 48] {
        self.sha384_pad();
        let mut digest = [0u8; 48];
        for (bytes, word) in digest.as_chunks_mut::<8>().0.iter_mut().zip(self.state) {
            *bytes = word.to_be_bytes();
        }
        digest
    }

    /// `CryptSha512Finish`
    fn sha512_finish(&mut self) -> [u8; 64] {
        self.sha384_pad();
        let mut digest = [0u8; 64];
        for (bytes, word) in digest.as_chunks_mut::<8>().0.iter_mut().zip(self.state) {
            *bytes = word.to_be_bytes();
        }
        digest
    }
}

/// `CryptSha2Context` used for SHA-256: a SHA-256 digest in progress.
#[derive(Clone)]
pub struct Sha256Context(Sha2Context);

impl Sha256Context {
    /// `CryptSha256Start`
    pub fn new() -> Self {
        Self(Sha2Context::start([
            0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A, 0x510E527F, 0x9B05688C, 0x1F83D9AB,
            0x5BE0CD19,
        ]))
    }

    /// `CryptSha256Update`
    pub fn update(&mut self, data: &[u8]) {
        self.0.sha256_update(data);
    }

    /// `CryptSha256Finish`: pads the message and returns the digest. The C++
    /// leaves a used-up context behind; here the context is consumed (clone
    /// it first to go on hashing).
    pub fn finish(mut self) -> [u8; 32] {
        self.0.sha256_finish()
    }
}

/// `CryptSha256Generate`: the SHA-256 digest of `data`.
pub fn crypt_sha256_generate(data: &[u8]) -> [u8; 32] {
    let mut context = Sha256Context::new();
    context.update(data);
    context.finish()
}

/// `CryptSha2Context` used for SHA-384: a SHA-384 digest in progress.
#[derive(Clone)]
pub struct Sha384Context(Sha2Context);

impl Sha384Context {
    /// `CryptSha384Start`
    pub fn new() -> Self {
        Self(Sha2Context::start([
            0xcbbb9d5dc1059ed8,
            0x629a292a367cd507,
            0x9159015a3070dd17,
            0x152fecd8f70e5939,
            0x67332667ffc00b31,
            0x8eb44a8768581511,
            0xdb0c2e0d64f98fa7,
            0x47b5481dbefa4fa4,
        ]))
    }

    /// `CryptSha384Update`
    pub fn update(&mut self, data: &[u8]) {
        self.0.sha384_update(data);
    }

    /// `CryptSha384Finish`: pads the message and returns the digest. The C++
    /// leaves a used-up context behind; here the context is consumed (clone
    /// it first to go on hashing).
    pub fn finish(mut self) -> [u8; 48] {
        self.0.sha384_finish()
    }
}

/// `CryptSha384Generate`: the SHA-384 digest of `data`.
pub fn crypt_sha384_generate(data: &[u8]) -> [u8; 48] {
    let mut context = Sha384Context::new();
    context.update(data);
    context.finish()
}

/// `CryptSha2Context` used for SHA-512: a SHA-512 digest in progress.
#[derive(Clone)]
pub struct Sha512Context(Sha2Context);

impl Sha512Context {
    /// `CryptSha512Start`
    pub fn new() -> Self {
        Self(Sha2Context::start([
            0x6a09e667f3bcc908,
            0xbb67ae8584caa73b,
            0x3c6ef372fe94f82b,
            0xa54ff53a5f1d36f1,
            0x510e527fade682d1,
            0x9b05688c2b3e6c1f,
            0x1f83d9abfb41bd6b,
            0x5be0cd19137e2179,
        ]))
    }

    /// `CryptSha512Update`
    pub fn update(&mut self, data: &[u8]) {
        self.0.sha384_update(data);
    }

    /// `CryptSha512Finish`: pads the message and returns the digest. The C++
    /// leaves a used-up context behind; here the context is consumed (clone
    /// it first to go on hashing).
    pub fn finish(mut self) -> [u8; 64] {
        self.0.sha512_finish()
    }
}

/// `CryptSha512Generate`: the SHA-512 digest of `data`.
pub fn crypt_sha512_generate(data: &[u8]) -> [u8; 64] {
    let mut context = Sha512Context::new();
    context.update(data);
    context.finish()
}

macro_rules! impl_default_and_debug {
    ($($context:ident),*) => {$(
        impl Default for $context {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Debug for $context {
            /// The state may be derived from a password, so it is not
            /// printed.
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_struct(stringify!($context)).finish_non_exhaustive()
            }
        }
    )*};
}

impl_default_and_debug!(Sha256Context, Sha384Context, Sha512Context);

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 7 + 3) as u8).collect()
    }

    // FIPS 180-2, appendices C.1, C.2, D.1 and D.2: "abc" and the two-block
    // message for SHA-512 and SHA-384, which PDFium's tests do not have.
    #[test]
    fn sha512_fips_180_2() {
        assert_eq!(
            hex(&crypt_sha512_generate(b"abc")),
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
             2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );
        let two_blocks = b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmn\
                           hijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu";
        assert_eq!(
            hex(&crypt_sha512_generate(two_blocks)),
            "8e959b75dae313da8cf4f72814fc143f8f7779c6eb9f7fa17299aeadb6889018\
             501d289e4900f7e4331b99dec4b5433ac7d329eeb6dd26545e96e55b874be909"
        );
        assert_eq!(
            hex(&crypt_sha384_generate(b"abc")),
            "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded163\
             1a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"
        );
        assert_eq!(
            hex(&crypt_sha384_generate(two_blocks)),
            "09330c33f71147e83d192fc782cd1b4753111b173b3b05d2\
             2fa08086e3b0f712fcc7c71a557e2db966c3e9fa91746039"
        );
    }

    // FIPS 180-2, the third example of each appendix: one million 'a'.
    #[test]
    fn million_a() {
        let data = vec![b'a'; 1_000_000];
        assert_eq!(
            hex(&crypt_sha1_generate(&data)),
            "34aa973cd4c4daa4f61eeb2bdbad27316534016f"
        );
        assert_eq!(
            hex(&crypt_sha256_generate(&data)),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
        assert_eq!(
            hex(&crypt_sha384_generate(&data)),
            "9d0e1809716474cb086e834e310a4a1ced149e9c00f248527972cec5704c2a5b\
             07b8b3dc38ecc4ebae97ddd87f3d8985"
        );
        assert_eq!(
            hex(&crypt_sha512_generate(&data)),
            "e718483d0ce769644e2e42c7bc15b4638e1f98b13b2044285632a803afa973eb\
             de0ff244877ea60a4cb0432ce577c31beb009c5c2c49aa2e4eadb217ad8cc09b"
        );
    }

    // The digests of the messages of every length from 0 to 300, which
    // covers each padding case of both block sizes, compared with Python's
    // hashlib through a SHA-256 of all of them in sequence.
    #[test]
    fn every_length_to_300() {
        let mut sha1 = Vec::new();
        let mut sha256 = Vec::new();
        let mut sha384 = Vec::new();
        let mut sha512 = Vec::new();
        for len in 0..=300 {
            let data = pattern(len);
            sha1.extend_from_slice(&crypt_sha1_generate(&data));
            sha256.extend_from_slice(&crypt_sha256_generate(&data));
            sha384.extend_from_slice(&crypt_sha384_generate(&data));
            sha512.extend_from_slice(&crypt_sha512_generate(&data));
        }
        assert_eq!(
            hex(&crypt_sha256_generate(&sha1)),
            "67888d6b2a15b4bc43c5788ce28aaa0a241369a940ef796d976aac3bbd00740e"
        );
        assert_eq!(
            hex(&crypt_sha256_generate(&sha256)),
            "7d917fbd2cf49ddff9ad0a8706bba32d204e92e71d2e369c5a03d6af29278c9f"
        );
        assert_eq!(
            hex(&crypt_sha256_generate(&sha384)),
            "62039f7bb4f7b6c675871fa001ccdba5223d520e59109074a975dc858d67a6b4"
        );
        assert_eq!(
            hex(&crypt_sha256_generate(&sha512)),
            "60aaa3762fae9f89010087979a48af59703cbdd193aa92fd1ffe54f969edc0e7"
        );
    }

    // Any way of cutting the message into pieces gives the same digest:
    // CPDF_SecurityHandler feeds the password, the salt and the key apart.
    #[test]
    fn pieces_match_whole() {
        let data = pattern(1000);
        for chunk in [1usize, 3, 55, 56, 63, 64, 65, 111, 112, 127, 128, 129, 999] {
            let mut sha1 = Sha1Context::new();
            let mut sha256 = Sha256Context::new();
            let mut sha384 = Sha384Context::new();
            let mut sha512 = Sha512Context::new();
            for piece in data.chunks(chunk) {
                sha1.update(piece);
                sha1.update(&[]);
                sha256.update(piece);
                sha256.update(&[]);
                sha384.update(piece);
                sha384.update(&[]);
                sha512.update(piece);
                sha512.update(&[]);
            }
            assert_eq!(sha1.finish(), crypt_sha1_generate(&data), "{chunk}");
            assert_eq!(sha256.finish(), crypt_sha256_generate(&data), "{chunk}");
            assert_eq!(sha384.finish(), crypt_sha384_generate(&data), "{chunk}");
            assert_eq!(sha512.finish(), crypt_sha512_generate(&data), "{chunk}");
        }
    }

    // A clone carries the state on, as the copy of the C++ struct does.
    #[test]
    fn clone_continues() {
        let mut context = Sha256Context::new();
        context.update(b"ab");
        let fork = context.clone();
        context.update(b"c");
        assert_eq!(context.finish(), crypt_sha256_generate(b"abc"));
        assert_eq!(fork.finish(), crypt_sha256_generate(b"ab"));
    }

    // The empty contexts, finished without an update.
    #[test]
    fn contexts_with_empty_data() {
        assert_eq!(Sha1Context::new().finish(), crypt_sha1_generate(&[]));
        assert_eq!(
            Sha256Context::default().finish(),
            crypt_sha256_generate(&[])
        );
        assert_eq!(
            Sha384Context::default().finish(),
            crypt_sha384_generate(&[])
        );
        assert_eq!(
            Sha512Context::default().finish(),
            crypt_sha512_generate(&[])
        );
    }
}
