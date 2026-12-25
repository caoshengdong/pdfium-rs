// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/parser/cpdf_security_handler.cpp,
// cpdf_security_handler.h

//! The standard security handler: checking a password against the
//! encryption dictionary and finding the file's key.

use std::rc::Rc;

use fdrm::{
    AesContext, Md5Context, Sha256Context, crypt_arc_four_crypt_block, crypt_md5_generate,
    crypt_sha256_generate, crypt_sha384_generate, crypt_sha512_generate,
};
use fxcrt::ByteString;
use fxcrt::widestring;

use crate::array::Array;
use crate::crypto_handler::{Cipher, CryptoHandler};
use crate::dictionary::Dictionary;

const DEFAULT_PASSCODE: [u8; 32] = [
    0x28, 0xbf, 0x4e, 0x5e, 0x4e, 0x75, 0x8a, 0x41, 0x64, 0x00, 0x4e, 0x56, 0xff, 0xfa, 0x01, 0x08,
    0x2e, 0x2e, 0x00, 0xb6, 0xd0, 0x68, 0x3e, 0x80, 0x2f, 0x0c, 0xa9, 0xfe, 0x64, 0x53, 0x69, 0x7a,
];

/// `GetPassCode`: the password, cut or padded with the default passcode to
/// 32 bytes.
fn get_pass_code(password: &ByteString) -> [u8; 32] {
    let mut output = [0u8; 32];
    let password = password.as_bytes();
    let len = password.len().min(output.len());
    output[..len].copy_from_slice(&password[..len]);
    output[len..].copy_from_slice(&DEFAULT_PASSCODE[..32 - len]);
    output
}

/// `CalcEncryptKey`
fn calc_encrypt_key(
    encrypt: &Dictionary,
    password: &ByteString,
    key: &mut [u8],
    ignore_metadata: bool,
    file_id: &ByteString,
) {
    key.fill(0);

    let passcode = get_pass_code(password);
    let mut md5 = Md5Context::new();
    md5.update(&passcode);

    let okey = encrypt.get_byte_string_for("O");
    md5.update(okey.as_bytes());

    let perm = encrypt.get_integer_for("P") as u32;
    md5.update(&perm.to_le_bytes());
    if !file_id.is_empty() {
        md5.update(file_id.as_bytes());
    }

    let is_revision_3_or_greater = encrypt.get_integer_for("R") >= 3;
    if !ignore_metadata
        && is_revision_3_or_greater
        && !encrypt.get_boolean_for("EncryptMetadata", true)
    {
        const TAG: u32 = 0xFFFF_FFFF;
        md5.update(&TAG.to_le_bytes());
    }

    let mut digest = md5.finish();
    let copy_len = key.len().min(digest.len());
    if is_revision_3_or_greater {
        for _ in 0..50 {
            digest = crypt_md5_generate(&digest[..copy_len]);
        }
    }
    key[..copy_len].copy_from_slice(&digest[..copy_len]);
}

/// `BigOrder64BitsMod3`: the first 16 bytes, as a big-endian number, modulo 3.
fn big_order_64_bits_mod_3(data: &[u8]) -> u32 {
    let mut ret: u64 = 0;
    for chunk in data.as_chunks::<4>().0.iter().take(4) {
        ret <<= 32;
        ret |= u64::from(u32::from_be_bytes(*chunk));
        ret %= 3;
    }
    ret as u32
}

/// `Revision6_Hash`: the hash of ISO 32000-2, algorithm 2.B.
fn revision6_hash(password: &ByteString, salt: &[u8], vector: Option<&[u8]>) -> [u8; 32] {
    let mut sha = Sha256Context::new();
    sha.update(password.as_bytes());
    sha.update(salt);
    if let Some(vector) = vector {
        sha.update(vector);
    }
    let digest = sha.finish();

    let mut input: Vec<u8> = digest.to_vec();
    let mut i: i32 = 0;
    let mut block_size: usize = 32;
    let mut aes = AesContext::new();
    let password_span = password.as_bytes();
    loop {
        let mut round_size = password_span.len() + block_size;
        if let Some(vector) = vector {
            round_size += vector.len();
        }
        let mut encrypted_output = vec![0u8; round_size * 64];
        let mut content: Vec<u8> = Vec::with_capacity(encrypted_output.len());
        for _ in 0..64 {
            content.extend_from_slice(password_span);
            content.extend_from_slice(&input[..block_size]);
            if let Some(vector) = vector {
                content.extend_from_slice(vector);
            }
        }
        let mut iv = [0u8; 16];
        iv.copy_from_slice(&input[16..32]);
        // The key is 16 bytes and the content a multiple of 16 bytes, so
        // neither call can fail.
        let _ = aes.set_key(&input[..16]);
        aes.set_iv(&iv);
        let _ = aes.encrypt(&mut encrypted_output, &content);

        match big_order_64_bits_mod_3(&encrypted_output) {
            0 => {
                block_size = 32;
                input = crypt_sha256_generate(&encrypted_output).to_vec();
            }
            1 => {
                block_size = 48;
                input = crypt_sha384_generate(&encrypted_output).to_vec();
            }
            _ => {
                block_size = 64;
                input = crypt_sha512_generate(&encrypted_output).to_vec();
            }
        }
        i += 1;
        let last = i32::from(encrypted_output.last().copied().unwrap_or(0));
        if !(i < 64 || i - 32 < last) {
            break;
        }
    }
    let mut hash = [0u8; 32];
    hash.copy_from_slice(&input[..32]);
    hash
}

/// `LoadCryptInfo`: the cipher and the key length in bytes that the
/// encryption dictionary asks for with the crypt filter `name`.
fn load_crypt_info(encrypt_dict: &Dictionary, name: &ByteString) -> Option<(Cipher, usize)> {
    let version = encrypt_dict.get_integer_for("V");
    let mut cipher = Cipher::Rc4;
    let mut keylen: i32 = 0;
    if version >= 4 {
        let crypt_filters = encrypt_dict.get_dict_for("CF")?;

        if *name == "Identity" {
            cipher = Cipher::None;
        } else {
            let def_filter = crypt_filters.get_dict_for(name)?;

            let mut n_key_bits: i32;
            if version == 4 {
                n_key_bits = def_filter.get_integer_for_or("Length", 0);
                if n_key_bits == 0 {
                    n_key_bits = encrypt_dict.get_integer_for_or("Length", 128);
                }
            } else {
                n_key_bits = encrypt_dict.get_integer_for_or("Length", 256);
            }
            if n_key_bits < 0 {
                return None;
            }

            if n_key_bits < 40 {
                n_key_bits *= 8;
            }
            keylen = n_key_bits / 8;
            let cipher_name = def_filter.get_byte_string_for("CFM");
            if cipher_name == "AESV2" || cipher_name == "AESV3" {
                cipher = Cipher::Aes;
            }
        }
    } else {
        keylen = if version > 1 {
            encrypt_dict.get_integer_for_or("Length", 40) / 8
        } else {
            5
        };
    }

    if !(0..=32).contains(&keylen) {
        return None;
    }
    let keylen = keylen as usize;
    if !CryptoHandler::is_valid_key_length(cipher, keylen) {
        return None;
    }
    Some((cipher, keylen))
}

/// `CPDF_SecurityHandler::PasswordEncodingConversion`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PasswordEncodingConversion {
    Unknown,
    None,
    Latin1ToUtf8,
    Utf8ToLatin1,
}

/// `CPDF_SecurityHandler`: the standard security handler, revisions 2 to 6.
pub struct SecurityHandler {
    owner_unlocked: bool,
    version: i32,
    revision: i32,
    permissions: u32,
    key_len: usize,
    cipher: Cipher,
    password_encoding_conversion: PasswordEncodingConversion,
    file_id: ByteString,
    encrypt_dict: Option<Rc<Dictionary>>,
    crypto_handler: Option<Box<CryptoHandler>>,
    encrypt_key: [u8; 32],
}

impl Default for SecurityHandler {
    fn default() -> Self {
        Self::new()
    }
}

impl SecurityHandler {
    /// `CPDF_SecurityHandler()`
    pub fn new() -> Self {
        SecurityHandler {
            owner_unlocked: false,
            version: 0,
            revision: 0,
            permissions: 0,
            key_len: 0,
            cipher: Cipher::None,
            password_encoding_conversion: PasswordEncodingConversion::Unknown,
            file_id: ByteString::new(),
            encrypt_dict: None,
            crypto_handler: None,
            encrypt_key: [0; 32],
        }
    }

    /// `CPDF_SecurityHandler::OnInit`: reads the encryption dictionary and
    /// checks the password, as the owner's and then as the user's. False if
    /// the dictionary cannot be used or the password is wrong.
    pub fn on_init(
        &mut self,
        encrypt_dict: &Rc<Dictionary>,
        id_array: Option<Rc<Array>>,
        password: &ByteString,
    ) -> bool {
        match id_array {
            Some(id_array) => self.file_id = id_array.get_byte_string_at(0),
            None => self.file_id.clear(),
        }
        if !self.load_dict(encrypt_dict) {
            return false;
        }
        if self.cipher == Cipher::None {
            return true;
        }
        if !self.check_security(password) {
            return false;
        }
        self.init_crypto_handler();
        true
    }

    /// `CPDF_SecurityHandler::CheckSecurity`
    fn check_security(&mut self, password: &ByteString) -> bool {
        if !password.is_empty() && self.check_password(password, true) {
            self.owner_unlocked = true;
            return true;
        }
        self.check_password(password, false)
    }

    /// `CPDF_SecurityHandler::GetPermissions`: when `get_owner_perms` is
    /// true, returns full permissions if unlocked by owner.
    pub fn get_permissions(&self, get_owner_perms: bool) -> u32 {
        let mut permission = if self.owner_unlocked && get_owner_perms {
            0xFFFF_FFFF
        } else {
            self.permissions
        };
        if self
            .encrypt_dict
            .as_ref()
            .is_some_and(|dict| dict.get_byte_string_for("Filter") == "Standard")
        {
            // See PDF Reference 1.7, page 123, table 3.20.
            permission &= 0xFFFF_FFFC;
            permission |= 0xFFFF_F0C0;
        }
        permission
    }

    /// `CPDF_SecurityHandler::LoadDict`
    fn load_dict(&mut self, encrypt_dict: &Rc<Dictionary>) -> bool {
        self.encrypt_dict = Some(Rc::clone(encrypt_dict));
        self.version = encrypt_dict.get_integer_for("V");
        self.revision = encrypt_dict.get_integer_for("R");
        self.permissions = encrypt_dict.get_integer_for_or("P", -1) as u32;
        let info = if self.version < 4 {
            load_crypt_info(encrypt_dict, &ByteString::new())
        } else {
            let stmf_name = encrypt_dict.get_byte_string_for("StmF");
            let strf_name = encrypt_dict.get_byte_string_for("StrF");
            if stmf_name != strf_name {
                return false;
            }
            load_crypt_info(encrypt_dict, &strf_name)
        };
        // `LoadCryptInfo` sets the cipher to RC4 and the key length to 0
        // before it can fail.
        match info {
            Some((cipher, key_len)) => {
                self.cipher = cipher;
                self.key_len = key_len;
                true
            }
            None => {
                self.cipher = Cipher::Rc4;
                self.key_len = 0;
                false
            }
        }
    }

    /// `CPDF_SecurityHandler::AES256_CheckPassword`
    fn aes256_check_password(&mut self, password: &ByteString, owner: bool) -> bool {
        let Some(encrypt_dict) = self.encrypt_dict.clone() else {
            return false;
        };
        let okey = encrypt_dict.get_byte_string_for("O");
        if okey.get_length() < 48 {
            return false;
        }
        let ukey = encrypt_dict.get_byte_string_for("U");
        if ukey.get_length() < 48 {
            return false;
        }

        let (pkey, maybe_skey): (&[u8], Option<&[u8]>) = if owner {
            (okey.as_bytes(), Some(&ukey.as_bytes()[..48]))
        } else {
            (ukey.as_bytes(), None)
        };

        let revision = self.revision;
        let hash = |salt: &[u8]| -> [u8; 32] {
            if revision >= 6 {
                revision6_hash(password, salt, maybe_skey)
            } else {
                let mut sha = Sha256Context::new();
                sha.update(password.as_bytes());
                sha.update(salt);
                if let Some(skey) = maybe_skey {
                    sha.update(skey);
                }
                sha.finish()
            }
        };

        let digest = hash(&pkey[32..40]);
        if digest[..] != pkey[..32] {
            return false;
        }
        let digest = hash(&pkey[40..48]);

        let ekey = encrypt_dict.get_byte_string_for(if owner { "OE" } else { "UE" });
        if ekey.get_length() < 32 {
            return false;
        }

        // The keys are 32 bytes and the data whole blocks, so the calls
        // cannot fail.
        let mut aes = AesContext::new();
        let _ = aes.set_key(&digest);
        let iv = [0u8; 16];
        aes.set_iv(&iv);
        let _ = aes.decrypt(&mut self.encrypt_key, &ekey.as_bytes()[..32]);
        let _ = aes.set_key(&self.encrypt_key);
        aes.set_iv(&iv);
        let perms = encrypt_dict.get_byte_string_for("Perms");
        if perms.is_empty() {
            return false;
        }

        let mut perms_buf = [0u8; 16];
        let copy_len = perms_buf.len().min(perms.get_length());
        perms_buf[..copy_len].copy_from_slice(&perms.as_bytes()[..copy_len]);
        let mut buf = [0u8; 16];
        let _ = aes.decrypt(&mut buf, &perms_buf);
        if buf[9] != b'a' || buf[10] != b'd' || buf[11] != b'b' {
            return false;
        }

        if u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) != self.permissions {
            return false;
        }

        // Relax this check as there appear to be some non-conforming documents
        // in the wild. The value in the buffer is the truth; if it requires us
        // to encrypt metadata, but the dictionary says otherwise, then we may
        // have a tampered doc.  Otherwise, give it a pass.
        buf[8] == b'F' || self.is_metadata_encrypted()
    }

    /// `CPDF_SecurityHandler::CheckPassword`: checks the password as it is
    /// and, if it is not ASCII, in the other encoding (UTF-8 for revisions 5
    /// and 6, Latin-1 before).
    fn check_password(&mut self, password: &ByteString, owner: bool) -> bool {
        if self.check_password_impl(password, owner) {
            self.password_encoding_conversion = PasswordEncodingConversion::None;
            return true;
        }

        let password_view = password.as_bytes();
        if password_view.is_ascii() {
            return false;
        }

        if self.revision >= 5 {
            let utf8_password = widestring::to_utf8(&widestring::from_latin1(password_view));
            if !self.check_password_impl(&utf8_password, owner) {
                return false;
            }
            self.password_encoding_conversion = PasswordEncodingConversion::Latin1ToUtf8;
            return true;
        }

        let latin1_password = widestring::to_latin1(&widestring::from_utf8(password_view));
        if !self.check_password_impl(&latin1_password, owner) {
            return false;
        }
        self.password_encoding_conversion = PasswordEncodingConversion::Utf8ToLatin1;
        true
    }

    /// `CPDF_SecurityHandler::CheckPasswordImpl`
    fn check_password_impl(&mut self, password: &ByteString, owner: bool) -> bool {
        if self.revision >= 5 {
            return self.aes256_check_password(password, owner);
        }
        if owner {
            return self.check_owner_password(password);
        }
        self.check_user_password(password, false) || self.check_user_password(password, true)
    }

    /// `CPDF_SecurityHandler::CheckUserPassword`
    fn check_user_password(&mut self, password: &ByteString, ignore_encrypt_meta: bool) -> bool {
        let Some(encrypt_dict) = self.encrypt_dict.clone() else {
            return false;
        };
        let key_len = self.key_len;
        calc_encrypt_key(
            &encrypt_dict,
            password,
            &mut self.encrypt_key[..key_len],
            ignore_encrypt_meta,
            &self.file_id,
        );
        let ukey = encrypt_dict.get_byte_string_for("U");
        if ukey.get_length() < 16 {
            return false;
        }

        if self.revision == 2 {
            let mut ukeybuf = DEFAULT_PASSCODE;
            crypt_arc_four_crypt_block(&mut ukeybuf, &self.encrypt_key[..key_len]);
            return ukey.as_bytes()[..16] == ukeybuf[..16];
        }

        let mut test = [0u8; 32];
        let mut tmpkey = [0u8; 32];
        let copy_len = test.len().min(ukey.get_length());
        test[..copy_len].copy_from_slice(&ukey.as_bytes()[..copy_len]);
        for i in (0..=19u8).rev() {
            for j in 0..key_len {
                tmpkey[j] = self.encrypt_key[j] ^ i;
            }
            crypt_arc_four_crypt_block(&mut test, &tmpkey[..key_len]);
        }
        let mut md5 = Md5Context::new();
        md5.update(&DEFAULT_PASSCODE);
        if !self.file_id.is_empty() {
            md5.update(self.file_id.as_bytes());
        }
        let ukeybuf = md5.finish();
        test[..16] == ukeybuf
    }

    /// `CPDF_SecurityHandler::GetUserPassword`: the user password that the
    /// owner password encrypts in /O.
    fn get_user_password(&self, owner_password: &ByteString) -> ByteString {
        const REQUIRED_OKEY_LENGTH: usize = 32;
        let Some(encrypt_dict) = &self.encrypt_dict else {
            return ByteString::new();
        };
        let okey = encrypt_dict.get_byte_string_for("O");
        if okey.get_length() < REQUIRED_OKEY_LENGTH {
            return ByteString::new();
        }

        let passcode = get_pass_code(owner_password);
        let mut digest = crypt_md5_generate(&passcode);
        if self.revision >= 3 {
            for _ in 0..50 {
                digest = crypt_md5_generate(&digest);
            }
        }
        let key_len = self.key_len;
        let mut enckey = [0u8; 32];
        let mut okeybuf = [0u8; REQUIRED_OKEY_LENGTH];
        let copy_len = key_len.min(digest.len());

        enckey[..copy_len].copy_from_slice(&digest[..copy_len]);
        okeybuf.copy_from_slice(&okey.as_bytes()[..REQUIRED_OKEY_LENGTH]);
        if self.revision == 2 {
            crypt_arc_four_crypt_block(&mut okeybuf, &enckey[..key_len]);
        } else {
            for i in (0..=19u8).rev() {
                let mut tempkey = [0u8; 32];
                for j in 0..key_len {
                    tempkey[j] = enckey[j] ^ i;
                }
                crypt_arc_four_crypt_block(&mut okeybuf, &tempkey[..key_len]);
            }
        }
        let mut len = REQUIRED_OKEY_LENGTH;
        while len > 0 && DEFAULT_PASSCODE[len - 1] == okeybuf[len - 1] {
            len -= 1;
        }
        ByteString::from(&okeybuf[..len])
    }

    /// `CPDF_SecurityHandler::CheckOwnerPassword`
    fn check_owner_password(&mut self, password: &ByteString) -> bool {
        let user_pass = self.get_user_password(password);
        self.check_user_password(&user_pass, false) || self.check_user_password(&user_pass, true)
    }

    /// `CPDF_SecurityHandler::IsMetadataEncrypted`
    pub fn is_metadata_encrypted(&self) -> bool {
        self.encrypt_dict
            .as_ref()
            .is_none_or(|dict| dict.get_boolean_for("EncryptMetadata", true))
    }

    /// `CPDF_SecurityHandler::GetCryptoHandler`: none before a password was
    /// accepted, and none when the crypt filter is Identity.
    pub fn get_crypto_handler(&self) -> Option<&CryptoHandler> {
        self.crypto_handler.as_deref()
    }

    /// `CPDF_SecurityHandler::GetEncodedPassword`: takes `password` and
    /// encodes it, if necessary, based on the password encoding conversion
    /// that the accepted password needed. Before a password was accepted
    /// (where PDFium does not allow the call) the password is returned as it
    /// is.
    pub fn get_encoded_password(&self, password: &[u8]) -> ByteString {
        match self.password_encoding_conversion {
            PasswordEncodingConversion::None | PasswordEncodingConversion::Unknown => {
                ByteString::from(password)
            }
            PasswordEncodingConversion::Latin1ToUtf8 => {
                widestring::to_utf8(&widestring::from_latin1(password))
            }
            PasswordEncodingConversion::Utf8ToLatin1 => {
                widestring::to_latin1(&widestring::from_utf8(password))
            }
        }
    }

    /// The /R of the encryption dictionary: what `FPDF_GetSecurityHandlerRevision`
    /// reads.
    pub fn get_revision(&self) -> i32 {
        self.revision
    }

    /// `CPDF_SecurityHandler::InitCryptoHandler`
    fn init_crypto_handler(&mut self) {
        self.crypto_handler = Some(Box::new(CryptoHandler::new(
            self.cipher,
            &self.encrypt_key[..self.key_len],
        )));
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium:
    // core/fpdfapi/parser/cpdf_security_handler_embeddertest.cpp.
    //
    // The tests of PDFium render the page that they open and compare it
    // with the page of hello_world.pdf; here the decrypted content of the
    // page is compared with the content of that file. What the tests do
    // after opening the file, which is saving it again with other
    // passwords, is left out: there is no writer.

    use super::*;
    use crate::parser::ParseError;
    use crate::test_support::{open_document, open_document_with_password, page_content};

    const AGE_UTF8: &[u8] = b"\xc3\xa2ge";
    const AGE_LATIN1: &[u8] = b"\xe2ge";
    const HOTEL_UTF8: &[u8] = b"h\xc3\xb4tel";
    const HOTEL_LATIN1: &[u8] = b"h\xf4tel";

    /// `FPDF_GetDocPermissions`
    fn get_doc_permissions(doc: &crate::Document) -> u32 {
        doc.get_user_permissions(/*get_owner_perms=*/ true)
    }

    /// `FPDF_GetDocUserPermissions`
    fn get_doc_user_permissions(doc: &crate::Document) -> u32 {
        doc.get_user_permissions(/*get_owner_perms=*/ false)
    }

    /// `FPDF_GetSecurityHandlerRevision`
    fn get_security_handler_revision(doc: &crate::Document) -> i32 {
        doc.get_parser()
            .and_then(|parser| parser.get_encrypt_dict())
            .map_or(-1, |dict| dict.get_integer_for("R"))
    }

    /// The content of the page of the encrypted_hello_world files.
    const HELLO_WORLD_CONTENT: &str = "BT\n20 50 Td\n/F1 12 Tf\n(Hello, world!) Tj\n0 50 Td\n/F2 16 Tf\n(Goodbye, world!) Tj\nET\n";

    /// `OpenAndVerifyHelloWorldDocumentWithPassword`: PDFium renders the
    /// page and compares it with the "hello_world" expectation; here the
    /// decrypted content has to show the two lines of that page.
    fn open_and_verify_hello_world_document_with_password(
        filename: &str,
        password: &[u8],
    ) -> Rc<crate::Document> {
        let doc = open_document_with_password(filename, password).unwrap();
        let content = page_content(&doc, 0).unwrap();
        let content = String::from_utf8(content).unwrap();
        let hello = content.find("(Hello, world!)").unwrap();
        let goodbye = content.find("(Goodbye, world!)").unwrap();
        assert!(hello < goodbye, "{content}");
        doc
    }

    #[test]
    fn cpdf_security_handler_embedder_test_unencrypted() {
        let doc = open_document("about_blank.pdf").unwrap();
        assert_eq!(get_doc_permissions(&doc), 0xFFFFFFFF);
        assert_eq!(get_doc_user_permissions(&doc), 0xFFFFFFFF);
    }

    #[test]
    fn cpdf_security_handler_embedder_test_unencrypted_with_password() {
        let doc = open_document_with_password("about_blank.pdf", b"foobar").unwrap();
        assert_eq!(get_doc_permissions(&doc), 0xFFFFFFFF);
        assert_eq!(get_doc_user_permissions(&doc), 0xFFFFFFFF);
    }

    #[test]
    fn cpdf_security_handler_embedder_test_no_password() {
        assert_eq!(
            open_document("encrypted.pdf").err(),
            Some(ParseError::Password)
        );
    }

    #[test]
    fn cpdf_security_handler_embedder_test_bad_password() {
        assert_eq!(
            open_document_with_password("encrypted.pdf", b"tiger").err(),
            Some(ParseError::Password)
        );
    }

    #[test]
    fn cpdf_security_handler_embedder_test_user_password() {
        let doc = open_document_with_password("encrypted.pdf", b"1234").unwrap();
        assert_eq!(get_doc_permissions(&doc), 0xFFFFF2C0);
        assert_eq!(get_doc_user_permissions(&doc), 0xFFFFF2C0);
        // Not in PDFium's test: the page can be read.
        assert_eq!(doc.get_page_count(), 1);
        assert!(!page_content(&doc, 0).unwrap().is_empty());
    }

    #[test]
    fn cpdf_security_handler_embedder_test_owner_password() {
        let doc = open_document_with_password("encrypted.pdf", b"5678").unwrap();
        assert_eq!(get_doc_permissions(&doc), 0xFFFFFFFC);
        assert_eq!(get_doc_user_permissions(&doc), 0xFFFFF2C0);
    }

    #[test]
    fn cpdf_security_handler_embedder_test_no_password_version5() {
        assert_eq!(
            open_document("bug_644.pdf").err(),
            Some(ParseError::Password)
        );
    }

    #[test]
    fn cpdf_security_handler_embedder_test_bad_password_version5() {
        assert_eq!(
            open_document_with_password("bug_644.pdf", b"tiger").err(),
            Some(ParseError::Password)
        );
    }

    #[test]
    fn cpdf_security_handler_embedder_test_owner_password_version5() {
        let doc = open_document_with_password("bug_644.pdf", b"a").unwrap();
        assert_eq!(get_doc_permissions(&doc), 0xFFFFFFFC);
    }

    #[test]
    fn cpdf_security_handler_embedder_test_user_password_version5() {
        let doc = open_document_with_password("bug_644.pdf", b"b").unwrap();
        assert_eq!(get_doc_permissions(&doc), 0xFFFFFFFC);
    }

    #[test]
    fn cpdf_security_handler_embedder_test_bad_okey_version2() {
        assert!(
            open_document_with_password("encrypted_hello_world_r2_bad_okey.pdf", b"a").is_err()
        );
    }

    #[test]
    fn cpdf_security_handler_embedder_test_bad_okey_version3() {
        assert!(
            open_document_with_password("encrypted_hello_world_r3_bad_okey.pdf", b"a").is_err()
        );
    }

    /// The opening part of the sixteen `OwnerPasswordVersionN...` and
    /// `UserPasswordVersionN...` tests.
    fn check_password(filename: &str, password: &[u8], revision: i32, owner: bool) {
        let doc = open_and_verify_hello_world_document_with_password(filename, password);
        assert_eq!(get_security_handler_revision(&doc), revision);
        // Not in PDFium's tests: the whole content, which is that of
        // hello_world.pdf, and a string that was encrypted.
        let content = page_content(&doc, 0).unwrap();
        assert_eq!(String::from_utf8_lossy(&content), HELLO_WORLD_CONTENT);
        let hello_world = page_content(&open_document("hello_world.pdf").unwrap(), 0).unwrap();
        assert_eq!(
            String::from_utf8_lossy(&hello_world).trim_end(),
            HELLO_WORLD_CONTENT.trim_end()
        );
        let page = doc.get_page_dictionary(0).unwrap();
        let fonts = crate::get_page_attr(&page, "Resources")
            .and_then(|resources| resources.get_dict())
            .and_then(|resources| resources.get_dict_for("Font"))
            .unwrap();
        assert_eq!(
            fonts.get_dict_for("F1").unwrap().get_name_for("BaseFont"),
            "Times-Roman"
        );
        // The owner has every permission (but the two reserved bits).
        if owner {
            assert_eq!(get_doc_permissions(&doc), 0xFFFFFFFC);
        }
        // The password as the file wants it: Latin-1 up to revision 4,
        // UTF-8 from revision 5.
        let encoded = doc.get_parser().unwrap().get_encoded_password();
        let expected: &[u8] = match (owner, revision >= 5) {
            (true, true) => AGE_UTF8,
            (true, false) => AGE_LATIN1,
            (false, true) => HOTEL_UTF8,
            (false, false) => HOTEL_LATIN1,
        };
        assert_eq!(encoded.as_bytes(), expected);
    }

    #[test]
    fn cpdf_security_handler_embedder_test_owner_password_version2_utf8() {
        // The password is "age", where the 'a' has a circumflex. Encoding the
        // password as UTF-8 works.
        check_password("encrypted_hello_world_r2.pdf", AGE_UTF8, 2, true);
    }

    #[test]
    fn cpdf_security_handler_embedder_test_owner_password_version2_latin1() {
        // The same password encoded as Latin-1 also works at revision 2.
        check_password("encrypted_hello_world_r2.pdf", AGE_LATIN1, 2, true);
    }

    #[test]
    fn cpdf_security_handler_embedder_test_owner_password_version3_utf8() {
        check_password("encrypted_hello_world_r3.pdf", AGE_UTF8, 3, true);
    }

    #[test]
    fn cpdf_security_handler_embedder_test_owner_password_version3_latin1() {
        check_password("encrypted_hello_world_r3.pdf", AGE_LATIN1, 3, true);
    }

    #[test]
    fn cpdf_security_handler_embedder_test_owner_password_version5_utf8() {
        check_password("encrypted_hello_world_r5.pdf", AGE_UTF8, 5, true);
    }

    #[test]
    fn cpdf_security_handler_embedder_test_owner_password_version5_latin1() {
        check_password("encrypted_hello_world_r5.pdf", AGE_LATIN1, 5, true);
    }

    #[test]
    fn cpdf_security_handler_embedder_test_owner_password_version6_utf8() {
        check_password("encrypted_hello_world_r6.pdf", AGE_UTF8, 6, true);
    }

    #[test]
    fn cpdf_security_handler_embedder_test_owner_password_version6_latin1() {
        check_password("encrypted_hello_world_r6.pdf", AGE_LATIN1, 6, true);
    }

    #[test]
    fn cpdf_security_handler_embedder_test_user_password_version2_utf8() {
        // The password is "hotel", where the 'o' has a circumflex. Encoding the
        // password as UTF-8 works.
        check_password("encrypted_hello_world_r2.pdf", HOTEL_UTF8, 2, false);
    }

    #[test]
    fn cpdf_security_handler_embedder_test_user_password_version2_latin1() {
        // The same password encoded as Latin-1 also works at revision 2.
        check_password("encrypted_hello_world_r2.pdf", HOTEL_LATIN1, 2, false);
    }

    #[test]
    fn cpdf_security_handler_embedder_test_user_password_version3_utf8() {
        check_password("encrypted_hello_world_r3.pdf", HOTEL_UTF8, 3, false);
    }

    #[test]
    fn cpdf_security_handler_embedder_test_user_password_version3_latin1() {
        check_password("encrypted_hello_world_r3.pdf", HOTEL_LATIN1, 3, false);
    }

    #[test]
    fn cpdf_security_handler_embedder_test_user_password_version5_utf8() {
        check_password("encrypted_hello_world_r5.pdf", HOTEL_UTF8, 5, false);
    }

    #[test]
    fn cpdf_security_handler_embedder_test_user_password_version5_latin1() {
        check_password("encrypted_hello_world_r5.pdf", HOTEL_LATIN1, 5, false);
    }

    #[test]
    fn cpdf_security_handler_embedder_test_user_password_version6_utf8() {
        check_password("encrypted_hello_world_r6.pdf", HOTEL_UTF8, 6, false);
    }

    #[test]
    fn cpdf_security_handler_embedder_test_user_password_version6_latin1() {
        check_password("encrypted_hello_world_r6.pdf", HOTEL_LATIN1, 6, false);
    }

    #[test]
    fn cpdf_security_handler_embedder_test_bug_1124998() {
        open_and_verify_hello_world_document_with_password("bug_1124998.pdf", b"test");
    }

    #[test]
    fn cpdf_security_handler_embedder_test_bug_424613308() {
        assert!(open_document("bug_424613308.pdf").is_err());
    }

    #[test]
    fn cpdf_security_handler_embedder_test_bug_585348292() {
        assert!(open_document("bug_585348292.pdf").is_err());
    }

    // The tests below are not in PDFium's tests.

    #[test]
    fn hello_world_files_without_or_with_a_wrong_password() {
        for filename in [
            "encrypted_hello_world_r2.pdf",
            "encrypted_hello_world_r3.pdf",
            "encrypted_hello_world_r5.pdf",
            "encrypted_hello_world_r6.pdf",
        ] {
            assert_eq!(
                open_document(filename).err(),
                Some(ParseError::Password),
                "{filename}"
            );
            for password in [&b"age"[..], b"hotel", b"\xe2g\xe9", b"tiger"] {
                assert_eq!(
                    open_document_with_password(filename, password).err(),
                    Some(ParseError::Password),
                    "{filename} {password:?}"
                );
            }
        }
    }

    #[test]
    fn a_security_handler_other_than_standard_is_a_handler_error() {
        use crate::Document;
        use fxcrt::stream::ReadOnlySpanStream;

        let mut file = Vec::new();
        file.extend_from_slice(b"%PDF-1.7\n");
        let mut offsets = Vec::new();
        for object in [
            &b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n"[..],
            b"2 0 obj\n<< /Type /Pages /Count 1 /Kids [3 0 R] >>\nendobj\n",
            b"3 0 obj\n<< /Type /Page /Parent 2 0 R >>\nendobj\n",
            b"4 0 obj\n<< /Filter /Other /V 1 /R 2 >>\nendobj\n",
        ] {
            offsets.push(file.len());
            file.extend_from_slice(object);
        }
        let xref = file.len();
        file.extend_from_slice(b"xref\n0 5\n0000000000 65535 f \n");
        for offset in offsets {
            file.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        file.extend_from_slice(
            format!(
                "trailer\n<< /Size 5 /Root 1 0 R /Encrypt 4 0 R >>\nstartxref\n{xref}\n%%EOF\n"
            )
            .as_bytes(),
        );

        let doc = Document::new(None, None);
        assert_eq!(
            doc.load_doc(Rc::new(ReadOnlySpanStream::new(file)), &"".into()),
            Err(ParseError::Handler)
        );
    }

    #[test]
    fn revision_6_hash_of_the_r6_file() {
        // The hash of the user password with the validation salt is the
        // start of /U.
        let doc = open_document_with_password("encrypted_hello_world_r6.pdf", HOTEL_UTF8).unwrap();
        let encrypt = doc.get_parser().unwrap().get_encrypt_dict().unwrap();
        let ukey = encrypt.get_byte_string_for("U");
        let hash = revision6_hash(
            &ByteString::from(HOTEL_UTF8),
            &ukey.as_bytes()[32..40],
            None,
        );
        assert_eq!(hash[..], ukey.as_bytes()[..32]);
        assert!(
            doc.get_parser()
                .unwrap()
                .get_security_handler()
                .unwrap()
                .get_crypto_handler()
                .is_some()
        );
    }
    #[test]
    fn damaged_encrypted_files_are_read_to_an_end() {
        use crate::test_support::{TestRandom, open_bytes, read_through, test_file_path};

        let mut random = TestRandom(0x9E37_79B9_7F4A_7C15);
        let mut opened = 0;
        for (filename, password) in [
            ("encrypted.pdf", &b"1234"[..]),
            ("encrypted.pdf", b"5678"),
            ("bug_644.pdf", b"a"),
            ("bug_644.pdf", b"b"),
            ("encrypted_hello_world_r2.pdf", AGE_LATIN1),
            ("encrypted_hello_world_r3.pdf", HOTEL_LATIN1),
            ("encrypted_hello_world_r5.pdf", AGE_UTF8),
            ("encrypted_hello_world_r6.pdf", HOTEL_UTF8),
            ("bug_1124998.pdf", b"test"),
            ("bug_424613308.pdf", b""),
            ("bug_585348292.pdf", b""),
        ] {
            let data = std::fs::read(test_file_path(filename)).unwrap();
            for _ in 0..60 {
                let mut damaged = data.clone();
                for _ in 0..1 + random.below(3) {
                    let at = random.below(damaged.len());
                    match random.below(4) {
                        0 => damaged[at] = random.below(256) as u8,
                        1 => damaged[at] = b'0' + random.below(10) as u8,
                        2 => {
                            let end = (at + 1 + random.below(40)).min(damaged.len());
                            damaged.drain(at..end);
                        }
                        _ => damaged.truncate(at.max(16)),
                    }
                }
                // Whatever comes of it: an error, or a document that can be
                // read through.
                if let Ok(doc) = open_bytes(damaged, password) {
                    read_through(&doc);
                    opened += 1;
                }
            }
        }
        // Some of the damage leaves a file that still opens.
        assert!(opened > 100, "{opened}");
    }
}
