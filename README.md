# pdfium-rs

[PDFium](https://pdfium.googlesource.com/pdfium/) rewritten in Rust: no C++ and no FFI.

**This code comes from PDFium.** The rewrite is a port, not a new design: it is a translation of PDFium's source at commit [`8d9f8aba`](https://pdfium.googlesource.com/pdfium/+/8d9f8aba18d48f3433103eae6851cde525821a26) (2026-12-22), file by file, and keeps PDFium's copyright notices and its license: see [LICENSE](LICENSE) and [AUTHORS](AUTHORS), which are PDFium's own. The rasterizer is Anti-Grain Geometry 2.3 as PDFium carries it, under its own notice. pdfium-rs is not affiliated with or endorsed by Google, Foxit or the PDFium project.

## Status

Work in progress: it reads PDF files, but **it cannot draw a page yet**. "Checked" says what a crate's results were compared with, besides the unit tests that were ported from PDFium; all of it was done on macOS (arm64).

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
| `face` | not a port: answers what PDFium asks of FreeType | done except bitmap fonts and variable font instances; checked with FreeType. TrueType hinting has begun, is unfinished and is not used yet |
| `fxge` | `core/fxge`: paths, bitmaps, compositing, fonts, text, the AGG device | done; graphics checked with the C++; small text in TrueType fonts differs from PDFium until hinting is there |
| `parser` | `core/fpdfapi/parser`: objects, syntax, cross references, encryption, filters | done; checked with PDFium on 313 files |
| `fpdfdoc` | `core/fpdfdoc`: outline, destinations, links, page labels, annotations as data | done for reading; no forms, no structure tree |
| `openjpeg` | `third_party/libopenjpeg`: the JPEG 2000 decoder | done; checked with the C |
| `font` | `core/fpdfapi/font`: encodings, CMaps, the font classes | done; checked with PDFium |
| `page` | `core/fpdfapi/page`: content streams, page objects, colors, images | done for reading; page objects checked with PDFium |
| `render` | `core/fpdfapi/render` | in progress, not published yet |
| `fpdftext` | `core/fpdftext`: text extraction, search, web links | done; checked with PDFium on its own test files, not on large real documents |
| `pdfium` | the public face | not started |

Not planned for now: editing and saving, XFA, JavaScript, the Skia backend.

## Using it

The crates are not on crates.io yet. Cargo takes them from this repository; pin a commit with `rev`, because the interfaces still change:

```toml
[dependencies]
fpdf_parser = { package = "pdfium-rs-parser", git = "https://github.com/caoshengdong/pdfium-rs" }
fpdfdoc = { package = "pdfium-rs-fpdfdoc", git = "https://github.com/caoshengdong/pdfium-rs" }
```

## Building

```bash
cargo test --workspace
```

How the port is done, and the rules a contribution follows: [PORTING.md](PORTING.md).

## License

PDFium's: BSD 3-Clause and Apache 2.0, as in [LICENSE](LICENSE). A port is a derived work, so the license cannot be changed, and every file keeps the notices of the file it was translated from.

Parts that PDFium itself takes from elsewhere keep their own licenses, whose texts are in [licenses](licenses): Anti-Grain Geometry (`agg`), Little CMS under MIT (`lcms`), OpenJPEG under BSD 2-Clause (`openjpeg`), and the glyph name tables, which come from FreeType under the FreeType License (`fontdata`, `face`). The test fonts and test PDFs come from PDFium's repository or were made for these tests.
