// Reference driver for the images of core/fpdfapi/page: loads images with
// PDFium's own CPDF_DIB and prints what they are.
//
// usage: driver_images < ../cases_images.txt > ../expected_images.txt
//        driver_images <file.pdf> [first object number]
//
// ../cases_images.txt says what the cases and the answers mean. With a file,
// every image XObject of it is loaded, as the example `images` of this crate
// does with --dump.

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

#include <algorithm>
#include <iostream>
#include <memory>
#include <string>
#include <utility>
#include <vector>

#include "core/fpdfapi/page/cpdf_colorspace.h"
#include "core/fpdfapi/page/cpdf_dib.h"
#include "core/fpdfapi/parser/cpdf_parser.h"
#include "core/fxcodec/jpx/cjpx_decoder.h"
#include "core/fxcrt/cfx_fileaccess_stream.h"
#include "core/fxge/dib/cfx_dibbase.h"

#include "case.h"

// What the port has of core/fxcodec/jpx for the time being: no decoder.
namespace fxcodec {

// The members are of types that are only defined in cjpx_decoder.cpp.
struct DecodeData {};

CJPX_Decoder::~CJPX_Decoder() = default;

// static
std::unique_ptr<CJPX_Decoder> CJPX_Decoder::Create(
    pdfium::span<const uint8_t> src_span,
    ColorSpaceOption option,
    uint8_t resolution_levels_to_skip,
    bool strict_mode) {
  return nullptr;
}

}  // namespace fxcodec

namespace {

// Images whose lines take more than this are not printed but hashed.
constexpr size_t kMaxPrintedSize = 256;
// Of images whose lines take more than this only the first lines are looked
// at.
constexpr size_t kMaxHashedSize = 64 * 1024 * 1024;
constexpr int kLinesOfHugeImage = 100;

// FNV-1a
class Hash {
 public:
  void Add(uint8_t byte) {
    value_ = (value_ ^ byte) * 0x100000001b3;
  }
  uint64_t value() const { return value_; }

 private:
  uint64_t value_ = 0xcbf29ce484222325;
};

void PrintDib(const CPDF_DIB* dib) {
  if (!dib) {
    printf(" 0");
    return;
  }
  printf(" 1 %03x %d %d %u", static_cast<int>(dib->GetFormat()),
         dib->GetWidth(), dib->GetHeight(), dib->GetPitch());
  pdfium::span<const uint32_t> palette = dib->GetPaletteSpan();
  if (palette.empty()) {
    printf(" -");
  } else if (palette.size() == 2) {
    printf(" %08x/%08x", palette[0], palette[1]);
  } else {
    Hash hash;
    for (uint32_t argb : palette) {
      for (int shift = 0; shift < 32; shift += 8) {
        hash.Add(static_cast<uint8_t>(argb >> shift));
      }
    }
    printf(" #%016llx", static_cast<unsigned long long>(hash.value()));
  }
  const size_t line_size =
      (static_cast<size_t>(dib->GetWidth()) * dib->GetBPP() + 7) / 8;
  const size_t size = line_size * dib->GetHeight();
  const int height = size > kMaxHashedSize
                         ? std::min(dib->GetHeight(), kLinesOfHugeImage)
                         : dib->GetHeight();
  Hash hash;
  for (int row = 0; row < height; ++row) {
    pdfium::span<const uint8_t> line = dib->GetScanline(row);
    line = line.first(std::min(line.size(), line_size));
    if (size <= kMaxPrintedSize) {
      printf(row == 0 ? " x" : "/");
    }
    for (uint8_t byte : line) {
      if (size <= kMaxPrintedSize) {
        printf("%02x", byte);
      } else {
        hash.Add(byte);
      }
    }
  }
  if (size > kMaxPrintedSize) {
    printf(" #%016llx", static_cast<unsigned long long>(hash.value()));
  }
}

struct Options {
  CFX_Size max_size;
  CPDF_ColorSpace::Family group_family = CPDF_ColorSpace::Family::kUnknown;
  bool load_mask = false;
};

// The image, its matte colour and its mask.
void PrintImage(CPDF_Document* doc,
                RetainPtr<const CPDF_Stream> stream,
                const CPDF_Dictionary* form_resources,
                const CPDF_Dictionary* page_resources,
                const Options& options) {
  auto dib = pdfium::MakeRetain<CPDF_DIB>(doc, std::move(stream));
  CPDF_DIB::LoadState state = dib->StartLoadDIBBase(
      true, form_resources, page_resources, options.group_family,
      options.load_mask, options.max_size);
  while (state == CPDF_DIB::LoadState::kContinue) {
    state = dib->ContinueLoadDIBBase(nullptr);
  }
  if (state == CPDF_DIB::LoadState::kFail) {
    PrintDib(nullptr);
    return;
  }
  RetainPtr<CPDF_DIB> mask = dib->DetachMask();
  PrintDib(dib.Get());
  printf(" matte %08x mask", dib->GetMatteColor());
  PrintDib(mask.Get());
}

// img object ; form resources ; page resources ; width height family mask
void RunImg(Case& c) {
  RetainPtr<CPDF_Object> object = c.Object(true);
  c.SkipSeparator();
  RetainPtr<CPDF_Object> form_resources = c.Object(true);
  c.SkipSeparator();
  RetainPtr<CPDF_Object> page_resources = c.Object(true);
  c.SkipSeparator();
  Options options;
  options.max_size.width = atoi(c.Next().c_str());
  options.max_size.height = atoi(c.Next().c_str());
  options.group_family =
      static_cast<CPDF_ColorSpace::Family>(atoi(c.Next().c_str()));
  options.load_mask = c.Next() == "1";
  printf("img");
  PrintImage(c.doc(), ToStream(object), form_resources->AsDictionary(),
             page_resources->AsDictionary(), options);
  printf("\n");
}

int RunCases() {
  std::string line;
  while (std::getline(std::cin, line)) {
    if (line.empty() || line[0] == '#') {
      continue;
    }
    Case c(Words(line));
    std::string kind = c.Next();
    if (kind != "img") {
      fprintf(stderr, "unknown case %s\n", kind.c_str());
      return 1;
    }
    RunImg(c);
    fflush(stdout);
  }
  return 0;
}

int RunFile(const char* path, uint32_t first) {
  auto* doc = new CPDF_Document(std::make_unique<RenderData>(),
                                std::make_unique<CPDF_DocPageData>());
  if (doc->LoadDoc(CFX_FileAccessStream::CreateFromFilename(path), "") !=
      CPDF_Parser::SUCCESS) {
    printf("not opened\n");
    return 0;
  }
  RetainPtr<const CPDF_Dictionary> resources;
  if (doc->GetPageCount() > 0) {
    RetainPtr<const CPDF_Dictionary> page = doc->GetPageDictionary(0);
    if (page) {
      resources = page->GetDictFor("Resources");
    }
  }
  const uint32_t last = std::min(doc->GetLastObjNum(), 1000000u);
  for (uint32_t objnum = first; objnum <= last; ++objnum) {
    RetainPtr<const CPDF_Stream> stream =
        ToStream(doc->GetOrParseIndirectObject(objnum));
    if (!stream || stream->GetDict()->GetByteStringFor("Subtype") != "Image") {
      continue;
    }
    const int width = stream->GetDict()->GetIntegerFor("Width");
    const int height = stream->GetDict()->GetIntegerFor("Height");
    // As it is, drawn small, and drawn for a soft mask.
    Options options[3];
    options[1].max_size = CFX_Size(width / 3, height / 3);
    options[2].group_family = CPDF_ColorSpace::Family::kDeviceCMYK;
    options[2].load_mask = true;
    for (int i = 0; i < 3; ++i) {
      printf("%u.%d", objnum, i);
      fflush(stdout);
      PrintImage(doc, stream, nullptr, resources.Get(), options[i]);
      printf("\n");
      fflush(stdout);
    }
  }
  return 0;
}

}  // namespace

int main(int argc, char** argv) {
  CPDF_ColorSpace::InitializeGlobals();
  int status = argc > 1
                   ? RunFile(argv[1], argc > 2 ? strtoul(argv[2], nullptr, 10)
                                               : 1)
                   : RunCases();
  // Without the destructors, which clear the fonts.
  fflush(stdout);
  _Exit(status);
}
