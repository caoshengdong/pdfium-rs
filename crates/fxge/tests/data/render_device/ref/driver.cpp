// Reference driver for the Rust port of PDFium's CFX_RenderDevice.
//
// It is built from the original C++ of PDFium (see build.sh), reads the
// cases that gen_cases.py writes (which describes them), runs the calls of
// each case on a CFX_RenderDevice over a fresh bitmap, with PDFium's AGG
// driver under it, and writes what came of it to the file of expected
// results. crates/fxge/tests/render_device_reference.rs reads the same
// cases, runs them through the port and asserts the same bytes.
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
//   u8   whether a device was made (it always is: where the original makes
//        none it stops)
//   what the calls of the case gave, one after the other (see RunCase for
//   what each call writes; after every call the clip box that the device
//   holds, 4 x i32, and among it all what a WrappedDriver writes when it
//   is called), then the clip box of the device once more, of the device
//   bitmap its width, height, pitch and bits per pixel (4 x u32), whether
//   it has alpha and whether it is a mask (2 x u8) and its bytes
//   (height * pitch), the bytes of the backdrop bitmap if it is a bitmap
//   of its own, and the clip box of the driver.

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
#include "core/fxge/cfx_color.h"
#include "core/fxge/cfx_fillrenderoptions.h"
#include "core/fxge/cfx_graphstatedata.h"
#include "core/fxge/cfx_path.h"
#include "core/fxge/cfx_renderdevice.h"
#include "core/fxge/dib/cfx_dibitmap.h"
#include "core/fxge/dib/fx_dib.h"
#include "core/fxge/renderdevicedriver_iface.h"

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


// "-" is no colour (a transparent one). Otherwise "t", "g,<gray>",
// "r,<red>,<green>,<blue>" or "c,<cyan>,<magenta>,<yellow>,<black>".
CFX_Color MakeColor(const std::string& spec, const std::string& line) {
  CFX_Color color;
  if (spec == "-" || spec == "t") {
    return color;
  }
  const std::vector<std::string> parts = Split(spec, ',');
  static const size_t kCounts[3] = {2, 4, 5};
  int type = -1;
  if (parts[0] == "g") type = 0;
  if (parts[0] == "r") type = 1;
  if (parts[0] == "c") type = 2;
  if (type < 0 || parts.size() != kCounts[type]) {
    Die("bad colour '" + spec + "'", line);
  }
  static const CFX_Color::Type kTypes[3] = {
      CFX_Color::Type::kGray, CFX_Color::Type::kRGB, CFX_Color::Type::kCMYK};
  color.nColorType = kTypes[type];
  color.fColor1 = Float(parts[1], line);
  if (type >= 1) {
    color.fColor2 = Float(parts[2], line);
    color.fColor3 = Float(parts[3], line);
  }
  if (type == 2) {
    color.fColor4 = Float(parts[4], line);
  }
  return color;
}

// "l,b,r,t": a CFX_FloatRect.
CFX_FloatRect MakeFloatRect(const std::string& spec, const std::string& line) {
  const std::vector<std::string> parts = Split(spec, ',');
  if (parts.size() != 4) {
    Die("bad rectangle '" + spec + "'", line);
  }
  return CFX_FloatRect(Float(parts[0], line), Float(parts[1], line),
                       Float(parts[2], line), Float(parts[3], line));
}

void PutFloat(std::vector<uint8_t>& out, float value) {
  uint32_t bits;
  memcpy(&bits, &value, sizeof(bits));
  Put32(out, bits);
}

// What the driver was called with, for the trace of WrappedDriver.
void LogPath(std::vector<uint8_t>& out, const CFX_Path& path) {
  // u32 the number of points; of each u8 its type (0 line, 1 bezier,
  // 2 move), u8 whether it closes its figure, and the bits of x and y.
  Put32(out, static_cast<uint32_t>(path.GetPoints().size()));
  for (const CFX_Path::Point& point : path.GetPoints()) {
    Put8(out, static_cast<uint8_t>(point.type_));
    Put8(out, point.close_figure_);
    PutFloat(out, point.point_.x);
    PutFloat(out, point.point_.y);
  }
}

void LogMatrix(std::vector<uint8_t>& out, const CFX_Matrix* matrix) {
  // u8 whether there is one; if so, the bits of its six numbers.
  Put8(out, matrix ? 1 : 0);
  if (matrix) {
    PutFloat(out, matrix->a);
    PutFloat(out, matrix->b);
    PutFloat(out, matrix->c);
    PutFloat(out, matrix->d);
    PutFloat(out, matrix->e);
    PutFloat(out, matrix->f);
  }
}

void LogGraphState(std::vector<uint8_t>& out,
                   const CFX_GraphStateData* graph_state) {
  // u8 whether there is one; if so, u8 cap, u8 join, the bits of the
  // width, the miter limit and the dash phase, u32 the number of dashes
  // and the bits of each.
  Put8(out, graph_state ? 1 : 0);
  if (graph_state) {
    Put8(out, static_cast<uint8_t>(graph_state->line_cap()));
    Put8(out, static_cast<uint8_t>(graph_state->line_join()));
    PutFloat(out, graph_state->line_width());
    PutFloat(out, graph_state->miter_limit());
    PutFloat(out, graph_state->dash_phase());
    Put32(out, static_cast<uint32_t>(graph_state->dash_array().size()));
    for (float dash : graph_state->dash_array()) {
      PutFloat(out, dash);
    }
  }
}

void LogFillOptions(std::vector<uint8_t>& out,
                    const CFX_FillRenderOptions& options) {
  // u8 the fill type, u8 the flags as MakeFillOptions() takes them.
  Put8(out, static_cast<uint8_t>(options.fill_type));
  Put8(out, (options.aliased_path ? 1 : 0) | (options.full_cover ? 2 : 0) |
                (options.zero_area ? 4 : 0) |
                (options.stroke_text_mode ? 8 : 0) |
                (options.adjust_stroke ? 16 : 0) | (options.rect_aa ? 32 : 0) |
                (options.stroke ? 64 : 0) | (options.text_mode ? 128 : 0));
}

void LogResampleOptions(std::vector<uint8_t>& out,
                        const FXDIB_ResampleOptions& options) {
  // u8 the options as MakeResampleOptions() takes them.
  Put8(out, (options.bInterpolateBilinear ? 1 : 0) |
                (options.bHalftone ? 2 : 0) | (options.bNoSmoothing ? 4 : 0) |
                (options.bLossy ? 8 : 0));
}

void LogSource(std::vector<uint8_t>& out, const CFX_DIBBase& bitmap) {
  // u32 width, u32 height, u32 bits per pixel, u8 whether it has alpha,
  // u8 whether it is a mask.
  Put32(out, static_cast<uint32_t>(bitmap.GetWidth()));
  Put32(out, static_cast<uint32_t>(bitmap.GetHeight()));
  Put32(out, static_cast<uint32_t>(bitmap.GetBPP()));
  Put8(out, bitmap.IsAlphaFormat());
  Put8(out, bitmap.IsMaskFormat());
}

// What a device is made over when the "dev" line asks for a driver of its
// own (CFX_RenderDevice::CreateWithDriver): PDFium's AGG driver, with the
// answers that `flags` change. A sum of
//   1    RenderCapGetBits() is false
//   2    RenderCapAlphaImage() is false
//   4    RenderCapBlendMode() is false
//   8    GetDriverType() is 0
//   16   DrawCosmeticLine() draws nothing, writes 0xc1, the bits of the four
//        coordinates and the colour to the record and returns true
//   32   FillRect() draws nothing, writes 0xf1, the rectangle and the colour
//        to the record and returns false
//   64   RenderCapAlphaOutput() is false
//   128  RenderCapByteMaskOutput() is true
//   256  every call that draws, clips or reads is written to the record
//        before it is handed on: a byte that says which (0xd0 and up, see
//        the functions below) and what it was called with
//   512  SetBaseClip() clips the AGG driver to the rectangle (the AGG
//        driver itself has no base clip and does nothing), so that the
//        clip box of the driver changes where that of the device does not
// These are the branches of CFX_RenderDevice that the AGG driver alone
// never takes.
class WrappedDriver final : public RenderDeviceDriverIface {
 public:
  WrappedDriver(std::unique_ptr<pdfium::CFX_AggDeviceDriver> inner,
                int flags,
                std::vector<uint8_t>* out)
      : inner_(std::move(inner)), flags_(flags), out_(out) {}

  DeviceType GetDeviceType() const override { return inner_->GetDeviceType(); }
  bool RenderCapGetBits() const override {
    return !(flags_ & 1) && inner_->RenderCapGetBits();
  }
  bool RenderCapAlphaImage() const override {
    return !(flags_ & 2) && inner_->RenderCapAlphaImage();
  }
  bool RenderCapBlendMode() const override {
    return !(flags_ & 4) && inner_->RenderCapBlendMode();
  }
  bool RenderCapSoftClip() const override {
    return inner_->RenderCapSoftClip();
  }
  bool RenderCapAlphaOutput() const override {
    return !(flags_ & 64) && inner_->RenderCapAlphaOutput();
  }
  bool RenderCapByteMaskOutput() const override {
    return (flags_ & 128) || inner_->RenderCapByteMaskOutput();
  }
  int GetPixelWidth() const override { return inner_->GetPixelWidth(); }
  int GetPixelHeight() const override { return inner_->GetPixelHeight(); }
  int GetBitsPerPixel() const override { return inner_->GetBitsPerPixel(); }
  void Clear(uint32_t color) override {
    if (flags_ & 256) {
      Put8(*out_, 0xd0);
      Put32(*out_, color);
    }
    inner_->Clear(color);
  }
  void SaveState() override {
    if (flags_ & 256) {
      Put8(*out_, 0xd1);
    }
    inner_->SaveState();
  }
  void RestoreState(bool bKeepSaved) override {
    if (flags_ & 256) {
      Put8(*out_, 0xd2);
      Put8(*out_, bKeepSaved);
    }
    inner_->RestoreState(bKeepSaved);
  }
  void SetBaseClip(const FX_RECT& rect) override {
    if (flags_ & 256) {
      Put8(*out_, 0xd3);
      PutRect(*out_, rect);
    }
    if (flags_ & 512) {
      CFX_Path path;
      path.AppendRect(rect.left, rect.bottom, rect.right, rect.top);
      inner_->SetClip_PathFill(path, nullptr,
                               CFX_FillRenderOptions::WindingOptions());
      return;
    }
    inner_->SetBaseClip(rect);
  }
  bool SetClip_PathFill(const CFX_Path& path,
                        const CFX_Matrix* pObject2Device,
                        const CFX_FillRenderOptions& fill_options) override {
    if (flags_ & 256) {
      Put8(*out_, 0xd4);
      LogPath(*out_, path);
      LogMatrix(*out_, pObject2Device);
      LogFillOptions(*out_, fill_options);
    }
    return inner_->SetClip_PathFill(path, pObject2Device, fill_options);
  }
  bool SetClip_PathStroke(const CFX_Path& path,
                          const CFX_Matrix* pObject2Device,
                          const CFX_GraphStateData* pGraphState) override {
    if (flags_ & 256) {
      Put8(*out_, 0xd5);
      LogPath(*out_, path);
      LogMatrix(*out_, pObject2Device);
      LogGraphState(*out_, pGraphState);
    }
    return inner_->SetClip_PathStroke(path, pObject2Device, pGraphState);
  }
  bool DrawPath(const CFX_Path& path,
                const CFX_Matrix* pObject2Device,
                const CFX_GraphStateData* pGraphState,
                uint32_t fill_color,
                uint32_t stroke_color,
                bool group_knockout,
                const CFX_FillRenderOptions& fill_options) override {
    if (flags_ & 256) {
      Put8(*out_, 0xd6);
      LogPath(*out_, path);
      LogMatrix(*out_, pObject2Device);
      LogGraphState(*out_, pGraphState);
      Put32(*out_, fill_color);
      Put32(*out_, stroke_color);
      Put8(*out_, group_knockout);
      LogFillOptions(*out_, fill_options);
    }
    return inner_->DrawPath(path, pObject2Device, pGraphState, fill_color,
                            stroke_color, group_knockout, fill_options);
  }
  bool FillRect(const FX_RECT& rect, uint32_t fill_color) override {
    if (flags_ & 32) {
      Put8(*out_, 0xf1);
      PutRect(*out_, rect);
      Put32(*out_, fill_color);
      return false;
    }
    if (flags_ & 256) {
      Put8(*out_, 0xd7);
      PutRect(*out_, rect);
      Put32(*out_, fill_color);
    }
    return inner_->FillRect(rect, fill_color);
  }
  bool DrawCosmeticLine(const CFX_PointF& ptMoveTo,
                        const CFX_PointF& ptLineTo,
                        uint32_t color) override {
    if (flags_ & 16) {
      Put8(*out_, 0xc1);
      PutFloat(*out_, ptMoveTo.x);
      PutFloat(*out_, ptMoveTo.y);
      PutFloat(*out_, ptLineTo.x);
      PutFloat(*out_, ptLineTo.y);
      Put32(*out_, color);
      return true;
    }
    if (flags_ & 256) {
      Put8(*out_, 0xdf);
      PutFloat(*out_, ptMoveTo.x);
      PutFloat(*out_, ptMoveTo.y);
      PutFloat(*out_, ptLineTo.x);
      PutFloat(*out_, ptLineTo.y);
      Put32(*out_, color);
    }
    return inner_->DrawCosmeticLine(ptMoveTo, ptLineTo, color);
  }
  FX_RECT GetClipBox() const override { return inner_->GetClipBox(); }
  bool GetDIBits(RetainPtr<CFX_DIBitmap> bitmap,
                 int left,
                 int top) const override {
    if (flags_ & 256) {
      Put8(*out_, 0xd8);
      LogSource(*out_, *bitmap);
      Put32(*out_, static_cast<uint32_t>(left));
      Put32(*out_, static_cast<uint32_t>(top));
    }
    return inner_->GetDIBits(std::move(bitmap), left, top);
  }
  RetainPtr<const CFX_DIBitmap> GetBackDrop() const override {
    return inner_->GetBackDrop();
  }
  bool SetDIBits(RetainPtr<const CFX_DIBBase> bitmap,
                 uint32_t color,
                 const FX_RECT& src_rect,
                 int dest_left,
                 int dest_top,
                 BlendMode blend_type) override {
    if (flags_ & 256) {
      Put8(*out_, 0xd9);
      LogSource(*out_, *bitmap);
      Put32(*out_, color);
      PutRect(*out_, src_rect);
      Put32(*out_, static_cast<uint32_t>(dest_left));
      Put32(*out_, static_cast<uint32_t>(dest_top));
      Put8(*out_, static_cast<uint8_t>(blend_type));
    }
    return inner_->SetDIBits(std::move(bitmap), color, src_rect, dest_left,
                             dest_top, blend_type);
  }
  bool StretchDIBits(RetainPtr<const CFX_DIBBase> bitmap,
                     uint32_t color,
                     int dest_left,
                     int dest_top,
                     int dest_width,
                     int dest_height,
                     const FX_RECT* pClipRect,
                     const FXDIB_ResampleOptions& options,
                     BlendMode blend_type) override {
    if (flags_ & 256) {
      Put8(*out_, 0xda);
      LogSource(*out_, *bitmap);
      Put32(*out_, color);
      Put32(*out_, static_cast<uint32_t>(dest_left));
      Put32(*out_, static_cast<uint32_t>(dest_top));
      Put32(*out_, static_cast<uint32_t>(dest_width));
      Put32(*out_, static_cast<uint32_t>(dest_height));
      Put8(*out_, pClipRect ? 1 : 0);
      if (pClipRect) {
        PutRect(*out_, *pClipRect);
      }
      LogResampleOptions(*out_, options);
      Put8(*out_, static_cast<uint8_t>(blend_type));
    }
    return inner_->StretchDIBits(std::move(bitmap), color, dest_left, dest_top,
                                 dest_width, dest_height, pClipRect, options,
                                 blend_type);
  }
  StartResult StartDIBits(RetainPtr<const CFX_DIBBase> bitmap,
                          float alpha,
                          uint32_t color,
                          const CFX_Matrix& matrix,
                          const FXDIB_ResampleOptions& options,
                          BlendMode blend_type) override {
    if (flags_ & 256) {
      Put8(*out_, 0xdb);
      LogSource(*out_, *bitmap);
      PutFloat(*out_, alpha);
      Put32(*out_, color);
      LogMatrix(*out_, &matrix);
      LogResampleOptions(*out_, options);
      Put8(*out_, static_cast<uint8_t>(blend_type));
    }
    return inner_->StartDIBits(std::move(bitmap), alpha, color, matrix,
                               options, blend_type);
  }
  bool ContinueDIBits(Continuation* continuation,
                      PauseIndicatorIface* pPause) override {
    if (flags_ & 256) {
      Put8(*out_, 0xdc);
      Put8(*out_, pPause ? 1 : 0);
    }
    return inner_->ContinueDIBits(continuation, pPause);
  }
  int GetDriverType() const override {
    return (flags_ & 8) ? 0 : inner_->GetDriverType();
  }
  bool MultiplyAlpha(float alpha) override {
    if (flags_ & 256) {
      Put8(*out_, 0xdd);
      PutFloat(*out_, alpha);
    }
    return inner_->MultiplyAlpha(alpha);
  }
  bool MultiplyAlphaMask(RetainPtr<const CFX_DIBitmap> mask) override {
    if (flags_ & 256) {
      Put8(*out_, 0xde);
      LogSource(*out_, *mask);
    }
    return inner_->MultiplyAlphaMask(std::move(mask));
  }

 private:
  std::unique_ptr<pdfium::CFX_AggDeviceDriver> inner_;
  const int flags_;
  std::vector<uint8_t>* const out_;
};

// Of a bitmap its width, height, pitch and bits per pixel, whether it has
// alpha and whether it is a mask.
void PutFormat(std::vector<uint8_t>& out,
               const RetainPtr<CFX_DIBitmap>& bitmap) {
  Put32(out, static_cast<uint32_t>(bitmap->GetWidth()));
  Put32(out, static_cast<uint32_t>(bitmap->GetHeight()));
  Put32(out, static_cast<uint32_t>(bitmap->GetPitch()));
  Put32(out, static_cast<uint32_t>(bitmap->GetBPP()));
  Put8(out, bitmap->IsAlphaFormat());
  Put8(out, bitmap->IsMaskFormat());
}

// Runs the case of `lines` (its "dev" line and its calls) and returns what
// it gave.
std::vector<uint8_t> RunCase(const std::vector<std::string>& lines) {
  if (lines.empty()) {
    Die("empty case", "");
  }
  std::vector<uint8_t> out;
  RetainPtr<CFX_DIBitmap> bitmap;
  RetainPtr<CFX_DIBitmap> backdrop;
  std::unique_ptr<CFX_RenderDevice> device;
  {
    // dev <format> <width> <height> <rgb byte order> <init> <backdrop> <wrap>
    // The backdrop is "-" (none), "self" (the device bitmap) or what a
    // bitmap of the format and the size of the device is filled with. With
    // "-" for <wrap> the device is made with CreateForBitmap(); with a
    // number it is made with CreateWithDriver(), over a WrappedDriver with
    // these flags.
    const std::string& line = lines[0];
    std::istringstream in(line);
    std::string op, format, init, back, wrap;
    int width, height, rgb_byte_order;
    if (!(in >> op >> format >> width >> height >> rgb_byte_order >> init >>
          back >> wrap) ||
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
    if (wrap == "-") {
      device = CFX_RenderDevice::CreateForBitmap(bitmap, driver_backdrop,
                                                 rgb_byte_order != 0);
    } else {
      device = CFX_RenderDevice::CreateWithDriver(
          std::make_unique<WrappedDriver>(
              std::make_unique<pdfium::CFX_AggDeviceDriver>(
                  bitmap, rgb_byte_order != 0, driver_backdrop),
              Int(wrap, line), &out));
    }
    // u8 whether there is a device; without one the record ends here.
    Put8(out, device ? 1 : 0);
    if (!device) {
      return out;
    }
  }

  // The StateRestorers of the "scope" calls that have not ended.
  std::vector<std::unique_ptr<CFX_RenderDevice::StateRestorer>> scopes;

  for (size_t i = 1; i < lines.size(); ++i) {
    const std::string& line = lines[i];
    std::istringstream in(line);
    std::string op;
    in >> op;
    if (op == "save") {
      device->SaveState();
    } else if (op == "restore") {
      // restore <keep saved>
      int keep;
      if (!(in >> keep)) {
        Die("bad call", line);
      }
      device->RestoreState(keep != 0);
    } else if (op == "scope") {
      // scope: a StateRestorer is made, which lives until "endscope" (or
      // the end of the case).
      scopes.push_back(
          std::make_unique<CFX_RenderDevice::StateRestorer>(device.get()));
    } else if (op == "endscope") {
      if (scopes.empty()) {
        Die("no scope to end", line);
      }
      scopes.pop_back();
    } else if (op == "knockout") {
      // knockout <0 or 1>: SetGroupKnockout()
      int knockout;
      if (!(in >> knockout)) {
        Die("bad call", line);
      }
      device->SetGroupKnockout(knockout != 0);
    } else if (op == "baseclip") {
      // baseclip <left> <top> <right> <bottom>
      int l, t, r, b;
      if (!(in >> l >> t >> r >> b)) {
        Die("bad call", line);
      }
      device->SetBaseClip(FX_RECT(l, t, r, b));
    } else if (op == "cliprect") {
      // cliprect <left> <top> <right> <bottom>   -> u8 returned
      int l, t, r, b;
      if (!(in >> l >> t >> r >> b)) {
        Die("bad call", line);
      }
      Put8(out, device->SetClip_Rect(FX_RECT(l, t, r, b)));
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
      Put8(out, device->SetClip_PathFill(path, has_matrix ? &matrix : nullptr,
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
      Put8(out, device->SetClip_PathStroke(
                    path, has_matrix ? &matrix : nullptr, &graph_state));
    } else if (op == "draw") {
      // draw <path> <matrix> <graph state> <fill argb> <stroke argb>
      //      <fill type> <flags>   -> u8 returned
      std::string path_spec, matrix_spec, gs_spec, fill, stroke, type;
      int flags;
      if (!(in >> path_spec >> matrix_spec >> gs_spec >> fill >> stroke >>
            type >> flags)) {
        Die("bad call", line);
      }
      const CFX_Path path = MakePath(path_spec, line);
      CFX_Matrix matrix;
      const bool has_matrix = MakeMatrix(matrix_spec, line, &matrix);
      CFX_GraphStateData graph_state;
      const bool has_gs = MakeGraphState(gs_spec, line, &graph_state);
      Put8(out, device->DrawPath(path, has_matrix ? &matrix : nullptr,
                                 has_gs ? &graph_state : nullptr,
                                 Hex(fill, line), Hex(stroke, line),
                                 MakeFillOptions(type, flags, line)));
    } else if (op == "fillrect") {
      // fillrect <left> <top> <right> <bottom> <argb>   -> u8 returned
      int l, t, r, b;
      std::string color;
      if (!(in >> l >> t >> r >> b >> color)) {
        Die("bad call", line);
      }
      Put8(out, device->FillRect(FX_RECT(l, t, r, b), Hex(color, line)));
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
      Put8(out, device->GetDIBits(dest, left, top));
      PutPixels(out, dest);
    } else if (op == "compat") {
      // compat <width> <height>
      //   -> u8 returned by CreateCompatibleBitmap(); if it is 1, what
      //      PutFormat() writes of the bitmap and its bytes
      int width, height;
      if (!(in >> width >> height)) {
        Die("bad call", line);
      }
      auto compatible = pdfium::MakeRetain<CFX_DIBitmap>();
      const bool ok = device->CreateCompatibleBitmap(compatible, width, height);
      Put8(out, ok);
      if (ok) {
        PutFormat(out, compatible);
        PutPixels(out, compatible);
      }
    } else if (op == "setdibits") {
      // setdibits <bitmap> <left> <top>   -> u8 returned
      std::string spec;
      int left, top;
      if (!(in >> spec >> left >> top)) {
        Die("bad call", line);
      }
      Put8(out, device->SetDIBits(MakeSource(spec, line), left, top));
    } else if (op == "setblend") {
      // setblend <bitmap> <left> <top> <blend>   -> u8 returned
      std::string spec, blend;
      int left, top;
      if (!(in >> spec >> left >> top >> blend)) {
        Die("bad call", line);
      }
      Put8(out, device->SetDIBitsWithBlend(MakeSource(spec, line), left, top,
                                           MakeBlend(blend, line)));
    } else if (op == "stretch") {
      // stretch <bitmap> <left> <top> <width> <height>   -> u8 returned
      std::string spec;
      int left, top, width, height;
      if (!(in >> spec >> left >> top >> width >> height)) {
        Die("bad call", line);
      }
      Put8(out, device->StretchDIBits(MakeSource(spec, line), left, top, width,
                                      height));
    } else if (op == "stretchblend") {
      // stretchblend <bitmap> <left> <top> <width> <height> <options>
      //              <blend>   -> u8 returned
      std::string spec, blend;
      int left, top, width, height, opts;
      if (!(in >> spec >> left >> top >> width >> height >> opts >> blend)) {
        Die("bad call", line);
      }
      Put8(out, device->StretchDIBitsWithFlagsAndBlend(
                    MakeSource(spec, line), left, top, width, height,
                    MakeResampleOptions(opts), MakeBlend(blend, line)));
    } else if (op == "setmask") {
      // setmask <bitmap> <left> <top> <argb>   -> u8 returned
      std::string spec, color;
      int left, top;
      if (!(in >> spec >> left >> top >> color)) {
        Die("bad call", line);
      }
      Put8(out, device->SetBitMask(MakeSource(spec, line), left, top,
                                   Hex(color, line)));
    } else if (op == "stretchmask") {
      // stretchmask <bitmap> <left> <top> <width> <height> <argb>
      //   -> u8 returned
      std::string spec, color;
      int left, top, width, height;
      if (!(in >> spec >> left >> top >> width >> height >> color)) {
        Die("bad call", line);
      }
      Put8(out, device->StretchBitMask(MakeSource(spec, line), left, top, width,
                                       height, Hex(color, line)));
    } else if (op == "stretchmaskflags") {
      // stretchmaskflags <bitmap> <left> <top> <width> <height> <argb>
      //                  <options>   -> u8 returned
      std::string spec, color;
      int left, top, width, height, opts;
      if (!(in >> spec >> left >> top >> width >> height >> color >> opts)) {
        Die("bad call", line);
      }
      Put8(out, device->StretchBitMaskWithFlags(
                    MakeSource(spec, line), left, top, width, height,
                    Hex(color, line), MakeResampleOptions(opts)));
    } else if (op == "start" || op == "startblend") {
      // start <bitmap> <alpha> <argb> <matrix> <options> <pause>
      // startblend <bitmap> <alpha> <argb> <matrix> <options> <pause> <blend>
      //   -> u8 the result, u8 whether there is a continuation, u32 how
      //      often ContinueDIBits() returned true
      // With pause 1 ContinueDIBits() is given an indicator that always
      // wants to pause, and it is called until it returns false.
      std::string spec, alpha, color, matrix_spec, blend;
      int opts, pause;
      if (!(in >> spec >> alpha >> color >> matrix_spec >> opts >> pause)) {
        Die("bad call", line);
      }
      if (op == "startblend" && !(in >> blend)) {
        Die("bad call", line);
      }
      CFX_Matrix matrix;
      if (!MakeMatrix(matrix_spec, line, &matrix)) {
        Die("an image wants a matrix", line);
      }
      RenderDeviceDriverIface::StartResult result =
          op == "start"
              ? device->StartDIBits(MakeSource(spec, line), Float(alpha, line),
                                    Hex(color, line), matrix,
                                    MakeResampleOptions(opts))
              : device->StartDIBitsWithBlend(
                    MakeSource(spec, line), Float(alpha, line),
                    Hex(color, line), matrix, MakeResampleOptions(opts),
                    MakeBlend(blend, line));
      Put8(out, static_cast<uint8_t>(result.result));
      Put8(out, result.continuation ? 1 : 0);
      uint32_t paused = 0;
      if (result.continuation) {
        AlwaysPause indicator;
        while (device->ContinueDIBits(result.continuation.get(),
                                      pause ? &indicator : nullptr)) {
          if (++paused > 1000000) {
            Die("ContinueDIBits() does not end", line);
          }
        }
      }
      Put32(out, paused);
    } else if (op == "drawfillrect") {
      // drawfillrect <matrix> <rect> <colorref>
      std::string matrix_spec, rect, color;
      if (!(in >> matrix_spec >> rect >> color)) {
        Die("bad call", line);
      }
      CFX_Matrix matrix;
      const bool has_matrix = MakeMatrix(matrix_spec, line, &matrix);
      device->DrawFillRect(has_matrix ? &matrix : nullptr,
                           MakeFloatRect(rect, line), Hex(color, line));
    } else if (op == "drawfillrectcolor") {
      // drawfillrectcolor <matrix> <rect> <colour> <transparency>
      std::string matrix_spec, rect, color;
      int transparency;
      if (!(in >> matrix_spec >> rect >> color >> transparency)) {
        Die("bad call", line);
      }
      CFX_Matrix matrix;
      const bool has_matrix = MakeMatrix(matrix_spec, line, &matrix);
      device->DrawFillRect(has_matrix ? &matrix : nullptr,
                           MakeFloatRect(rect, line), MakeColor(color, line),
                           transparency);
    } else if (op == "drawstrokerect") {
      // drawstrokerect <matrix> <rect> <colorref> <width>
      std::string matrix_spec, rect, color, width;
      if (!(in >> matrix_spec >> rect >> color >> width)) {
        Die("bad call", line);
      }
      CFX_Matrix matrix;
      if (!MakeMatrix(matrix_spec, line, &matrix)) {
        Die("this call wants a matrix", line);
      }
      device->DrawStrokeRect(matrix, MakeFloatRect(rect, line),
                             Hex(color, line), Float(width, line));
    } else if (op == "drawstrokeline") {
      // drawstrokeline <matrix> <x1> <y1> <x2> <y2> <colorref> <width>
      std::string matrix_spec, x1, y1, x2, y2, color, width;
      if (!(in >> matrix_spec >> x1 >> y1 >> x2 >> y2 >> color >> width)) {
        Die("bad call", line);
      }
      CFX_Matrix matrix;
      const bool has_matrix = MakeMatrix(matrix_spec, line, &matrix);
      device->DrawStrokeLine(has_matrix ? &matrix : nullptr,
                             CFX_PointF(Float(x1, line), Float(y1, line)),
                             CFX_PointF(Float(x2, line), Float(y2, line)),
                             Hex(color, line), Float(width, line));
    } else if (op == "drawborder") {
      // drawborder <matrix> <rect> <width> <colour> <left top colour>
      //            <right bottom colour> <style> <transparency>
      // The style is the number of the BorderStyle.
      std::string matrix_spec, rect, width, color, left_top, right_bottom;
      int style, transparency;
      if (!(in >> matrix_spec >> rect >> width >> color >> left_top >>
            right_bottom >> style >> transparency) ||
          style < 0 || style > 4) {
        Die("bad call", line);
      }
      CFX_Matrix matrix;
      const bool has_matrix = MakeMatrix(matrix_spec, line, &matrix);
      device->DrawBorder(has_matrix ? &matrix : nullptr,
                         MakeFloatRect(rect, line), Float(width, line),
                         MakeColor(color, line), MakeColor(left_top, line),
                         MakeColor(right_bottom, line),
                         static_cast<BorderStyle>(style), transparency);
    } else if (op == "drawfillarea") {
      // drawfillarea <matrix> <points> <colorref>
      // The points are "<x>:<y>" with ';' between them; there is one at
      // least (without any the original reads the first all the same).
      std::string matrix_spec, points_spec, color;
      if (!(in >> matrix_spec >> points_spec >> color)) {
        Die("bad call", line);
      }
      CFX_Matrix matrix;
      if (!MakeMatrix(matrix_spec, line, &matrix)) {
        Die("this call wants a matrix", line);
      }
      std::vector<CFX_PointF> points;
      for (const std::string& point : Split(points_spec, ';')) {
        const std::vector<std::string> parts = Split(point, ':');
        if (parts.size() != 2) {
          Die("bad point '" + point + "'", line);
        }
        points.emplace_back(Float(parts[0], line), Float(parts[1], line));
      }
      device->DrawFillArea(matrix, points, Hex(color, line));
    } else if (op == "drawshadow") {
      // drawshadow <matrix> <rect> <transparency> <start gray> <end gray>
      std::string matrix_spec, rect;
      int transparency, start_gray, end_gray;
      if (!(in >> matrix_spec >> rect >> transparency >> start_gray >>
            end_gray)) {
        Die("bad call", line);
      }
      CFX_Matrix matrix;
      if (!MakeMatrix(matrix_spec, line, &matrix)) {
        Die("this call wants a matrix", line);
      }
      device->DrawShadow(matrix, MakeFloatRect(rect, line), transparency,
                         start_gray, end_gray);
    } else if (op == "mulalpha") {
      // mulalpha <alpha>   -> u8 returned
      std::string alpha;
      if (!(in >> alpha)) {
        Die("bad call", line);
      }
      Put8(out, device->MultiplyAlpha(Float(alpha, line)));
    } else if (op == "mulmask") {
      // mulmask <bitmap>   -> u8 returned
      std::string spec;
      if (!(in >> spec)) {
        Die("bad call", line);
      }
      Put8(out, device->MultiplyAlphaMask(MakeSource(spec, line)));
    } else if (op == "clear") {
      // clear <argb>
      std::string color;
      if (!(in >> color)) {
        Die("bad call", line);
      }
      device->Clear(Hex(color, line));
    } else if (op == "flip") {
      // flip <width> <height> <left> <top>
      //   -> the six numbers of GetFlipMatrix()
      std::string width, height, left, top;
      if (!(in >> width >> height >> left >> top)) {
        Die("bad call", line);
      }
      const CFX_Matrix flip = CFX_RenderDevice::GetFlipMatrix(
          Float(width, line), Float(height, line), Float(left, line),
          Float(top, line));
      PutFloat(out, flip.a);
      PutFloat(out, flip.b);
      PutFloat(out, flip.c);
      PutFloat(out, flip.d);
      PutFloat(out, flip.e);
      PutFloat(out, flip.f);
    } else if (op == "caps") {
      // caps   -> u32 width, u32 height, u8 the device type, u8 each of
      //           RenderCapGetBits(), RenderCapBlendMode(),
      //           RenderCapSoftClip(), RenderCapAlphaOutput() and
      //           CanUseARGBPremul(), u8 whether GetBitmap() returns a
      //           bitmap, u8 whether GetBackDrop() does
      Put32(out, static_cast<uint32_t>(device->GetWidth()));
      Put32(out, static_cast<uint32_t>(device->GetHeight()));
      Put8(out, static_cast<uint8_t>(device->GetDeviceType()));
      Put8(out, device->RenderCapGetBits());
      Put8(out, device->RenderCapBlendMode());
      Put8(out, device->RenderCapSoftClip());
      Put8(out, device->RenderCapAlphaOutput());
      Put8(out, device->CanUseARGBPremul());
      Put8(out, device->GetBitmap() ? 1 : 0);
      Put8(out, device->GetBackDrop() ? 1 : 0);
    } else {
      Die("unknown call", line);
    }
    PutRect(out, device->GetClipBox());
  }

  while (!scopes.empty()) {
    scopes.pop_back();
  }
  PutRect(out, device->GetClipBox());
  PutFormat(out, bitmap);
  PutPixels(out, bitmap);
  if (backdrop) {
    PutPixels(out, backdrop);
  }
  PutRect(out, device->GetDeviceDriver()->GetClipBox());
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
