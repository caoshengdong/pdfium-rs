// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! PDFium's cryptography (core/fdrm): RC4, AES, MD5, SHA.
//!
//! These are the primitives of PDF encryption, for the security handler and
//! the crypto handler of the parser. Each has a context that takes its input
//! in pieces, and the digests and RC4 have a one-shot form as well:
//!
//! | PDFium | here |
//! |---|---|
//! | `CryptRc4Context`, `CryptArcFourSetup`, `CryptArcFourCrypt` | [`Rc4Context::new`], [`Rc4Context::crypt`] |
//! | `CryptArcFourCryptBlock` | [`crypt_arc_four_crypt_block`] |
//! | `CryptMd5Context`, `CryptMd5Start`, `CryptMd5Update`, `CryptMd5Finish` | [`Md5Context::new`], [`Md5Context::update`], [`Md5Context::finish`] |
//! | `CryptMd5Generate` | [`crypt_md5_generate`] |
//! | `CRYPT_aes_context`, `CRYPT_AESSetKey`, `CRYPT_AESSetIV`, `CRYPT_AESDecrypt`, `CRYPT_AESEncrypt` | [`AesContext::new`], [`AesContext::set_key`], [`AesContext::set_iv`], [`AesContext::decrypt`], [`AesContext::encrypt`] |
//! | `CryptSha1Context`, `CryptSha1Start`, `CryptSha1Update`, `CryptSha1Finish` | [`Sha1Context::new`], [`Sha1Context::update`], [`Sha1Context::finish`] |
//! | `CryptSha2Context` with `CryptSha256Start`, `CryptSha256Update`, `CryptSha256Finish` | [`Sha256Context`] |
//! | `CryptSha2Context` with `CryptSha384Start`, `CryptSha384Update`, `CryptSha384Finish` | [`Sha384Context`] |
//! | `CryptSha2Context` with `CryptSha512Start`, `CryptSha512Update`, `CryptSha512Finish` | [`Sha512Context`] |
//! | `CryptSha1Generate`, `CryptSha256Generate`, `CryptSha384Generate`, `CryptSha512Generate` | [`crypt_sha1_generate`], [`crypt_sha256_generate`], [`crypt_sha384_generate`], [`crypt_sha512_generate`] |
//!
//! What differs from the C++ in form:
//!
//! - A digest is returned as an array of its length, where the C++ writes
//!   into a span or returns a `DataVector`. `finish` consumes the context.
//! - Where the C++ has a `CHECK` on the length of a key or of data, the AES
//!   functions return an [`AesError`].

pub mod fx_crypt;
pub mod fx_crypt_aes;
pub mod fx_crypt_sha;

#[cfg(test)]
mod fx_crypt_unittest;

pub use fx_crypt::{Md5Context, Rc4Context, crypt_arc_four_crypt_block, crypt_md5_generate};
pub use fx_crypt_aes::{AesContext, AesError};
pub use fx_crypt_sha::{
    Sha1Context, Sha256Context, Sha384Context, Sha512Context, crypt_sha1_generate,
    crypt_sha256_generate, crypt_sha384_generate, crypt_sha512_generate,
};
