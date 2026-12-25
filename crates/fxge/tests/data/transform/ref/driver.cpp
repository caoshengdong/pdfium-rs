// Reference driver for the Rust port of PDFium's CFX_ImageTransformer.
//
// It is built from the original C++ of PDFium (see build.sh), reads the
// cases that gen_cases.py writes (which describes them), transforms the
// source of each case with CFX_ImageTransformer and writes what came out to
// expected.bin. crates/fxge/tests/transform_reference.rs reads the same
// cases, runs them through the port and asserts the same bytes.
//
// usage: driver cases.txt expected.bin
//
// Every case runs in a process of its own, so that a case in which the
// original traps does not end the run.
//
// A record of expected.bin, all numbers little-endian:
//   u8   what Continue() returned, or 0xff, with which the record ends: the
//        original stopped in a CHECK (a trap) in this case, so there is
//        nothing to compare with. The port is run on such a case all the
//        same, to see that it does not panic.
//   i32  left, top, right, bottom of result()
//   u8   1 if DetachBitmap() gave a bitmap, and then
//   u16  its FXDIB_Format
//   i32  width, i32 height, u32 pitch
//   u32  the number of palette entries, and the entries (u32 each)
//   the pixels, height * pitch bytes

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

#include <fstream>
#include <sstream>
#include <string>
#include <vector>

#include "core/fxcrt/fx_coordinates.h"
#include "core/fxcrt/retain_ptr.h"
#include "core/fxcrt/span.h"
#include "core/fxge/dib/cfx_dibitmap.h"
#include "core/fxge/dib/cfx_imagetransformer.h"
#include "core/fxge/dib/fx_dib.h"

namespace {

[[noreturn]] void Die(const std::string& what, const std::string& line) {
  fprintf(stderr, "driver: %s: %s\n", what.c_str(), line.c_str());
  exit(1);
}

// xorshift32, and the bytes that are made from it.
struct Rng {
  uint32_t state;

  uint32_t Next() {
    state ^= state << 13;
    state ^= state >> 17;
    state ^= state << 5;
    return state;
  }

  uint8_t Byte() {
    static const uint8_t kEdge[6] = {0, 1, 127, 128, 254, 255};
    const uint32_t r = Next();
    if ((r & 3) == 0) {
      return kEdge[(r >> 8) % 6];
    }
    return static_cast<uint8_t>(r >> 16);
  }
};

struct SourceKind {
  FXDIB_Format format;
  bool palette;
};

SourceKind Source(const std::string& name, const std::string& line) {
  if (name == "mask1") return {FXDIB_Format::k1bppMask, false};
  if (name == "rgb1") return {FXDIB_Format::k1bppRgb, false};
  if (name == "rgb1p") return {FXDIB_Format::k1bppRgb, true};
  if (name == "mask8") return {FXDIB_Format::k8bppMask, false};
  if (name == "rgb8") return {FXDIB_Format::k8bppRgb, false};
  if (name == "rgb8p") return {FXDIB_Format::k8bppRgb, true};
  if (name == "bgr") return {FXDIB_Format::kBgr, false};
  if (name == "bgrx") return {FXDIB_Format::kBgrx, false};
  if (name == "bgra") return {FXDIB_Format::kBgra, false};
  Die("unknown source", line);
}

RetainPtr<CFX_DIBitmap> MakeSource(SourceKind kind,
                                   int width,
                                   int height,
                                   uint32_t seed,
                                   const std::string& line) {
  auto bitmap = pdfium::MakeRetain<CFX_DIBitmap>();
  if (!bitmap->Create(width, height, kind.format)) {
    Die("cannot create the source", line);
  }
  Rng rng{seed};
  if (kind.palette) {
    std::vector<uint32_t> palette(bitmap->GetBPP() == 1 ? 2 : 256);
    for (uint32_t& entry : palette) {
      entry = 0xff000000u | (rng.Next() & 0xffffffu);
    }
    bitmap->SetPalette(palette);
  }
  pdfium::span<uint8_t> buffer = bitmap->GetWritableBuffer();
  for (uint8_t& byte : buffer) {
    byte = rng.Byte();
  }
  if (kind.format == FXDIB_Format::kBgra) {
    for (int row = 0; row < height; ++row) {
      pdfium::span<uint8_t> scanline = bitmap->GetWritableScanline(row);
      for (int col = 0; col < width; ++col) {
        if ((rng.Next() & 3) == 0) {
          scanline[static_cast<size_t>(col) * 4 + 3] = 0;
        }
      }
    }
  }
  return bitmap;
}

void Put8(std::vector<uint8_t>& out, uint8_t v) {
  out.push_back(v);
}

void Put16(std::vector<uint8_t>& out, uint16_t v) {
  out.push_back(static_cast<uint8_t>(v));
  out.push_back(static_cast<uint8_t>(v >> 8));
}

void Put32(std::vector<uint8_t>& out, uint32_t v) {
  for (int i = 0; i < 4; ++i) {
    out.push_back(static_cast<uint8_t>(v >> (8 * i)));
  }
}

float FloatFromBits(const std::string& hex, const std::string& line) {
  char* end = nullptr;
  const unsigned long bits = strtoul(hex.c_str(), &end, 16);
  if (hex.size() != 8 || *end != 0) {
    Die("bad float", line);
  }
  const uint32_t bits32 = static_cast<uint32_t>(bits);
  float value;
  memcpy(&value, &bits32, sizeof(value));
  return value;
}

// Runs the case of `line` and returns its record.
std::vector<uint8_t> RunCase(const std::string& line) {
  std::istringstream in(line);
  std::string src_name;
  int src_w, src_h;
  std::string m[6];
  std::string clip_text;
  unsigned opts;
  uint32_t seed;
  if (!(in >> src_name >> src_w >> src_h >> m[0] >> m[1] >> m[2] >> m[3] >>
        m[4] >> m[5] >> clip_text >> opts >> seed)) {
    Die("bad case", line);
  }
  const SourceKind kind = Source(src_name, line);
  RetainPtr<CFX_DIBitmap> source = MakeSource(kind, src_w, src_h, seed, line);
  const CFX_Matrix matrix(FloatFromBits(m[0], line), FloatFromBits(m[1], line),
                          FloatFromBits(m[2], line), FloatFromBits(m[3], line),
                          FloatFromBits(m[4], line), FloatFromBits(m[5], line));
  FXDIB_ResampleOptions options;
  options.bInterpolateBilinear = (opts & 1) != 0;
  options.bHalftone = (opts & 2) != 0;
  options.bNoSmoothing = (opts & 4) != 0;
  options.bLossy = (opts & 8) != 0;
  FX_RECT clip;
  const bool has_clip = clip_text != "-";
  if (has_clip &&
      sscanf(clip_text.c_str(), "%d,%d,%d,%d", &clip.left, &clip.top,
             &clip.right, &clip.bottom) != 4) {
    Die("bad clip", line);
  }

  CFX_ImageTransformer transformer(source, matrix, options,
                                   has_clip ? &clip : nullptr);
  const bool paused = transformer.Continue(nullptr);
  const FX_RECT result = transformer.result();
  RetainPtr<CFX_DIBitmap> bitmap = transformer.DetachBitmap();

  std::vector<uint8_t> out;
  Put8(out, paused ? 1 : 0);
  Put32(out, static_cast<uint32_t>(result.left));
  Put32(out, static_cast<uint32_t>(result.top));
  Put32(out, static_cast<uint32_t>(result.right));
  Put32(out, static_cast<uint32_t>(result.bottom));
  if (!bitmap) {
    Put8(out, 0);
    return out;
  }
  Put8(out, 1);
  Put16(out, static_cast<uint16_t>(bitmap->GetFormat()));
  Put32(out, static_cast<uint32_t>(bitmap->GetWidth()));
  Put32(out, static_cast<uint32_t>(bitmap->GetHeight()));
  Put32(out, bitmap->GetPitch());
  pdfium::span<const uint32_t> palette = bitmap->GetPaletteSpan();
  Put32(out, static_cast<uint32_t>(palette.size()));
  for (uint32_t entry : palette) {
    Put32(out, entry);
  }
  pdfium::span<const uint8_t> buffer = bitmap->GetBuffer();
  out.insert(out.end(), buffer.begin(), buffer.end());
  return out;
}

}  // namespace

int main(int argc, char** argv) {
  if (argc != 3) {
    fprintf(stderr, "usage: driver cases.txt expected.bin\n");
    return 1;
  }

  std::ifstream cases(argv[1]);
  if (!cases) {
    fprintf(stderr, "driver: cannot read %s\n", argv[1]);
    return 1;
  }
  std::vector<uint8_t> out;
  std::string line;
  size_t count = 0;
  size_t trapped = 0;
  size_t with_bitmap = 0;
  while (std::getline(cases, line)) {
    if (line.empty()) {
      continue;
    }
    int fds[2];
    if (pipe(fds) != 0) {
      Die("pipe", line);
    }
    fflush(nullptr);
    const pid_t pid = fork();
    if (pid < 0) {
      Die("fork", line);
    }
    if (pid == 0) {
      close(fds[0]);
      const std::vector<uint8_t> record = RunCase(line);
      size_t done = 0;
      while (done < record.size()) {
        const ssize_t n =
            write(fds[1], record.data() + done, record.size() - done);
        if (n <= 0) {
          _exit(3);
        }
        done += static_cast<size_t>(n);
      }
      _exit(0);
    }
    close(fds[1]);
    std::vector<uint8_t> record;
    uint8_t chunk[65536];
    for (;;) {
      const ssize_t n = read(fds[0], chunk, sizeof(chunk));
      if (n <= 0) {
        break;
      }
      record.insert(record.end(), chunk, chunk + n);
    }
    close(fds[0]);
    int status = 0;
    if (waitpid(pid, &status, 0) != pid) {
      Die("waitpid", line);
    }
    if (WIFEXITED(status) && WEXITSTATUS(status) == 0) {
      out.insert(out.end(), record.begin(), record.end());
      if (record.size() > 17 && record[17] == 1) {
        ++with_bitmap;
      }
    } else if (WIFEXITED(status) && WEXITSTATUS(status) == 1) {
      // Die() in the child: the case itself is wrong.
      return 1;
    } else {
      fprintf(stderr, "driver: the original traps in: %s\n", line.c_str());
      out.push_back(0xff);
      ++trapped;
    }
    ++count;
  }

  FILE* f = fopen(argv[2], "wb");
  if (!f || fwrite(out.data(), 1, out.size(), f) != out.size() ||
      fclose(f) != 0) {
    fprintf(stderr, "driver: cannot write %s\n", argv[2]);
    return 1;
  }
  fprintf(stderr,
          "driver: %zu cases, %zu of them trap, %zu give a bitmap, %zu bytes\n",
          count, trapped, with_bitmap, out.size());
  return 0;
}
