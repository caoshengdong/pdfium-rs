// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfdoc/cpdf_filespec.cpp, cpdf_filespec.h

//! File specifications.
//!
//! The file names of PDFium differ by platform: on Apple systems a path is
//! given with colons, elsewhere as it is in the file. The Windows form is
//! left out.

use std::rc::Rc;

use fxcrt::widestring;
use parser::{Dictionary, Object, Stream, to_string};

/// `pdfium::stream::kF`
const STREAM_F: &str = "F";

/// `ChangeSlashToPlatform`
#[cfg(target_vendor = "apple")]
fn change_slash_to_platform(str: &str) -> String {
    str.chars()
        .map(|wch| if wch == '/' { ':' } else { wch })
        .collect()
}

/// `ChangeSlashToPDF`
#[cfg(target_vendor = "apple")]
fn change_slash_to_pdf(str: &str) -> String {
    str.chars()
        .map(|wch| if wch == '\\' || wch == ':' { '/' } else { wch })
        .collect()
}

/// `CPDF_FileSpec`: a file specification, which is a string or a
/// dictionary. Any other object is one without a file name.
#[derive(Debug, Clone)]
pub struct FileSpec {
    obj: Object,
}

impl FileSpec {
    /// `CPDF_FileSpec(RetainPtr<const CPDF_Object> pObj)`
    pub fn new(obj: impl Into<Object>) -> Self {
        FileSpec { obj: obj.into() }
    }

    /// `CPDF_FileSpec::DecodeFileName`: convert a pdf file name into
    /// platform dependent format.
    pub fn decode_file_name(filepath: &str) -> String {
        if filepath.is_empty() {
            return String::new();
        }

        #[cfg(target_vendor = "apple")]
        {
            if widestring::first(filepath, "/Mac".len()) == "/Mac" {
                return change_slash_to_platform(widestring::substr_from(filepath, 1));
            }
            change_slash_to_platform(filepath)
        }
        #[cfg(not(target_vendor = "apple"))]
        {
            filepath.to_owned()
        }
    }

    /// `CPDF_FileSpec::GetFileName`: the name of the file, from the first of
    /// /UF, /F, /DOS, /Mac and /Unix that has one.
    pub fn get_file_name(&self) -> String {
        let mut file_name = String::new();
        if let Some(dict) = self.obj.as_dictionary() {
            if let Some(uf) = to_string(dict.get_direct_object_for("UF")) {
                file_name = uf.get_unicode_text();
            }
            if file_name.is_empty()
                && let Some(k) = to_string(dict.get_direct_object_for(STREAM_F))
            {
                file_name = widestring::from_def_ansi(k.get_string().as_bytes());
            }
            if dict.get_byte_string_for("FS") == "URL" {
                return file_name;
            }

            if file_name.is_empty() {
                for key in ["DOS", "Mac", "Unix"] {
                    if let Some(value) = to_string(dict.get_direct_object_for(key)) {
                        file_name = widestring::from_def_ansi(value.get_string().as_bytes());
                        break;
                    }
                }
            }
        } else if let Some(string) = self.obj.as_string() {
            file_name = widestring::from_def_ansi(string.get_string().as_bytes());
        }
        Self::decode_file_name(&file_name)
    }

    /// `CPDF_FileSpec::GetFileStream`: the embedded file.
    pub fn get_file_stream(&self) -> Option<Rc<Stream>> {
        let dict = self.obj.as_dictionary()?;

        // Get the embedded files dictionary.
        let files = dict.get_dict_for("EF")?;

        // List of keys to check for the file specification string.
        // Follows the same precedence order as GetFileName().
        const KEYS: [&str; 5] = ["UF", "F", "DOS", "Mac", "Unix"];
        let end = if dict.get_byte_string_for("FS") == "URL" {
            2
        } else {
            KEYS.len()
        };
        for key in &KEYS[..end] {
            if !dict.get_unicode_text_for(*key).is_empty()
                && let Some(stream) = files.get_stream_for(*key)
            {
                return Some(stream);
            }
        }
        None
    }

    /// `CPDF_FileSpec::GetParamsDict` (`GetMutableParamsDict`): the
    /// parameters of the embedded file.
    pub fn get_params_dict(&self) -> Option<Rc<Dictionary>> {
        self.get_file_stream()?.get_dict().get_dict_for("Params")
    }

    /// `CPDF_FileSpec::GetFileSpecDict` (`GetMutableFileSpecDict`)
    pub fn get_file_spec_dict(&self) -> Option<Rc<Dictionary>> {
        self.obj.as_dictionary().cloned()
    }

    /// `CPDF_FileSpec::EncodeFileName`: convert a platform dependent file
    /// name into pdf format.
    pub fn encode_file_name(filepath: &str) -> String {
        if filepath.is_empty() {
            return String::new();
        }

        #[cfg(target_vendor = "apple")]
        {
            if widestring::equals_ascii(widestring::first(filepath, "Mac".len()), b"Mac") {
                return format!("/{}", change_slash_to_pdf(filepath));
            }
            change_slash_to_pdf(filepath)
        }
        #[cfg(not(target_vendor = "apple"))]
        {
            filepath.to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfdoc/cpdf_filespec_unittest.cpp

    use super::*;
    use fxcrt::ByteString;
    use parser::{IndirectObjectHolder, Name, Number, PdfString, Reference};

    #[test]
    fn cpdf_file_spec_test_encode_decode_file_name() {
        let test_data: &[(&str, &str)] = &[
            // Empty src string.
            ("", ""),
            // only file name.
            ("test.pdf", "test.pdf"),
            #[cfg(target_vendor = "apple")]
            // Absolute path with colon separator.
            ("Mac HD:PDFDocs:spec.pdf", "/Mac HD/PDFDocs/spec.pdf"),
            #[cfg(target_vendor = "apple")]
            // Relative path with colon separator.
            ("PDFDocs:spec.pdf", "PDFDocs/spec.pdf"),
            #[cfg(not(target_vendor = "apple"))]
            // Relative path.
            ("./docs/test.pdf", "./docs/test.pdf"),
            #[cfg(not(target_vendor = "apple"))]
            // Relative path with parent dir.
            ("../test_docs/test.pdf", "../test_docs/test.pdf"),
            #[cfg(not(target_vendor = "apple"))]
            // Absolute path.
            ("/usr/local/home/test.pdf", "/usr/local/home/test.pdf"),
        ];
        for &(input, expected) in test_data {
            assert_eq!(FileSpec::encode_file_name(input), expected);
            // DecodeFileName is the reverse procedure of EncodeFileName.
            assert_eq!(FileSpec::decode_file_name(expected), input);
        }
    }

    #[test]
    fn cpdf_file_spec_test_get_file_name() {
        {
            // String object.
            #[cfg(target_vendor = "apple")]
            let test_data = ("/Mac HD/docs/test.pdf", "Mac HD:docs:test.pdf");
            #[cfg(not(target_vendor = "apple"))]
            let test_data = ("/docs/test.pdf", "/docs/test.pdf");
            let str_obj = PdfString::from_wide(test_data.0);
            let file_spec = FileSpec::new(str_obj);
            assert_eq!(file_spec.get_file_name(), test_data.1);
        }
        {
            // Dictionary object.
            #[cfg(target_vendor = "apple")]
            let test_data: [(&str, &str); 5] = [
                ("/Mac HD/docs1/test.pdf", "Mac HD:docs1:test.pdf"),
                ("/Mac HD/docs2/test.pdf", "Mac HD:docs2:test.pdf"),
                ("/Mac HD/docs3/test.pdf", "Mac HD:docs3:test.pdf"),
                ("/Mac HD/docs4/test.pdf", "Mac HD:docs4:test.pdf"),
                ("/Mac HD/docs5/test.pdf", "Mac HD:docs5:test.pdf"),
            ];
            #[cfg(not(target_vendor = "apple"))]
            let test_data: [(&str, &str); 5] = [
                ("/docs/a/test.pdf", "/docs/a/test.pdf"),
                ("/docs/b/test.pdf", "/docs/b/test.pdf"),
                ("/docs/c/test.pdf", "/docs/c/test.pdf"),
                ("/docs/d/test.pdf", "/docs/d/test.pdf"),
                ("/docs/e/test.pdf", "/docs/e/test.pdf"),
            ];
            // Keyword fields in reverse order of precedence to retrieve the
            // file name.
            const KEYWORDS: [&str; 5] = ["Unix", "Mac", "DOS", "F", "UF"];
            let dict_obj = Dictionary::new();
            let file_spec = FileSpec::new(&dict_obj);
            assert!(file_spec.get_file_name().is_empty());
            for (keyword, data) in KEYWORDS.iter().zip(test_data.iter()) {
                dict_obj.set_for(*keyword, PdfString::from_wide(data.0));
                assert_eq!(file_spec.get_file_name(), data.1);
            }

            // With all the former fields and 'FS' field suggests 'URL' type.
            dict_obj.set_for("FS", PdfString::new("URL".into()));
            // Url string is not decoded.
            assert_eq!(file_spec.get_file_name(), test_data[4].0);
        }
        {
            // Invalid object.
            let name_obj = Name::new("test.pdf");
            let file_spec = FileSpec::new(name_obj);
            assert!(file_spec.get_file_name().is_empty());
        }
        {
            // Invalid CPDF_Name objects in dictionary. See
            // https://crbug.com/959183
            let dict_obj = Dictionary::new();
            let file_spec = FileSpec::new(&dict_obj);
            for key in ["Unix", "Mac", "DOS", "F", "UF"] {
                dict_obj.set_for(key, Name::new("http://evil.org"));
                assert!(file_spec.get_file_name().is_empty());
            }
            dict_obj.set_for("FS", PdfString::new("URL".into()));
            assert!(file_spec.get_file_name().is_empty());
        }
    }

    #[test]
    fn cpdf_file_spec_test_get_file_stream() {
        {
            // Invalid object.
            let name_obj = Name::new("test.pdf");
            let file_spec = FileSpec::new(name_obj);
            assert!(file_spec.get_file_stream().is_none());
        }
        {
            // Dictionary object missing its embedded files dictionary.
            let dict_obj = Dictionary::new();
            let file_spec = FileSpec::new(&dict_obj);
            assert!(file_spec.get_file_stream().is_none());
        }
        {
            // Dictionary object with an empty embedded files dictionary.
            let dict_obj = Dictionary::new();
            dict_obj.set_for("EF", Dictionary::new());
            let file_spec = FileSpec::new(&dict_obj);
            assert!(file_spec.get_file_stream().is_none());
        }
        {
            let object_holder = IndirectObjectHolder::new();
            // Dictionary object with a non-empty embedded files dictionary.
            let dict_obj = Dictionary::new();
            dict_obj.set_for("EF", Dictionary::new());
            let file_spec = FileSpec::new(&dict_obj);

            const FILE_NAME: &str = "test.pdf";
            const KEYS: [&str; 5] = ["Unix", "Mac", "DOS", "F", "UF"];
            const STREAMS: [&str; 5] = ["test1", "test2", "test3", "test4", "test5"];
            let file_dict = dict_obj.get_dict_for("EF").unwrap();

            // Keys in reverse order of precedence to retrieve the file
            // content stream.
            for (key, stream) in KEYS.iter().zip(STREAMS.iter()) {
                // Set the file name.
                dict_obj.set_for(*key, PdfString::from_wide(FILE_NAME));

                // Set the file stream.
                let stream_object = Stream::from_span(stream.as_bytes());
                let stream_object_number = object_holder.add_indirect_object(&stream_object);
                assert!(stream_object_number > 0);
                file_dict.set_for(
                    *key,
                    Reference::new(Some(&object_holder), stream_object_number),
                );

                // Check that the file content stream is as expected.
                assert_eq!(
                    widestring::to_utf8(&file_spec.get_file_stream().unwrap().get_unicode_text()),
                    ByteString::from(*stream)
                );

                if *key == "DOS" {
                    dict_obj.set_for("FS", PdfString::new("URL".into()));
                    assert!(file_spec.get_file_stream().is_none());
                }
            }
        }
    }

    #[test]
    fn cpdf_file_spec_test_get_params_dict() {
        {
            // Invalid object.
            let name_obj = Name::new("test.pdf");
            let file_spec = FileSpec::new(name_obj);
            assert!(file_spec.get_params_dict().is_none());
        }
        {
            let object_holder = IndirectObjectHolder::new();

            // Dictionary object.
            let dict_obj = Dictionary::new();
            dict_obj.set_for("EF", Dictionary::new());
            dict_obj.set_for("UF", PdfString::from_wide("test.pdf"));
            let file_spec = FileSpec::new(&dict_obj);
            assert!(file_spec.get_params_dict().is_none());

            // Add a file stream to the embedded files dictionary.
            let file_dict = dict_obj.get_dict_for("EF").unwrap();
            let stream_object = Stream::from_span(b"hello");
            let stream_object_number = object_holder.add_indirect_object(&stream_object);
            assert!(stream_object_number > 0);
            file_dict.set_for(
                "UF",
                Reference::new(Some(&object_holder), stream_object_number),
            );

            // Add a params dictionary to the file stream.
            let stream = file_dict.get_stream_for("UF").unwrap();
            let stream_dict = stream.get_dict();
            stream_dict.set_for("Params", Dictionary::new());
            assert!(file_spec.get_params_dict().is_some());

            // Add a parameter to the params dictionary.
            let params_dict = stream_dict.get_dict_for("Params").unwrap();
            params_dict.set_for("Size", Number::new_int(6));
            assert_eq!(
                file_spec.get_params_dict().unwrap().get_integer_for("Size"),
                6
            );
        }
    }
}
