// Reference driver for the Rust port of PDFium's AGG device.
//
// It is built from the original C++ of PDFium (see build.sh), reads the
// cases that gen_cases.py writes (which describes them), runs the calls of
// each case on a CFX_AggDeviceDriver over a fresh bitmap and writes what
// came of it to the file of expected results.
// crates/fxge/tests/agg_device_reference.rs reads the same cases, runs them
// through the port and asserts the same bytes.
//
// usage: driver cases.txt expected.bin
//
// Every case runs in a process of its own, so that a case in which the
// original traps does not end the run.
//
// A record of the file of expected results, all numbers little-endian:
//   u8   0, or 0xff, with which the record ends: the original stopped in a
//        CHECK (a trap) in this case, so there is nothing to compare with.
//   u32  the number of bytes that follow
//   what the calls of the case gave, one after the other (see RunCase for
//   what each call writes), then the bytes of the device bitmap
//   (height * pitch), the bytes of the backdrop bitmap if it is a bitmap of
//   its own, and the clip box (4 x i32).

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

#include <fstream>
#include <map>
#include <memory>
#include <sstream>
#include <string>
#include <vector>

#include "core/fxcrt/fx_coordinates.h"
#include "core/fxcrt/pauseindicator_iface.h"
#include "core/fxcrt/retain_ptr.h"
#include "core/fxcrt/span.h"
#include "core/fxge/agg/cfx_agg_devicedriver.h"
#include "core/fxge/cfx_fillrenderoptions.h"
#include "core/fxge/cfx_graphstatedata.h"
#include "core/fxge/cfx_path.h"
#include "core/fxge/cfx_renderdevice.h"
#include "core/fxge/dib/cfx_dibitmap.h"
#include "core/fxge/dib/fx_dib.h"

// cfx_agg_devicedriver.cpp defines CFX_RenderDevice::AttachAggImpl(), which
// calls these two. The render device itself is not compiled (it wants the
// fonts) and AttachAggImpl() is never called.
void CFX_RenderDevice::SetBitmap(RetainPtr<CFX_DIBitmap> bitmap) {
  abort();
}

void CFX_RenderDevice::SetDeviceDriver(
    std::unique_ptr<RenderDeviceDriverIface> pDriver) {
  abort();
}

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
  Die("unknown format", line);
}

std::vector<std::string> Split(const std::string& text, char sep) {
  std::vector<std::string> parts;
  size_t start = 0;
  for (;;) {
    const size_t end = text.find(sep, start);
    if (end == std::string::npos) {
      parts.push_back(text.substr(start));
      return parts;
    }
    parts.push_back(text.substr(start, end - start));
    start = end + 1;
  }
}

uint32_t Hex(const std::string& text, const std::string& line) {
  char* end = nullptr;
  const unsigned long value = strtoul(text.c_str(), &end, 16);
  if (text.empty() || *end != 0) {
    Die("bad hex number '" + text + "'", line);
  }
  return static_cast<uint32_t>(value);
}

int Int(const std::string& text, const std::string& line) {
  char* end = nullptr;
  const long value = strtol(text.c_str(), &end, 10);
  if (text.empty() || *end != 0) {
    Die("bad number '" + text + "'", line);
  }
  return static_cast<int>(value);
}

// A float is written as the eight hex digits of its bits.
float Float(const std::string& text, const std::string& line) {
  const uint32_t bits = Hex(text, line);
  float value;
  memcpy(&value, &bits, sizeof(value));
  return value;
}

// A bitmap with the bytes of the generator: "<kind>:<width>:<height>:<seed>".
RetainPtr<CFX_DIBitmap> MakeSource(const std::string& spec,
                                   const std::string& line) {
  const std::vector<std::string> parts = Split(spec, ':');
  if (parts.size() != 4) {
    Die("bad bitmap '" + spec + "'", line);
  }
  const SourceKind kind = Source(parts[0], line);
  const int width = Int(parts[1], line);
  const int height = Int(parts[2], line);
  auto bitmap = pdfium::MakeRetain<CFX_DIBitmap>();
  if (!bitmap->Create(width, height, kind.format)) {
    Die("cannot create the bitmap", line);
  }
  Rng rng{Hex(parts[3], line)};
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

// What a bitmap is filled with at first: "c<argb>" is Clear(argb), "r<seed>"
// the bytes of the generator, the unused ones at the end of the rows too.
void InitBitmap(const RetainPtr<CFX_DIBitmap>& bitmap,
                const std::string& init,
                const std::string& line) {
  if (init.size() < 2) {
    Die("bad init '" + init + "'", line);
  }
  if (init[0] == 'c') {
    bitmap->Clear(Hex(init.substr(1), line));
    return;
  }
  if (init[0] != 'r') {
    Die("bad init '" + init + "'", line);
  }
  Rng rng{Hex(init.substr(1), line)};
  for (uint8_t& byte : bitmap->GetWritableBuffer()) {
    byte = rng.Byte();
  }
}

// The paths that the head of the file of cases lists, by name.
std::map<std::string, std::string>& NamedPaths() {
  static std::map<std::string, std::string> paths;
  return paths;
}

// "-" is an empty path, "@<name>" the path of that name. Otherwise points,
// with ';' between them, each "<type>:<x>:<y>": the type is m, l or b (move,
// line, bezier), a capital letter where the point closes its figure.
CFX_Path MakePath(const std::string& spec, const std::string& line) {
  CFX_Path path;
  if (spec == "-") {
    return path;
  }
  if (spec[0] == '@') {
    const auto it = NamedPaths().find(spec.substr(1));
    if (it == NamedPaths().end()) {
      Die("unknown path '" + spec + "'", line);
    }
    return MakePath(it->second, line);
  }
  for (const std::string& point : Split(spec, ';')) {
    const std::vector<std::string> parts = Split(point, ':');
    if (parts.size() != 3 || parts[0].size() != 1) {
      Die("bad point '" + point + "'", line);
    }
    CFX_Path::Point::Type type;
    switch (parts[0][0] | 0x20) {
      case 'm':
        type = CFX_Path::Point::Type::kMove;
        break;
      case 'l':
        type = CFX_Path::Point::Type::kLine;
        break;
      case 'b':
        type = CFX_Path::Point::Type::kBezier;
        break;
      default:
        Die("bad point '" + point + "'", line);
    }
    path.AppendPoint(CFX_PointF(Float(parts[1], line), Float(parts[2], line)),
                     type);
    if ((parts[0][0] & 0x20) == 0) {
      path.GetPoints().back().close_figure_ = true;
    }
  }
  return path;
}

// "-" is no matrix. Otherwise "a,b,c,d,e,f".
bool MakeMatrix(const std::string& spec,
                const std::string& line,
                CFX_Matrix* matrix) {
  if (spec == "-") {
    return false;
  }
  const std::vector<std::string> parts = Split(spec, ',');
  if (parts.size() != 6) {
    Die("bad matrix '" + spec + "'", line);
  }
  *matrix = CFX_Matrix(Float(parts[0], line), Float(parts[1], line),
                       Float(parts[2], line), Float(parts[3], line),
                       Float(parts[4], line), Float(parts[5], line));
  return true;
}

// "-" is no graph state. Otherwise "cap,join,miter,width,phase,dashes": cap
// and join are the numbers of the enums, dashes is "-" or the lengths with
// ':' between them.
bool MakeGraphState(const std::string& spec,
                    const std::string& line,
                    CFX_GraphStateData* graph_state) {
  if (spec == "-") {
    return false;
  }
  const std::vector<std::string> parts = Split(spec, ',');
  if (parts.size() != 6) {
    Die("bad graph state '" + spec + "'", line);
  }
  graph_state->set_line_cap(
      static_cast<CFX_GraphStateData::LineCap>(Int(parts[0], line)));
  graph_state->set_line_join(
      static_cast<CFX_GraphStateData::LineJoin>(Int(parts[1], line)));
  graph_state->set_miter_limit(Float(parts[2], line));
  graph_state->set_line_width(Float(parts[3], line));
  graph_state->set_dash_phase(Float(parts[4], line));
  std::vector<float> dashes;
  if (parts[5] != "-") {
    for (const std::string& dash : Split(parts[5], ':')) {
      dashes.push_back(Float(dash, line));
    }
  }
  graph_state->set_dash_array(std::move(dashes));
  return true;
}

// The fill type is n, e or w (none, even-odd, winding). The flags are a sum
// of 1 aliased_path, 2 full_cover, 4 zero_area, 8 stroke_text_mode,
// 16 adjust_stroke, 32 rect_aa, 64 stroke, 128 text_mode.
CFX_FillRenderOptions MakeFillOptions(const std::string& type,
                                      int flags,
                                      const std::string& line) {
  CFX_FillRenderOptions options;
  if (type == "n") {
    options.fill_type = CFX_FillRenderOptions::FillType::kNoFill;
  } else if (type == "e") {
    options.fill_type = CFX_FillRenderOptions::FillType::kEvenOdd;
  } else if (type == "w") {
    options.fill_type = CFX_FillRenderOptions::FillType::kWinding;
  } else {
    Die("bad fill type", line);
  }
  options.aliased_path = (flags & 1) != 0;
  options.full_cover = (flags & 2) != 0;
  options.zero_area = (flags & 4) != 0;
  options.stroke_text_mode = (flags & 8) != 0;
  options.adjust_stroke = (flags & 16) != 0;
  options.rect_aa = (flags & 32) != 0;
  options.stroke = (flags & 64) != 0;
  options.text_mode = (flags & 128) != 0;
  return options;
}

// A sum of 1 bInterpolateBilinear, 2 bHalftone, 4 bNoSmoothing, 8 bLossy.
FXDIB_ResampleOptions MakeResampleOptions(int opts) {
  FXDIB_ResampleOptions options;
  options.bInterpolateBilinear = (opts & 1) != 0;
  options.bHalftone = (opts & 2) != 0;
  options.bNoSmoothing = (opts & 4) != 0;
  options.bLossy = (opts & 8) != 0;
  return options;
}

BlendMode MakeBlend(const std::string& text, const std::string& line) {
  const int blend = Int(text, line);
  if (blend < 0 || blend > static_cast<int>(BlendMode::kLast)) {
    Die("bad blend mode", line);
  }
  return static_cast<BlendMode>(blend);
}

void Put8(std::vector<uint8_t>& out, uint8_t v) {
  out.push_back(v);
}

void Put32(std::vector<uint8_t>& out, uint32_t v) {
  for (int i = 0; i < 4; ++i) {
    out.push_back(static_cast<uint8_t>(v >> (8 * i)));
  }
}

void PutRect(std::vector<uint8_t>& out, const FX_RECT& rect) {
  Put32(out, static_cast<uint32_t>(rect.left));
  Put32(out, static_cast<uint32_t>(rect.top));
  Put32(out, static_cast<uint32_t>(rect.right));
  Put32(out, static_cast<uint32_t>(rect.bottom));
}

void PutPixels(std::vector<uint8_t>& out,
               const RetainPtr<CFX_DIBitmap>& bitmap) {
  pdfium::span<const uint8_t> buffer = bitmap->GetBuffer();
  out.insert(out.end(), buffer.begin(), buffer.end());
}

// Says to pause every time it is asked.
class AlwaysPause final : public PauseIndicatorIface {
 public:
  bool NeedToPauseNow() override { return true; }
};

// Runs the case of `lines` (its "dev" line and its calls) and returns what
// it gave.
std::vector<uint8_t> RunCase(const std::vector<std::string>& lines) {
  if (lines.empty()) {
    Die("empty case", "");
  }
  std::vector<uint8_t> out;
  RetainPtr<CFX_DIBitmap> bitmap;
  RetainPtr<CFX_DIBitmap> backdrop;
  std::unique_ptr<pdfium::CFX_AggDeviceDriver> driver;
  {
    // dev <format> <width> <height> <rgb byte order> <init> <backdrop>
    // The backdrop is "-" (none), "self" (the device bitmap) or what a
    // bitmap of the format and the size of the device is filled with.
    const std::string& line = lines[0];
    std::istringstream in(line);
    std::string op, format, init, back;
    int width, height, rgb_byte_order;
    if (!(in >> op >> format >> width >> height >> rgb_byte_order >> init >>
          back) ||
        op != "dev") {
      Die("bad dev line", line);
    }
    const SourceKind kind = Source(format, line);
    bitmap = pdfium::MakeRetain<CFX_DIBitmap>();
    if (!bitmap->Create(width, height, kind.format)) {
      Die("cannot create the device bitmap", line);
    }
    InitBitmap(bitmap, init, line);
    RetainPtr<CFX_DIBitmap> driver_backdrop;
    if (back == "self") {
      driver_backdrop = bitmap;
    } else if (back != "-") {
      backdrop = pdfium::MakeRetain<CFX_DIBitmap>();
      if (!backdrop->Create(width, height, kind.format)) {
        Die("cannot create the backdrop bitmap", line);
      }
      InitBitmap(backdrop, back, line);
      driver_backdrop = backdrop;
    }
    driver = std::make_unique<pdfium::CFX_AggDeviceDriver>(
        bitmap, rgb_byte_order != 0, driver_backdrop);
  }

  for (size_t i = 1; i < lines.size(); ++i) {
    const std::string& line = lines[i];
    std::istringstream in(line);
    std::string op;
    in >> op;
    if (op == "save") {
      driver->SaveState();
    } else if (op == "restore") {
      // restore <keep saved>
      int keep;
      if (!(in >> keep)) {
        Die("bad call", line);
      }
      driver->RestoreState(keep != 0);
    } else if (op == "clipfill") {
      // clipfill <path> <matrix> <fill type> <flags>   -> u8 returned
      std::string path_spec, matrix_spec, type;
      int flags;
      if (!(in >> path_spec >> matrix_spec >> type >> flags)) {
        Die("bad call", line);
      }
      const CFX_Path path = MakePath(path_spec, line);
      CFX_Matrix matrix;
      const bool has_matrix = MakeMatrix(matrix_spec, line, &matrix);
      Put8(out, driver->SetClip_PathFill(path, has_matrix ? &matrix : nullptr,
                                         MakeFillOptions(type, flags, line)));
    } else if (op == "clipstroke") {
      // clipstroke <path> <matrix> <graph state>   -> u8 returned
      std::string path_spec, matrix_spec, gs_spec;
      if (!(in >> path_spec >> matrix_spec >> gs_spec)) {
        Die("bad call", line);
      }
      const CFX_Path path = MakePath(path_spec, line);
      CFX_Matrix matrix;
      const bool has_matrix = MakeMatrix(matrix_spec, line, &matrix);
      CFX_GraphStateData graph_state;
      if (!MakeGraphState(gs_spec, line, &graph_state)) {
        Die("a stroke clip wants a graph state", line);
      }
      Put8(out, driver->SetClip_PathStroke(
                    path, has_matrix ? &matrix : nullptr, &graph_state));
    } else if (op == "draw") {
      // draw <path> <matrix> <graph state> <fill argb> <stroke argb>
      //      <group knockout> <fill type> <flags>   -> u8 returned
      std::string path_spec, matrix_spec, gs_spec, fill, stroke, type;
      int knockout, flags;
      if (!(in >> path_spec >> matrix_spec >> gs_spec >> fill >> stroke >>
            knockout >> type >> flags)) {
        Die("bad call", line);
      }
      const CFX_Path path = MakePath(path_spec, line);
      CFX_Matrix matrix;
      const bool has_matrix = MakeMatrix(matrix_spec, line, &matrix);
      CFX_GraphStateData graph_state;
      const bool has_gs = MakeGraphState(gs_spec, line, &graph_state);
      Put8(out, driver->DrawPath(path, has_matrix ? &matrix : nullptr,
                                 has_gs ? &graph_state : nullptr,
                                 Hex(fill, line), Hex(stroke, line),
                                 knockout != 0,
                                 MakeFillOptions(type, flags, line)));
    } else if (op == "fillrect") {
      // fillrect <left> <top> <right> <bottom> <argb>   -> u8 returned
      int l, t, r, b;
      std::string color;
      if (!(in >> l >> t >> r >> b >> color)) {
        Die("bad call", line);
      }
      Put8(out, driver->FillRect(FX_RECT(l, t, r, b), Hex(color, line)));
    } else if (op == "getdibits") {
      // getdibits <bitmap> <left> <top>
      //   -> u8 returned, the bytes of the bitmap
      // The bitmap is one of the generator; the device is copied into it.
      std::string spec;
      int left, top;
      if (!(in >> spec >> left >> top)) {
        Die("bad call", line);
      }
      RetainPtr<CFX_DIBitmap> dest = MakeSource(spec, line);
      Put8(out, driver->GetDIBits(dest, left, top));
      PutPixels(out, dest);
    } else if (op == "setdibits") {
      // setdibits <bitmap> <argb> <src left> <src top> <src right>
      //           <src bottom> <left> <top> <blend>   -> u8 returned
      std::string spec, color, blend;
      int l, t, r, b, left, top;
      if (!(in >> spec >> color >> l >> t >> r >> b >> left >> top >> blend)) {
        Die("bad call", line);
      }
      Put8(out, driver->SetDIBits(MakeSource(spec, line), Hex(color, line),
                                  FX_RECT(l, t, r, b), left, top,
                                  MakeBlend(blend, line)));
    } else if (op == "stretch") {
      // stretch <bitmap> <argb> <left> <top> <width> <height> <clip left>
      //         <clip top> <clip right> <clip bottom> <options> <blend>
      //   -> u8 returned
      std::string spec, color, blend;
      int left, top, width, height, l, t, r, b, opts;
      if (!(in >> spec >> color >> left >> top >> width >> height >> l >> t >>
            r >> b >> opts >> blend)) {
        Die("bad call", line);
      }
      const FX_RECT clip(l, t, r, b);
      Put8(out, driver->StretchDIBits(MakeSource(spec, line), Hex(color, line),
                                      left, top, width, height, &clip,
                                      MakeResampleOptions(opts),
                                      MakeBlend(blend, line)));
    } else if (op == "start") {
      // start <bitmap> <alpha> <argb> <matrix> <options> <blend> <pause>
      //   -> u8 the result, u8 whether there is a continuation, u32 how
      //      often ContinueDIBits() returned true
      // With pause 1 ContinueDIBits() is given an indicator that always
      // wants to pause, and it is called until it returns false.
      std::string spec, alpha, color, matrix_spec, blend;
      int opts, pause;
      if (!(in >> spec >> alpha >> color >> matrix_spec >> opts >> blend >>
            pause)) {
        Die("bad call", line);
      }
      CFX_Matrix matrix;
      if (!MakeMatrix(matrix_spec, line, &matrix)) {
        Die("an image wants a matrix", line);
      }
      RenderDeviceDriverIface::StartResult result = driver->StartDIBits(
          MakeSource(spec, line), Float(alpha, line), Hex(color, line), matrix,
          MakeResampleOptions(opts), MakeBlend(blend, line));
      Put8(out, static_cast<uint8_t>(result.result));
      Put8(out, result.continuation ? 1 : 0);
      uint32_t paused = 0;
      if (result.continuation) {
        AlwaysPause indicator;
        while (driver->ContinueDIBits(result.continuation.get(),
                                      pause ? &indicator : nullptr)) {
          if (++paused > 1000000) {
            Die("ContinueDIBits() does not end", line);
          }
        }
      }
      Put32(out, paused);
    } else if (op == "mulalpha") {
      // mulalpha <alpha>   -> u8 returned
      std::string alpha;
      if (!(in >> alpha)) {
        Die("bad call", line);
      }
      Put8(out, driver->MultiplyAlpha(Float(alpha, line)));
    } else if (op == "mulmask") {
      // mulmask <bitmap>   -> u8 returned
      std::string spec;
      if (!(in >> spec)) {
        Die("bad call", line);
      }
      Put8(out, driver->MultiplyAlphaMask(MakeSource(spec, line)));
    } else if (op == "clear") {
      // clear <argb>
      std::string color;
      if (!(in >> color)) {
        Die("bad call", line);
      }
      driver->Clear(Hex(color, line));
    } else if (op == "clipbox") {
      // clipbox   -> the clip box
      PutRect(out, driver->GetClipBox());
    } else if (op == "caps") {
      // caps   -> u8 the device type, u8 each of the six capabilities,
      //           u32 width, u32 height, u32 bits per pixel, u32 the driver
      //           type, u8 whether GetBackDrop() returns a bitmap
      Put8(out, static_cast<uint8_t>(driver->GetDeviceType()));
      Put8(out, driver->RenderCapGetBits());
      Put8(out, driver->RenderCapAlphaImage());
      Put8(out, driver->RenderCapBlendMode());
      Put8(out, driver->RenderCapSoftClip());
      Put8(out, driver->RenderCapAlphaOutput());
      Put8(out, driver->RenderCapByteMaskOutput());
      Put32(out, static_cast<uint32_t>(driver->GetPixelWidth()));
      Put32(out, static_cast<uint32_t>(driver->GetPixelHeight()));
      Put32(out, static_cast<uint32_t>(driver->GetBitsPerPixel()));
      Put32(out, static_cast<uint32_t>(driver->GetDriverType()));
      Put8(out, driver->GetBackDrop() ? 1 : 0);
    } else {
      Die("unknown call", line);
    }
  }

  PutPixels(out, bitmap);
  if (backdrop) {
    PutPixels(out, backdrop);
  }
  PutRect(out, driver->GetClipBox());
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
  std::string name;
  std::vector<std::string> lines;
  size_t count = 0;
  size_t trapped = 0;
  while (std::getline(cases, line)) {
    if (line.empty() || line[0] == '#') {
      continue;
    }
    if (line.rfind("path ", 0) == 0) {
      // path <name> <points>
      const size_t space = line.find(' ', 5);
      if (space == std::string::npos) {
        Die("bad path line", line);
      }
      NamedPaths()[line.substr(5, space - 5)] = line.substr(space + 1);
      continue;
    }
    if (line.rfind("case ", 0) == 0) {
      name = line.substr(5);
      lines.clear();
      continue;
    }
    if (line != "end") {
      lines.push_back(line);
      continue;
    }

    int fds[2];
    if (pipe(fds) != 0) {
      Die("pipe", name);
    }
    fflush(nullptr);
    const pid_t pid = fork();
    if (pid < 0) {
      Die("fork", name);
    }
    if (pid == 0) {
      close(fds[0]);
      const std::vector<uint8_t> record = RunCase(lines);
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
      Die("waitpid", name);
    }
    if (WIFEXITED(status) && WEXITSTATUS(status) == 0) {
      out.push_back(0);
      Put32(out, static_cast<uint32_t>(record.size()));
      out.insert(out.end(), record.begin(), record.end());
    } else if (WIFEXITED(status) && WEXITSTATUS(status) == 1) {
      // Die() in the child: the case itself is wrong.
      fprintf(stderr, "driver: in case %s\n", name.c_str());
      return 1;
    } else {
      fprintf(stderr, "driver: the original traps in case %s\n", name.c_str());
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
  fprintf(stderr, "driver: %zu cases, %zu of them trap, %zu bytes\n", count,
          trapped, out.size());
  return 0;
}
