# Porting rules

pdfium-rs is a translation of [PDFium](https://pdfium.googlesource.com/pdfium/) from C++ to Rust. It is taken from PDFium's commit `8d9f8aba18d48f3433103eae6851cde525821a26` (2026-12-22). These rules keep the parts consistent.

## What a port is

- **Translate, do not redesign.** Keep PDFium's algorithms, constants, limits, order of operations and tolerance of damaged files. A reader meets broken PDFs every day, and PDFium's quirks are what opens them. Where the C++ relies on wrap-around or truncation, write it out (`wrapping_add`, `as i32`), and say so in a comment when it is not obvious.
- **Rust in form.** Ownership instead of `RetainPtr` where a single owner is enough, `Option` and `Result` instead of null and bool pairs, slices instead of pointer and length, iterators where they read better. No `unsafe`: the workspace forbids it.
- **Never panic on input.** Index with `get`, add with checked or saturating arithmetic where PDFium uses `FX_SAFE_*`, keep PDFium's recursion and size limits.
- **Leave out** what a reader does not need unless a brief says otherwise: editing and saving, XFA, JavaScript, the Skia backend, Windows and Android code, progressive loading (`CPDF_DataAvail`).

## Files and names

- One Rust module ports one C++ file or a few that belong together. Its header keeps the original notices and names the source:

  ```rust
  // Copyright 2014 The PDFium Authors
  // Use of this source code is governed by a BSD-style license that can be
  // found in the LICENSE file.
  //
  // Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
  //
  // Ported from PDFium: core/fpdfapi/parser/cpdf_dictionary.cpp, cpdf_dictionary.h
  ```

  Keep the year of the original file, and the Foxit line only where the original has it. Files from `third_party/agg23` keep the Anti-Grain Geometry notice instead.
- Types drop the `C…_` prefix and are named in Rust style: `CPDF_Dictionary` is `Dictionary`, `CFX_FloatRect` is `FloatRect`, `FX_RECT` is `Rect`. Methods are the snake case of the C++ name: `GetDictFor` is `get_dict_for`. The doc comment of a type or function starts with its C++ name in backticks, so that it can be found by searching for it.
- The single-threaded model of PDFium is kept: shared objects are `Rc`, with `RefCell` or `Cell` where PDFium mutates them. Only the `pdfium` crate, the public face, makes a document that can be sent to another thread.

## Tests

- Port the `*_unittest.cpp` that belongs to each file; a test keeps the name of the original, in snake case.
- Small files from PDFium's `testing/resources` may be copied into a crate's `tests/resources` when a test needs them.
- Anything that can be checked against the C++ should be: tables by script, algorithms by the original tests.

## Building

- `cargo test -p pdfium-rs-<crate>` from the repository root. The dependencies are those in the workspace's `Cargo.toml`; a new one needs a reason.
- Work in your own crate. What is missing in another crate is written down, not patched there.
