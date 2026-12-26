# pdfium-rs

[PDFium](https://pdfium.googlesource.com/pdfium/) rewritten in Rust: no C++ and no FFI.

**This code comes from PDFium.** The rewrite is a port, not a new design: it is a translation of PDFium's source at commit [`8d9f8aba`](https://pdfium.googlesource.com/pdfium/+/8d9f8aba18d48f3433103eae6851cde525821a26) (2026-12-22), file by file, and keeps PDFium's copyright notices and its license: see [LICENSE](LICENSE) and [AUTHORS](AUTHORS), which are PDFium's own. The rasterizer is Anti-Grain Geometry 2.3 as PDFium carries it, under its own notice. pdfium-rs is not affiliated with or endorsed by Google, Foxit or the PDFium project.

## Status

Work in progress, and young: it opens files, draws pages, and extracts and searches text, but of real documents it has seen very few. It does not fill in forms, and does not edit or save. "Checked" says what a crate's results were compared with, besides the unit tests that were ported from PDFium; all of it was done on macOS (arm64).

| Crate | Ports | State |
| --- | --- | --- |
| `fxcrt` | `core/fxcrt`: coordinates, strings, numbers, streams, Unicode data, bidi | done |
| `fdrm` | `core/fdrm`: RC4, AES, MD5, SHA | done; checked with the published test vectors and OpenSSL |
| `agg` | `third_party/agg23`: the rasterizer | done; checked with the C++ |
| `fxcodec` | `core/fxcodec`: Flate, LZW, predictors, run length, CCITT fax, JPEG, JPEG 2000, ICC | done; damaged JPEG data can decode differently from libjpeg-turbo |
| `jbig2` | `core/fxcodec/jbig2` | done; checked with jbig2dec, not with PDFium |
| `lcms` | `third_party/lcms`: the colour transforms PDFium asks of Little CMS | done; checked with the C |
| `cmaps` | `core/fpdfapi/cmaps`: predefined CMaps | done; checked with the C++ |
| `fontdata` | the fonts and glyph names PDFium embeds | done |
| `face` | not a port: answers what PDFium asks of FreeType, with TrueType and CFF hinting | done except bitmap fonts and variable font instances; checked with FreeType |
| `fxge` | `core/fxge`: paths, bitmaps, compositing, fonts, text, the AGG device | done; checked with the C++ and with PDFium |
| `parser` | `core/fpdfapi/parser`: objects, syntax, cross references, encryption, filters | done; checked with PDFium on 313 files |
| `fpdfdoc` | `core/fpdfdoc`: outline, destinations, links, page labels, annotations, and the appearances of fields and annotations that have none | done for reading; no filling in of forms, no structure tree; appearances checked with PDFium |
| `openjpeg` | `third_party/libopenjpeg`: the JPEG 2000 decoder | done; checked with the C |
| `font` | `core/fpdfapi/font`: encodings, CMaps, the font classes | done; checked with PDFium |
| `page` | `core/fpdfapi/page`: content streams, page objects, colors, images | done for reading; page objects checked with PDFium |
| `render` | `core/fpdfapi/render`: drawing pages | done; checked with PDFium pixel by pixel, see below |
| `fpdftext` | `core/fpdftext`: text extraction, search, web links | done; checked with PDFium on its own test files, not on large real documents |
| `pdfium` | not a port: a small interface over the others | the crate to use |

How close the drawing is: 1082 images of PDFium's own test pages (529 files; 340 of the images are blank) were compared with PDFium's on macOS. All have the same value in every pixel. So have 120 generated pages full of form fields and annotations without an appearance, and the content of 25,920 appearances that were made for such is that of PDFium, byte for byte, but for the escapes in font names, which the PDFium library that was compared with did not have yet. One real book of 314 pages was the same in every pixel at three sizes, once turned by a quarter, and in all of its 210,623 characters. On the same machine text pages take 1.1 to 1.2 times as long as with PDFium, and small pages with an image 2 to 3 times.

Not planned for now: editing and saving, XFA, JavaScript, the Skia backend.

## Using it

The crates are not on crates.io yet. Cargo takes them from this repository; pin a commit with `rev`, because the interfaces still change:

```toml
[dependencies]
pdfium-rs = { git = "https://github.com/caoshengdong/pdfium-rs" }
```

```rust
use pdfium_rs::{Document, RenderOptions};

let document = Document::open("book.pdf")?;
let page = document.page(0).ok_or("no such page")?;

// Red, green, blue and alpha for each pixel.
let image = page.render(&RenderOptions::with_width(&page, 1200)).ok_or("not drawn")?;

let text = page.text();
println!("{}", text.all());
for found in text.search("PDF", Default::default()) {
    println!("{:?}", found.rects);
}
```

To try it on a file:

```bash
cargo run --release -p pdfium-rs --example pdf -- draw book.pdf 1 1200 page.png
```

## Building

```bash
cargo test --workspace
```

How the port is done, and the rules a contribution follows: [PORTING.md](PORTING.md).

## License

PDFium's: BSD 3-Clause and Apache 2.0, as in [LICENSE](LICENSE). A port is a derived work, so the license cannot be changed, and every file keeps the notices of the file it was translated from.

Parts that PDFium itself takes from elsewhere keep their own licenses, whose texts are in [licenses](licenses): Anti-Grain Geometry (`agg`), Little CMS under MIT (`lcms`), OpenJPEG under BSD 2-Clause (`openjpeg`), and the glyph name tables (`fontdata`, `face`) and the hints of CFF fonts (`face`), which come from FreeType under the FreeType License. The latter were ported with the help of the skrifa crate, used under the Apache License 2.0. Text from right to left is ordered with the unicode-bidi crate (MIT or Apache 2.0), where PDFium uses ICU. Portions of this software are copyright © The FreeType Project (https://freetype.org). All rights reserved. The test fonts and test PDFs come from PDFium's repository or were made for these tests.
