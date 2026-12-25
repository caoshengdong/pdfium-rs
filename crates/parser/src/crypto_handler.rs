// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/parser/cpdf_crypto_handler.cpp,
// cpdf_crypto_handler.h

//! Decrypting the strings and streams of an encrypted document.

use std::rc::Rc;

use fdrm::{AesContext, Md5Context, Rc4Context};
use fxcrt::ByteString;
use fxcrt::binary_buffer::BinaryBuffer;

use crate::dictionary::Dictionary;
use crate::object::Object;
use crate::object_walker::ObjectWalker;
use crate::stream_acc::StreamAcc;

const CONTENTS_KEY: &str = "Contents";
const TYPE_KEY: &str = "Type";
/// `pdfium::form_fields::kFT`
const FORM_FIELDS_FT: &str = "FT";
/// `pdfium::form_fields::kSig`
const FORM_FIELDS_SIG: &str = "Sig";

/// `CPDF_CryptoHandler::Cipher`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cipher {
    /// `kNone`
    None = 0,
    /// `kRC4`
    Rc4 = 1,
    /// `kAES`
    Aes = 2,
    /// `kAES2`
    Aes2 = 3,
}

/// `AESCryptContext`
struct AesCryptContext {
    iv: bool,
    block_offset: u32,
    context: AesContext,
    block: [u8; 16],
}

/// What `DecryptStart` gives: PDFium's `void* context`.
enum DecryptContext {
    None,
    Rc4(Box<Rc4Context>),
    Aes(Box<AesCryptContext>),
}

/// `CPDF_CryptoHandler`: decrypts strings and streams with the key that the
/// security handler found.
pub struct CryptoHandler {
    key_len: usize,
    cipher: Cipher,
    encrypt_key: [u8; 32],
}

impl CryptoHandler {
    /// `CPDF_CryptoHandler::IsValidKeyLength`
    pub fn is_valid_key_length(cipher: Cipher, key_len: usize) -> bool {
        match cipher {
            Cipher::Aes => key_len == 16 || key_len == 32,
            Cipher::Aes2 => key_len == 32,
            Cipher::Rc4 => (5..=16).contains(&key_len),
            Cipher::None => true,
        }
    }

    /// `CPDF_CryptoHandler::RequiresPerObjectKeyDerivation`
    pub fn requires_per_object_key_derivation(cipher: Cipher, key_len: usize) -> bool {
        match cipher {
            Cipher::None | Cipher::Aes2 => false,
            Cipher::Rc4 => true,
            Cipher::Aes => key_len == 16,
        }
    }

    /// `CPDF_CryptoHandler::IsSignatureDictionary`
    pub fn is_signature_dictionary(dictionary: Option<&Dictionary>) -> bool {
        let Some(dictionary) = dictionary else {
            return false;
        };
        let type_obj = dictionary
            .get_direct_object_for(TYPE_KEY)
            .or_else(|| dictionary.get_direct_object_for(FORM_FIELDS_FT));
        type_obj.is_some_and(|obj| obj.get_string() == FORM_FIELDS_SIG)
    }

    /// `CPDF_CryptoHandler(Cipher cipher, pdfium::span<const uint8_t> key)`
    pub fn new(cipher: Cipher, key: &[u8]) -> Self {
        let key_len = key.len().min(32);
        let mut encrypt_key = [0u8; 32];
        if cipher != Cipher::None {
            encrypt_key[..key_len].copy_from_slice(&key[..key_len]);
        }
        CryptoHandler {
            key_len,
            cipher,
            encrypt_key,
        }
    }

    /// `CPDF_CryptoHandler::IsCipherAES`
    pub fn is_cipher_aes(&self) -> bool {
        self.cipher == Cipher::Aes
    }

    /// `CPDF_CryptoHandler::PopulateKey`: the file key followed by the low
    /// bytes of the object and generation numbers. `key` is 48 bytes and
    /// `key_len_` at most 32, so there is room.
    fn populate_key(&self, objnum: u32, gennum: u32, key: &mut [u8; 48]) {
        key[..self.key_len].copy_from_slice(&self.encrypt_key[..self.key_len]);
        key[self.key_len] = objnum as u8;
        key[self.key_len + 1] = (objnum >> 8) as u8;
        key[self.key_len + 2] = (objnum >> 16) as u8;
        key[self.key_len + 3] = gennum as u8;
        key[self.key_len + 4] = (gennum >> 8) as u8;
    }

    /// `CPDF_CryptoHandler::DecryptStart`
    fn decrypt_start(&self, objnum: u32, gennum: u32) -> Option<DecryptContext> {
        if self.cipher == Cipher::None {
            return Some(DecryptContext::None);
        }
        if self.cipher == Cipher::Aes {
            let mut context = Box::new(AesCryptContext {
                iv: true,
                block_offset: 0,
                context: AesContext::new(),
                block: [0; 16],
            });
            if !Self::requires_per_object_key_derivation(self.cipher, self.key_len) {
                context.context.set_key(&self.encrypt_key).ok()?;
                return Some(DecryptContext::Aes(context));
            }
            let mut key1 = [0u8; 48];
            self.populate_key(objnum, gennum, &mut key1);
            key1[self.key_len + 5..self.key_len + 9].copy_from_slice(b"sAlT");
            let realkey = fdrm::crypt_md5_generate(&key1[..self.key_len + 9]);
            context.context.set_key(&realkey).ok()?;
            return Some(DecryptContext::Aes(context));
        }
        // PDFium treats every other cipher as RC4 here. `kAES2` is never
        // made by the security handler.
        let mut key1 = [0u8; 48];
        self.populate_key(objnum, gennum, &mut key1);
        let mut md5 = Md5Context::new();
        md5.update(&key1[..self.key_len + 5]);
        let realkey = md5.finish();
        let realkeylen = (self.key_len + 5).min(realkey.len());
        Some(DecryptContext::Rc4(Box::new(Rc4Context::new(
            &realkey[..realkeylen],
        ))))
    }

    /// `CPDF_CryptoHandler::DecryptStream`
    fn decrypt_stream(
        &self,
        context: Option<&mut DecryptContext>,
        source: &[u8],
        dest_buf: &mut BinaryBuffer,
    ) -> bool {
        let Some(context) = context else {
            return false;
        };
        let ctx = match context {
            DecryptContext::None => {
                dest_buf.append_span(source);
                return true;
            }
            DecryptContext::Rc4(rc4) => {
                let old_size = dest_buf.get_size();
                dest_buf.append_span(source);
                if let Some(added) = dest_buf.get_mutable_span().get_mut(old_size..) {
                    rc4.crypt(added);
                }
                return true;
            }
            DecryptContext::Aes(ctx) => ctx,
        };
        let mut src_off: usize = 0;
        let mut src_left: usize = source.len();
        loop {
            let mut copy_size = 16 - ctx.block_offset as usize;
            if copy_size > src_left {
                copy_size = src_left;
            }
            let block_offset = ctx.block_offset as usize;
            ctx.block[block_offset..block_offset + copy_size]
                .copy_from_slice(&source[src_off..src_off + copy_size]);
            src_off += copy_size;
            src_left -= copy_size;
            ctx.block_offset += copy_size as u32;
            if ctx.block_offset == 16 {
                if ctx.iv {
                    ctx.context.set_iv(&ctx.block);
                    ctx.iv = false;
                    ctx.block_offset = 0;
                } else if src_off < source.len() {
                    let mut block_buf = [0u8; 16];
                    if ctx.context.decrypt(&mut block_buf, &ctx.block).is_err() {
                        return false;
                    }
                    dest_buf.append_span(&block_buf);
                    ctx.block_offset = 0;
                }
            }
            if src_left == 0 {
                break;
            }
        }
        true
    }

    /// `CPDF_CryptoHandler::DecryptFinish`
    fn decrypt_finish(&self, context: Option<DecryptContext>, dest_buf: &mut BinaryBuffer) -> bool {
        let Some(context) = context else {
            return false;
        };
        let mut ctx = match context {
            DecryptContext::None | DecryptContext::Rc4(_) => return true,
            DecryptContext::Aes(ctx) => ctx,
        };
        if ctx.block_offset == 16 {
            let mut block_buf = [0u8; 16];
            if ctx.context.decrypt(&mut block_buf, &ctx.block).is_err() {
                return false;
            }
            let padding = block_buf[15];
            if padding < 16 {
                dest_buf.append_span(&block_buf[..16 - usize::from(padding)]);
            }
        }
        true
    }

    /// `CPDF_CryptoHandler::Decrypt`
    fn decrypt(&self, objnum: u32, gennum: u32, str: &ByteString) -> ByteString {
        let mut dest_buf = BinaryBuffer::new();
        let mut context = self.decrypt_start(objnum, gennum);
        self.decrypt_stream(context.as_mut(), str.as_bytes(), &mut dest_buf);
        self.decrypt_finish(context, &mut dest_buf);
        ByteString::from(dest_buf.get_span())
    }

    /// `CPDF_CryptoHandler::DecryptGetSize`
    fn decrypt_get_size(&self, src_size: usize) -> usize {
        if self.cipher == Cipher::Aes {
            src_size.saturating_sub(16)
        } else {
            src_size
        }
    }

    /// `CPDF_CryptoHandler::DecryptObjectTree`: decrypts, in place, every
    /// string and stream in `object`, which was parsed as the indirect
    /// object whose numbers it has. The /Contents of a signature dictionary
    /// is not encrypted and is left as it is. False if there is no object.
    pub fn decrypt_object_tree(&self, object: Option<&Object>) -> bool {
        let Some(object) = object else {
            return false;
        };

        struct MayBeSignature {
            parent: Option<Rc<Dictionary>>,
            contents: Object,
        }

        let mut may_be_sign_dictionaries: Vec<MayBeSignature> = Vec::new();
        let obj_num = object.get_obj_num();
        let gen_num = object.get_gen_num();

        let mut object_to_decrypt = Some(object.clone());
        while let Some(to_decrypt) = object_to_decrypt.take() {
            let mut walker = ObjectWalker::new(to_decrypt);
            while let Some(child) = walker.get_next() {
                let parent_dict = walker.get_parent().and_then(Object::get_dict);
                if *walker.dictionary_key() == CONTENTS_KEY
                    && parent_dict.as_ref().is_some_and(|dict| {
                        dict.key_exist(TYPE_KEY) || dict.key_exist(FORM_FIELDS_FT)
                    })
                {
                    // This object may be contents of signature dictionary.
                    // But now values of 'Type' and 'FT' of dictionary keys are
                    // encrypted, and we can not check this.
                    // Temporary skip it, to prevent signature corruption.
                    // It will be decrypted on next interations, if this is not
                    // contents of signature dictionary.
                    may_be_sign_dictionaries.push(MayBeSignature {
                        parent: parent_dict,
                        contents: child,
                    });
                    walker.skip_walk_into_current_object();
                    continue;
                }
                // Strings decryption.
                if let Object::String(str) = &child {
                    str.set_string(self.decrypt(obj_num, gen_num, &str.get_string()));
                }
                // Stream decryption.
                if let Object::Stream(stream) = &child {
                    let mut stream_access = StreamAcc::new(Rc::clone(stream));
                    stream_access.load_all_data_raw();

                    if self.is_cipher_aes() && stream_access.get_size() < 16 {
                        stream.set_data(&[]);
                        continue;
                    }

                    let mut decrypted_buf = BinaryBuffer::new();
                    decrypted_buf
                        .estimate_size(self.decrypt_get_size(stream_access.get_size() as usize));

                    let mut context = self.decrypt_start(obj_num, gen_num);
                    let mut decrypt_result = self.decrypt_stream(
                        context.as_mut(),
                        stream_access.get_span(),
                        &mut decrypted_buf,
                    );
                    decrypt_result &= self.decrypt_finish(context, &mut decrypted_buf);
                    if decrypt_result {
                        stream.take_data(decrypted_buf.detach_buffer());
                    } else {
                        // Decryption failed, set the stream to empty
                        stream.set_data(&[]);
                    }
                }
            }
            // Signature dictionaries check.
            while let Some(dict_and_contents) = may_be_sign_dictionaries.pop() {
                if !Self::is_signature_dictionary(dict_and_contents.parent.as_deref()) {
                    // This is not signature dictionary. Do decrypt its contents.
                    object_to_decrypt = Some(dict_and_contents.contents);
                    break;
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    // Not in PDFium's tests: PDFium tests decryption through the encrypted
    // files of cpdf_security_handler_embeddertest.cpp (see
    // security_handler.rs). These check the parts on their own.

    use super::*;
    use crate::object::Name;
    use crate::string::String as PdfString;

    #[test]
    fn key_lengths_of_each_cipher() {
        assert!(CryptoHandler::is_valid_key_length(Cipher::None, 0));
        assert!(CryptoHandler::is_valid_key_length(Cipher::Rc4, 5));
        assert!(CryptoHandler::is_valid_key_length(Cipher::Rc4, 16));
        assert!(!CryptoHandler::is_valid_key_length(Cipher::Rc4, 4));
        assert!(!CryptoHandler::is_valid_key_length(Cipher::Rc4, 17));
        assert!(CryptoHandler::is_valid_key_length(Cipher::Aes, 16));
        assert!(CryptoHandler::is_valid_key_length(Cipher::Aes, 32));
        assert!(!CryptoHandler::is_valid_key_length(Cipher::Aes, 24));
        assert!(CryptoHandler::is_valid_key_length(Cipher::Aes2, 32));
        assert!(!CryptoHandler::is_valid_key_length(Cipher::Aes2, 16));

        assert!(CryptoHandler::requires_per_object_key_derivation(
            Cipher::Rc4,
            5
        ));
        assert!(CryptoHandler::requires_per_object_key_derivation(
            Cipher::Aes,
            16
        ));
        assert!(!CryptoHandler::requires_per_object_key_derivation(
            Cipher::Aes,
            32
        ));
        assert!(!CryptoHandler::requires_per_object_key_derivation(
            Cipher::None,
            0
        ));
    }

    #[test]
    fn rc4_strings_are_decrypted_in_place_and_signature_contents_kept() {
        let handler = CryptoHandler::new(Cipher::Rc4, b"12345");
        // RC4 is its own inverse, so "decrypting" twice gives the text back.
        let dict = Dictionary::new();
        dict.set_for("A", PdfString::new("hello".into()));
        let sig = Dictionary::new();
        sig.set_for("Type", Name::new("Sig"));
        sig.set_for("Contents", PdfString::new("signature".into()));
        dict.set_for("S", sig.clone());
        let other = Dictionary::new();
        other.set_for("Type", Name::new("Other"));
        other.set_for("Contents", PdfString::new("text".into()));
        dict.set_for("T", other.clone());
        let object = Object::from(&dict);
        object.set_obj_num(7);

        assert!(handler.decrypt_object_tree(Some(&object)));
        assert_ne!(dict.get_byte_string_for("A"), "hello");
        assert_eq!(sig.get_byte_string_for("Contents"), "signature");
        assert_ne!(other.get_byte_string_for("Contents"), "text");

        assert!(handler.decrypt_object_tree(Some(&object)));
        assert_eq!(dict.get_byte_string_for("A"), "hello");
        assert_eq!(sig.get_byte_string_for("Contents"), "signature");
        assert_eq!(other.get_byte_string_for("Contents"), "text");

        assert!(!handler.decrypt_object_tree(None));
    }

    #[test]
    fn aes_string_shorter_than_two_blocks_is_empty() {
        let handler = CryptoHandler::new(Cipher::Aes, &[1u8; 16]);
        assert_eq!(handler.decrypt(1, 0, &"short".into()), "");
        // Only an initialisation vector: nothing to decrypt.
        assert_eq!(handler.decrypt(1, 0, &ByteString::from(&[0u8; 16][..])), "");
    }
}
