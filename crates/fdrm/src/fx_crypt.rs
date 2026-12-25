// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fdrm/fx_crypt.cpp, fx_crypt.h

//! RC4 (ArcFour) and MD5.

use std::fmt;

/// `CryptRc4Context`: the state of an RC4 key stream.
///
/// PDFium keeps `x`, `y` and the permutation as `int32_t` and masks every
/// value with `0xFF`; they are bytes here, which is the same arithmetic and
/// makes every index provably in range.
#[derive(Clone)]
pub struct Rc4Context {
    pub(crate) x: u8,
    pub(crate) y: u8,
    pub(crate) m: [u8; Rc4Context::PERMUTATION_LENGTH],
}

impl Rc4Context {
    /// `CryptRc4Context::kPermutationLength`
    pub const PERMUTATION_LENGTH: usize = 256;

    /// `CryptArcFourSetup`: runs the key schedule for `key`. An empty key is
    /// allowed and counts as a key of zeroes, as in PDFium.
    pub fn new(key: &[u8]) -> Self {
        let mut m = [0u8; Self::PERMUTATION_LENGTH];
        for (i, value) in m.iter_mut().enumerate() {
            // Truncation intended: `i` runs over 0..256.
            *value = i as u8;
        }

        let mut j: usize = 0;
        for i in 0..Self::PERMUTATION_LENGTH {
            let key_byte = if key.is_empty() {
                0
            } else {
                key[i % key.len()]
            };
            j = (j + usize::from(m[i]) + usize::from(key_byte)) & 0xFF;
            m.swap(i, j);
        }
        Self { x: 0, y: 0, m }
    }

    /// `CryptArcFourCrypt`: encrypts or decrypts `data` in place and advances
    /// the key stream, so that a stream may be passed in pieces.
    pub fn crypt(&mut self, data: &mut [u8]) {
        for datum in data {
            self.x = self.x.wrapping_add(1);
            let x = usize::from(self.x);
            self.y = self.y.wrapping_add(self.m[x]);
            let y = usize::from(self.y);
            self.m.swap(x, y);
            let index = self.m[x].wrapping_add(self.m[y]);
            *datum ^= self.m[usize::from(index)];
        }
    }
}

impl fmt::Debug for Rc4Context {
    /// The state is key material, so it is not printed.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Rc4Context").finish_non_exhaustive()
    }
}

/// `CryptArcFourCryptBlock`: encrypts or decrypts `data` in place with a
/// key stream freshly set up from `key`.
pub fn crypt_arc_four_crypt_block(data: &mut [u8], key: &[u8]) {
    let mut context = Rc4Context::new(key);
    context.crypt(data);
}

const MD5_PADDING: [u8; 64] = {
    let mut padding = [0u8; 64];
    padding[0] = 0x80;
    padding
};

/// `Md5Process`
fn md5_process(state: &mut [u32; 4], data: &[u8; 64]) {
    let mut x = [0u32; 16];
    for (word, bytes) in x.iter_mut().zip(data.as_chunks::<4>().0) {
        *word = u32::from_le_bytes(*bytes);
    }

    let mut a = state[0];
    let mut b = state[1];
    let mut c = state[2];
    let mut d = state[3];

    // The C++ redefines the macro `F` before each round; here the function
    // of the round is the first argument of `p!`.
    #[inline(always)]
    fn f1(x: u32, y: u32, z: u32) -> u32 {
        z ^ (x & (y ^ z))
    }
    #[inline(always)]
    fn f2(x: u32, y: u32, z: u32) -> u32 {
        y ^ (z & (x ^ y))
    }
    #[inline(always)]
    fn f3(x: u32, y: u32, z: u32) -> u32 {
        x ^ y ^ z
    }
    #[inline(always)]
    fn f4(x: u32, y: u32, z: u32) -> u32 {
        y ^ (x | !z)
    }

    macro_rules! p {
        ($f:ident, $a:ident, $b:ident, $c:ident, $d:ident, $k:expr, $s:expr, $t:expr) => {
            $a = $a
                .wrapping_add($f($b, $c, $d))
                .wrapping_add(x[$k])
                .wrapping_add($t);
            $a = $a.rotate_left($s).wrapping_add($b);
        };
    }

    p!(f1, a, b, c, d, 0, 7, 0xD76AA478);
    p!(f1, d, a, b, c, 1, 12, 0xE8C7B756);
    p!(f1, c, d, a, b, 2, 17, 0x242070DB);
    p!(f1, b, c, d, a, 3, 22, 0xC1BDCEEE);
    p!(f1, a, b, c, d, 4, 7, 0xF57C0FAF);
    p!(f1, d, a, b, c, 5, 12, 0x4787C62A);
    p!(f1, c, d, a, b, 6, 17, 0xA8304613);
    p!(f1, b, c, d, a, 7, 22, 0xFD469501);
    p!(f1, a, b, c, d, 8, 7, 0x698098D8);
    p!(f1, d, a, b, c, 9, 12, 0x8B44F7AF);
    p!(f1, c, d, a, b, 10, 17, 0xFFFF5BB1);
    p!(f1, b, c, d, a, 11, 22, 0x895CD7BE);
    p!(f1, a, b, c, d, 12, 7, 0x6B901122);
    p!(f1, d, a, b, c, 13, 12, 0xFD987193);
    p!(f1, c, d, a, b, 14, 17, 0xA679438E);
    p!(f1, b, c, d, a, 15, 22, 0x49B40821);
    p!(f2, a, b, c, d, 1, 5, 0xF61E2562);
    p!(f2, d, a, b, c, 6, 9, 0xC040B340);
    p!(f2, c, d, a, b, 11, 14, 0x265E5A51);
    p!(f2, b, c, d, a, 0, 20, 0xE9B6C7AA);
    p!(f2, a, b, c, d, 5, 5, 0xD62F105D);
    p!(f2, d, a, b, c, 10, 9, 0x02441453);
    p!(f2, c, d, a, b, 15, 14, 0xD8A1E681);
    p!(f2, b, c, d, a, 4, 20, 0xE7D3FBC8);
    p!(f2, a, b, c, d, 9, 5, 0x21E1CDE6);
    p!(f2, d, a, b, c, 14, 9, 0xC33707D6);
    p!(f2, c, d, a, b, 3, 14, 0xF4D50D87);
    p!(f2, b, c, d, a, 8, 20, 0x455A14ED);
    p!(f2, a, b, c, d, 13, 5, 0xA9E3E905);
    p!(f2, d, a, b, c, 2, 9, 0xFCEFA3F8);
    p!(f2, c, d, a, b, 7, 14, 0x676F02D9);
    p!(f2, b, c, d, a, 12, 20, 0x8D2A4C8A);
    p!(f3, a, b, c, d, 5, 4, 0xFFFA3942);
    p!(f3, d, a, b, c, 8, 11, 0x8771F681);
    p!(f3, c, d, a, b, 11, 16, 0x6D9D6122);
    p!(f3, b, c, d, a, 14, 23, 0xFDE5380C);
    p!(f3, a, b, c, d, 1, 4, 0xA4BEEA44);
    p!(f3, d, a, b, c, 4, 11, 0x4BDECFA9);
    p!(f3, c, d, a, b, 7, 16, 0xF6BB4B60);
    p!(f3, b, c, d, a, 10, 23, 0xBEBFBC70);
    p!(f3, a, b, c, d, 13, 4, 0x289B7EC6);
    p!(f3, d, a, b, c, 0, 11, 0xEAA127FA);
    p!(f3, c, d, a, b, 3, 16, 0xD4EF3085);
    p!(f3, b, c, d, a, 6, 23, 0x04881D05);
    p!(f3, a, b, c, d, 9, 4, 0xD9D4D039);
    p!(f3, d, a, b, c, 12, 11, 0xE6DB99E5);
    p!(f3, c, d, a, b, 15, 16, 0x1FA27CF8);
    p!(f3, b, c, d, a, 2, 23, 0xC4AC5665);
    p!(f4, a, b, c, d, 0, 6, 0xF4292244);
    p!(f4, d, a, b, c, 7, 10, 0x432AFF97);
    p!(f4, c, d, a, b, 14, 15, 0xAB9423A7);
    p!(f4, b, c, d, a, 5, 21, 0xFC93A039);
    p!(f4, a, b, c, d, 12, 6, 0x655B59C3);
    p!(f4, d, a, b, c, 3, 10, 0x8F0CCC92);
    p!(f4, c, d, a, b, 10, 15, 0xFFEFF47D);
    p!(f4, b, c, d, a, 1, 21, 0x85845DD1);
    p!(f4, a, b, c, d, 8, 6, 0x6FA87E4F);
    p!(f4, d, a, b, c, 15, 10, 0xFE2CE6E0);
    p!(f4, c, d, a, b, 6, 15, 0xA3014314);
    p!(f4, b, c, d, a, 13, 21, 0x4E0811A1);
    p!(f4, a, b, c, d, 4, 6, 0xF7537E82);
    p!(f4, d, a, b, c, 11, 10, 0xBD3AF235);
    p!(f4, c, d, a, b, 2, 15, 0x2AD7D2BB);
    p!(f4, b, c, d, a, 9, 21, 0xEB86D391);

    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
}

/// `CryptMd5Context`: an MD5 digest in progress.
#[derive(Clone)]
pub struct Md5Context {
    total: [u32; 2],
    state: [u32; 4],
    buffer: [u8; 64],
}

impl Md5Context {
    /// `CryptMd5Start`
    pub fn new() -> Self {
        Self {
            total: [0, 0],
            state: [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476],
            buffer: [0; 64],
        }
    }

    /// The bookkeeping of the bit count in `CryptMd5Update`.
    ///
    /// The C++ computes with `size_t` and stores into `uint32_t`:
    ///
    /// ```text
    /// context->total[0] += data.size() << 3;
    /// context->total[1] += data.size() >> 29;
    /// context->total[0] &= 0xFFFFFFFF;
    /// context->total[1] += context->total[0] < data.size() << 3;
    /// ```
    ///
    /// The last line compares the truncated low word with the untruncated
    /// `size_t`. Where `size_t` has 64 bits, a single piece of 512 MiB or
    /// more therefore always counts a carry, whether there was one or not,
    /// and the digest of such a piece differs from MD5. That is kept.
    fn add_length(&mut self, len: usize) {
        let bits = len << 3;
        // Truncations intended, see above.
        self.total[0] = self.total[0].wrapping_add(bits as u32);
        self.total[1] = self.total[1].wrapping_add((len >> 29) as u32);
        let carry = u64::from(self.total[0]) < bits as u64;
        self.total[1] = self.total[1].wrapping_add(u32::from(carry));
    }

    /// `CryptMd5Update`
    pub fn update(&mut self, mut data: &[u8]) {
        if data.is_empty() {
            return;
        }

        let mut left = ((self.total[0] >> 3) & 0x3F) as usize;
        let fill = 64 - left;
        self.add_length(data.len());

        if left != 0 && data.len() >= fill {
            let (head, rest) = data.split_at(fill);
            self.buffer[left..].copy_from_slice(head);
            md5_process(&mut self.state, &self.buffer);
            data = rest;
            left = 0;
        }
        while let Some((block, rest)) = data.split_first_chunk::<64>() {
            md5_process(&mut self.state, block);
            data = rest;
        }
        if !data.is_empty() {
            self.buffer[left..left + data.len()].copy_from_slice(data);
        }
    }

    /// `CryptMd5Finish`: pads the message and returns the digest. The C++
    /// leaves a used-up context behind; here the context is consumed (clone
    /// it first to go on hashing).
    pub fn finish(mut self) -> [u8; 16] {
        let mut msglen = [0u8; 8];
        msglen[..4].copy_from_slice(&self.total[0].to_le_bytes());
        msglen[4..].copy_from_slice(&self.total[1].to_le_bytes());
        let last = ((self.total[0] >> 3) & 0x3F) as usize;
        let padn = if last < 56 { 56 - last } else { 120 - last };
        self.update(&MD5_PADDING[..padn]);
        self.update(&msglen);

        let mut digest = [0u8; 16];
        for (bytes, word) in digest.as_chunks_mut::<4>().0.iter_mut().zip(self.state) {
            *bytes = word.to_le_bytes();
        }
        digest
    }
}

impl Default for Md5Context {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for Md5Context {
    /// The state may be derived from a password, so it is not printed.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Md5Context").finish_non_exhaustive()
    }
}

/// `CryptMd5Generate`: the MD5 digest of `data`.
///
/// The C++ writes into a span that may be the input itself
/// (`CryptMd5Generate(digest, digest)`); returning the digest covers that.
pub fn crypt_md5_generate(data: &[u8]) -> [u8; 16] {
    let mut context = Md5Context::new();
    context.update(data);
    context.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx_crypt_sha::crypt_sha256_generate;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    // The well-known examples of RC4 (key, plaintext, ciphertext).
    #[test]
    fn rc4_known_answers() {
        let cases: [(&[u8], &[u8], &str); 3] = [
            (b"Key", b"Plaintext", "bbf316e8d940af0ad3"),
            (b"Wiki", b"pedia", "1021bf0420"),
            (b"Secret", b"Attack at dawn", "45a01f645fc35b383552544b9bf5"),
        ];
        for (key, plaintext, expected) in cases {
            let mut data = plaintext.to_vec();
            crypt_arc_four_crypt_block(&mut data, key);
            assert_eq!(hex(&data), expected);
            // RC4 is its own inverse.
            crypt_arc_four_crypt_block(&mut data, key);
            assert_eq!(data, plaintext);
        }
    }

    // RFC 6229, key 0x0102030405: the key stream at offsets 0, 16 and 240,
    // which is also what `openssl enc -rc4-40` gives.
    #[test]
    fn rc4_rfc6229_40_bit_key() {
        let mut stream = [0u8; 256];
        crypt_arc_four_crypt_block(&mut stream, &[1, 2, 3, 4, 5]);
        assert_eq!(hex(&stream[..16]), "b2396305f03dc027ccc3524a0a1118a8");
        assert_eq!(hex(&stream[16..32]), "6982944f18fc82d589c403a47a0d0919");
        assert_eq!(hex(&stream[240..256]), "28cb1132c96ce286421dcaadb8b69eae");
    }

    // A stream passed in pieces gives the same bytes as in one piece: this
    // is how CPDF_CryptoHandler::DecryptStream uses the context.
    #[test]
    fn rc4_pieces_match_whole() {
        let key = b"streaming key";
        let plain: Vec<u8> = (0..1000u32).map(|i| (i * 31 + 7) as u8).collect();
        let mut whole = plain.clone();
        crypt_arc_four_crypt_block(&mut whole, key);

        let mut pieces = plain.clone();
        let mut context = Rc4Context::new(key);
        let mut rest = pieces.as_mut_slice();
        for size in [0usize, 1, 2, 3, 61, 255, 256, 257] {
            let (head, tail) = rest.split_at_mut(size);
            context.crypt(head);
            rest = tail;
        }
        context.crypt(rest);
        assert_eq!(pieces, whole);
    }

    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 7 + 3) as u8).collect()
    }

    // The digests of the messages of every length from 0 to 300, which
    // covers each padding case, compared with Python's hashlib through a
    // SHA-256 of all of them in sequence.
    #[test]
    fn md5_every_length_to_300() {
        let mut all = Vec::new();
        for len in 0..=300 {
            all.extend_from_slice(&crypt_md5_generate(&pattern(len)));
        }
        assert_eq!(
            hex(&crypt_sha256_generate(&all)),
            "59d6ff89c920860377680a7be092a5e6aab79bf5f96ae3796ee5febaa98dfc6a"
        );
    }

    #[test]
    fn md5_million_a() {
        let data = vec![b'a'; 1_000_000];
        assert_eq!(
            hex(&crypt_md5_generate(&data)),
            "7707d6ae4e027c70eea2a935c2296f21"
        );
    }

    // Any way of cutting the message into pieces gives the same digest.
    #[test]
    fn md5_pieces_match_whole() {
        let data = pattern(1000);
        let expected = crypt_md5_generate(&data);
        for chunk in [1usize, 3, 55, 56, 63, 64, 65, 127, 128, 129, 999] {
            let mut context = Md5Context::new();
            for piece in data.chunks(chunk) {
                context.update(piece);
                context.update(&[]);
            }
            assert_eq!(context.finish(), expected, "chunk size {chunk}");
        }
    }

    // A clone carries the state on, as the copy of the C++ struct does.
    #[test]
    fn md5_clone_continues() {
        let mut context = Md5Context::new();
        context.update(b"message ");
        let fork = context.clone();
        context.update(b"digest");
        assert_eq!(hex(&context.finish()), "f96b697d7cb7938d525a2f31aaf161d0");
        assert_eq!(fork.finish(), crypt_md5_generate(b"message "));
    }

    // The 64-bit count of PDFium: correct below 512 MiB a piece, and one
    // carry too many from there on (see `add_length`).
    #[cfg(target_pointer_width = "64")]
    #[test]
    fn md5_length_bookkeeping() {
        let mut context = Md5Context::new();
        context.add_length((1 << 29) - 1);
        assert_eq!(context.total, [0xFFFF_FFF8, 0]);
        context.add_length(1);
        assert_eq!(context.total, [0, 1]);

        let mut context = Md5Context::new();
        context.add_length(1 << 29);
        assert_eq!(context.total, [0, 2]);
    }
}
