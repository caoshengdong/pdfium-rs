// Reference driver for the Rust port of PDFium's scanline compositor.
//
// It is built from the original C++ of PDFium (see build.sh), reads the cases
// of cases.txt and the bytes of pool.bin (both written by gen_cases.py, which
// describes them), runs each case through CFX_ScanlineCompositor and writes
// what came out to expected.bin. crates/fxge/tests/compositor_reference.rs
// reads the same cases, runs them through the port and asserts the same
// bytes.
//
// usage: driver cases.txt pool.bin expected.bin

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <fstream>
#include <iterator>
#include <sstream>
#include <string>
#include <vector>

#include "core/fxcrt/span.h"
#include "core/fxge/dib/cfx_scanlinecompositor.h"
#include "core/fxge/dib/fx_dib.h"

namespace {

[[noreturn]] void Die(const std::string& what, const std::string& line) {
  fprintf(stderr, "driver: %s: %s\n", what.c_str(), line.c_str());
  exit(1);
}

FXDIB_Format Format(const std::string& name, const std::string& line) {
  if (name == "invalid") return FXDIB_Format::kInvalid;
  if (name == "rgb1") return FXDIB_Format::k1bppRgb;
  if (name == "rgb8") return FXDIB_Format::k8bppRgb;
  if (name == "bgr") return FXDIB_Format::kBgr;
  if (name == "bgrx") return FXDIB_Format::kBgrx;
  if (name == "mask1") return FXDIB_Format::k1bppMask;
  if (name == "mask8") return FXDIB_Format::k8bppMask;
  if (name == "bgra") return FXDIB_Format::kBgra;
  Die("unknown format", line);
}

std::vector<uint8_t> ReadFile(const char* path) {
  std::ifstream in(path, std::ios::binary);
  if (!in) {
    fprintf(stderr, "driver: cannot read %s\n", path);
    exit(1);
  }
  return std::vector<uint8_t>(std::istreambuf_iterator<char>(in),
                              std::istreambuf_iterator<char>());
}

// A scanline of its own, so that the sanitizers see every byte the
// compositor touches outside it.
std::vector<uint8_t> Take(const std::vector<uint8_t>& pool,
                          size_t offset,
                          size_t length,
                          const std::string& line) {
  if (offset > pool.size() || length > pool.size() - offset) {
    Die("scanline outside the pool", line);
  }
  return std::vector<uint8_t>(pool.begin() + offset,
                              pool.begin() + offset + length);
}

}  // namespace

int main(int argc, char** argv) {
  if (argc != 4) {
    fprintf(stderr, "usage: driver cases.txt pool.bin expected.bin\n");
    return 2;
  }
  std::ifstream cases(argv[1]);
  if (!cases) {
    fprintf(stderr, "driver: cannot read %s\n", argv[1]);
    return 1;
  }
  const std::vector<uint8_t> pool = ReadFile(argv[2]);
  std::vector<uint8_t> out;
  size_t count = 0;

  std::string line;
  while (std::getline(cases, line)) {
    if (line.empty() || line[0] == '#') {
      continue;
    }
    std::istringstream in(line);
    std::string kind;
    std::string dest_name;
    std::string src_name;
    in >> kind >> dest_name >> src_name;
    const FXDIB_Format dest_format = Format(dest_name, line);
    const FXDIB_Format src_format = Format(src_name, line);
    ++count;

    if (kind == "init") {
      int order = 0;
      in >> order;
      if (!in) Die("bad case", line);
      CFX_ScanlineCompositor compositor;
      out.push_back(compositor.Init(dest_format, src_format, {}, 0,
                                    BlendMode::kNormal, order != 0));
      continue;
    }
    if (kind != "line") Die("unknown kind of case", line);

    int blend = 0;
    int order = 0;
    int width = 0;
    int src_left = 0;
    std::string mask_hex;
    long pal_off = 0;
    size_t dest_off = 0, dest_len = 0, src_off = 0, src_len = 0;
    size_t clip_off = 0, clip_len = 0;
    in >> blend >> order >> width >> src_left >> mask_hex >> pal_off >>
        dest_off >> dest_len >> src_off >> src_len >> clip_off >> clip_len;
    if (!in || blend < 0 || blend > static_cast<int>(BlendMode::kLast)) {
      Die("bad case", line);
    }
    const uint32_t mask_color =
        static_cast<uint32_t>(strtoul(mask_hex.c_str(), nullptr, 16));

    std::vector<uint32_t> palette;
    if (pal_off >= 0) {
      const size_t entries = src_format == FXDIB_Format::k1bppRgb ? 2 : 256;
      const std::vector<uint8_t> bytes =
          Take(pool, static_cast<size_t>(pal_off), entries * 4, line);
      for (size_t i = 0; i < entries; ++i) {
        palette.push_back(static_cast<uint32_t>(bytes[i * 4]) |
                          static_cast<uint32_t>(bytes[i * 4 + 1]) << 8 |
                          static_cast<uint32_t>(bytes[i * 4 + 2]) << 16 |
                          static_cast<uint32_t>(bytes[i * 4 + 3]) << 24);
      }
    }

    CFX_ScanlineCompositor compositor;
    const bool ok =
        compositor.Init(dest_format, src_format, palette, mask_color,
                        static_cast<BlendMode>(blend), order != 0);
    out.push_back(ok);
    if (!ok) {
      continue;
    }

    std::vector<uint8_t> dest = Take(pool, dest_off, dest_len, line);
    const std::vector<uint8_t> src = Take(pool, src_off, src_len, line);
    const std::vector<uint8_t> clip = Take(pool, clip_off, clip_len, line);
    // An empty vector makes the empty span, which is "no clip".
    const pdfium::span<const uint8_t> clip_span(clip);

    switch (src_format) {
      case FXDIB_Format::kBgr:
      case FXDIB_Format::kBgrx:
      case FXDIB_Format::kBgra:
        compositor.CompositeRgbBitmapLine(dest, src, width, clip_span);
        break;
      case FXDIB_Format::k1bppRgb:
      case FXDIB_Format::k8bppRgb:
        compositor.CompositePalBitmapLine(dest, src, src_left, width,
                                          clip_span);
        break;
      case FXDIB_Format::k8bppMask:
        compositor.CompositeByteMaskLine(dest, src, width, clip_span);
        break;
      case FXDIB_Format::k1bppMask:
        compositor.CompositeBitMaskLine(dest, src, src_left, width, clip_span);
        break;
      default:
        Die("no entry point for the source format", line);
    }
    out.insert(out.end(), dest.begin(), dest.end());
  }

  FILE* f = fopen(argv[3], "wb");
  if (!f || fwrite(out.data(), 1, out.size(), f) != out.size() ||
      fclose(f) != 0) {
    fprintf(stderr, "driver: cannot write %s\n", argv[3]);
    return 1;
  }
  fprintf(stderr, "driver: %zu cases, %zu bytes\n", count, out.size());
  return 0;
}
