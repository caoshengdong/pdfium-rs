// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! The images against PDFium's own.
//!
//! `tests/data/cases_images.txt` holds the cases, in a few words each (the
//! file says what they mean). `tests/data/ref` builds a driver from PDFium's
//! C++ that loads them and prints what PDFium gives; that is
//! `tests/data/expected_images.txt`. The test below loads the same images with
//! this crate and prints the same lines.
//!
//! With the variable `IMAGE_CASES` set to a file of cases, `other_cases`
//! writes the answers for them to the file that `IMAGE_ANSWERS` names, for
//! `tests/data/ref/compare_random.sh`.

mod common;

use common::case::{Case, words};
use fpdf_page::colorspace::Family;
use fpdf_page::image::Image;
use fxcrt::Size;
use parser::Object;

fn family(number: i32) -> Family {
    match number {
        0 => Family::Unknown,
        1 => Family::DeviceGray,
        2 => Family::DeviceRGB,
        3 => Family::DeviceCMYK,
        _ => panic!("no case has the family {number}"),
    }
}

/// `RunImg` of the driver.
fn run(line: &str) -> String {
    let mut case = Case::new(words(line));
    assert_eq!(case.next(), "img");
    let mut object = || {
        let object = case.object(true);
        case.skip_separator();
        object
    };
    let (stream, form, page) = (object(), object(), object());
    let mut number = || case.next().parse::<i32>().unwrap();
    let size = Size::new(number(), number());
    let family = family(number());
    let load_mask = number() == 1;
    let Object::Stream(stream) = stream else {
        panic!("not a stream: {line}");
    };
    let image = Image::from_stream(&case.doc, stream);
    let loaded = image.load_with_mask(
        form.as_dictionary().map(|dict| &**dict),
        page.as_dictionary().map(|dict| &**dict),
        family,
        load_mask,
        size,
    );
    format!("img{}", common::dump::image(&loaded))
}

/// The number of the line and the answer of each case.
fn run_cases(cases: &str) -> impl Iterator<Item = (usize, String)> {
    cases
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.is_empty() && !line.starts_with('#'))
        .map(|(i, line)| (i + 1, run(line)))
}

#[test]
fn matches_pdfium() {
    let cases = include_str!("data/cases_images.txt");
    let expected: Vec<&str> = include_str!("data/expected_images.txt").lines().collect();
    let actual: Vec<_> = run_cases(cases).collect();
    assert_eq!(actual.len(), expected.len(), "the number of answers");
    let failures: Vec<String> = actual
        .iter()
        .zip(&expected)
        .filter(|((_, actual), expected)| actual != *expected)
        .map(|((line, actual), expected)| {
            format!("case at line {line}:\n  expected {expected}\n  actual   {actual}")
        })
        .collect();
    assert!(
        failures.is_empty(),
        "{} of {} answers differ:\n{}",
        failures.len(),
        actual.len(),
        failures[..failures.len().min(20)].join("\n")
    );
}

#[test]
fn other_cases() {
    let Ok(cases) = std::env::var("IMAGE_CASES") else {
        return;
    };
    let answers = std::env::var("IMAGE_ANSWERS").unwrap();
    let mut out = String::new();
    for (_, answer) in run_cases(&std::fs::read_to_string(cases).unwrap()) {
        out.push_str(&answer);
        out.push('\n');
    }
    std::fs::write(answers, out).unwrap();
}
