// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Prints everything PDFium asks of a font, in the format of the reference
//! program `tests/data/ftdump.c`, which asks FreeType the same:
//!
//! ```text
//! cargo run --offline -p pdfium-rs-face --example facedump -- <label> <font file> <face index> <verbose 0|1>
//! ```
//!
//! With `--write-synthetic <directory>` it writes the fonts the tests make
//! by hand into a directory instead.

#[path = "../tests/common/mod.rs"]
mod common;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 3 && args[1] == "--write-synthetic" {
        // The fonts the tests make, as files for the reference program.
        for (name, data) in common::synthetic_fonts().into_iter().chain(common::hinting_fonts()) {
            let path = std::path::Path::new(&args[2]).join(name);
            if let Err(e) = std::fs::write(&path, data) {
                eprintln!("{}: {e}", path.display());
                std::process::exit(1);
            }
        }
        return;
    }
    if args.len() < 5 {
        eprintln!("usage: facedump <label> <font file> <face index> <verbose 0|1>");
        std::process::exit(2);
    }
    let data = match std::fs::read(&args[2]) {
        Ok(data) => data,
        Err(e) => {
            eprintln!("{}: {e}", args[2]);
            std::process::exit(1);
        }
    };
    let index = args[3].parse().unwrap_or(0);
    let data: std::rc::Rc<[u8]> = data.into();
    print!("{}", common::dump(&args[1], data, index, args[4] == "1"));
}
