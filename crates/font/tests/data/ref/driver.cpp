// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

// Runs PDFium's own code over the cases of a file and prints a checksum of
// what it gives for each. tests/common/mod.rs is the other side: it writes
// the file and computes the same checksums with the port. See build.sh.
//
// All numbers of the file are little-endian. It begins with the number of
// cases (uint32); a case is
//   uint8   kind, see main()
//   uint32  the number of character codes, from 0 on, to look up
//   uint32  length, and the bytes of the input
//   uint32  count, and as many uint32: further codes to look up
//   uint32  count, and as many strings (uint32 length, bytes) to take apart

#include <stdio.h>
#include <stdlib.h>

#include <string>
#include <vector>

#include "core/fpdfapi/cmaps/fpdf_cmaps.h"
#include "core/fpdfapi/font/cpdf_cid2unicodemap.h"
#include "core/fpdfapi/font/cpdf_cmap.h"
#include "core/fpdfapi/font/cpdf_cmapparser.h"
#include "core/fpdfapi/font/cpdf_font.h"
#include "core/fpdfapi/font/cpdf_fontencoding.h"
#include "core/fpdfapi/font/cpdf_fontglobals.h"
#include "core/fpdfapi/font/cpdf_tounicodemap.h"
#include "core/fpdfapi/parser/cpdf_object.h"
#include "core/fpdfapi/parser/cpdf_stream.h"
#include "core/fxcrt/to_underlying.h"

namespace {

struct Case {
  uint8_t kind;
  uint32_t limit;
  std::vector<uint8_t> data;
  std::vector<uint32_t> probes;
  std::vector<std::vector<uint8_t>> strings;
};

// FNV-1a over the numbers put in, four bytes each, little-endian.
class Sink {
 public:
  explicit Sink(bool print) : print_(print) {}

  void Section(const char* name) {
    if (print_) {
      printf("\n%s:", name);
    }
  }
  void Put(uint32_t v) {
    for (int shift = 0; shift < 32; shift += 8) {
      hash_ = (hash_ ^ ((v >> shift) & 0xff)) * 0x100000001b3ull;
    }
    if (print_) {
      printf(" %x", v);
    }
  }
  template <typename T>
  void PutBytes(const T& bytes) {
    Put(static_cast<uint32_t>(std::size(bytes)));
    for (auto c : bytes) {
      Put(static_cast<uint8_t>(c));
    }
  }
  uint64_t hash() const { return hash_; }

 private:
  const bool print_;
  uint64_t hash_ = 0xcbf29ce484222325ull;
};

ByteStringView View(const std::vector<uint8_t>& data) {
  return ByteStringView(pdfium::span<const uint8_t>(data));
}

template <typename F>
void ForCodes(const Case& c, F f) {
  for (uint32_t code = 0; code < c.limit; ++code) {
    f(code);
  }
  for (uint32_t code : c.probes) {
    f(code);
  }
}

void DumpCMap(const CPDF_CMap& cmap, const Case& c, Sink& sink) {
  sink.Section("properties");
  sink.Put(cmap.IsLoaded());
  sink.Put(cmap.IsVertWriting());
  sink.Put(fxcrt::to_underlying(cmap.GetCharset()));
  sink.Put(fxcrt::to_underlying(cmap.GetCoding()));
  sink.Put(cmap.IsDirectCharcodeToCIDTableIsEmpty());
  sink.PutBytes(
      std::string(cmap.GetEmbedMap() ? cmap.GetEmbedMap()->name_ : ""));
  sink.Section("cids");
  ForCodes(c, [&](uint32_t code) { sink.Put(cmap.CIDFromCharCode(code)); });
  for (uint32_t code : c.probes) {
    sink.Section("char");
    sink.Put(code);
    sink.Put(static_cast<uint32_t>(cmap.GetCharSize(code)));
    ByteString str("x");
    cmap.AppendChar(&str, code);
    sink.PutBytes(str.unsigned_span());
  }
  for (const auto& string : c.strings) {
    sink.Section("string");
    ByteStringView view = View(string);
    size_t offset = 0;
    // Once more than needed, to read past the end.
    while (true) {
      const bool last = offset >= view.GetLength();
      sink.Put(cmap.GetNextChar(view, &offset));
      sink.Put(static_cast<uint32_t>(offset));
      if (last) {
        break;
      }
    }
    sink.Put(static_cast<uint32_t>(cmap.CountChar(view)));
  }
}

void DumpToUnicode(const CPDF_ToUnicodeMap& map, const Case& c, Sink& sink) {
  sink.Section("lookup");
  ForCodes(c, [&](uint32_t code) {
    WideString text = map.Lookup(code);
    sink.Put(static_cast<uint32_t>(text.GetLength()));
    for (size_t i = 0; i < text.GetLength(); ++i) {
      sink.Put(static_cast<uint32_t>(text[i]));
    }
  });
  sink.Section("reverse");
  ForCodes(c, [&](uint32_t code) { sink.Put(map.ReverseLookup(code)); });
  sink.Section("count");
  for (uint32_t code = 0; code < 16; ++code) {
    sink.Put(static_cast<uint32_t>(map.GetUnicodeCountByCharcodeForTesting(code)));
  }
}

void DumpCID2Unicode(Sink& sink) {
  for (uint8_t set = 0; set < fxcrt::to_underlying(CIDSet::kNumSets); ++set) {
    sink.Section("set");
    CPDF_CID2UnicodeMap* map = CPDF_FontGlobals::GetInstance()->GetCID2UnicodeMap(
        static_cast<CIDSet>(set));
    sink.Put(map->IsLoaded());
    for (uint32_t cid = 0; cid <= 0xffff; ++cid) {
      sink.Put(static_cast<uint32_t>(map->UnicodeFromCID(static_cast<uint16_t>(cid))));
    }
  }
}

void DumpEncodings(Sink& sink) {
  for (int i = 0; i <= static_cast<int>(FontEncoding::kMsSymbol); ++i) {
    const FontEncoding encoding = static_cast<FontEncoding>(i);
    sink.Section("unicodes");
    pdfium::span<const uint16_t> unicodes = UnicodesForPredefinedCharSet(encoding);
    sink.Put(static_cast<uint32_t>(unicodes.size()));
    for (uint16_t unicode : unicodes) {
      sink.Put(unicode);
    }
    sink.Section("names");
    for (int code = 0; code < 256; ++code) {
      const char* name =
          CharNameFromPredefinedCharSet(encoding, static_cast<uint8_t>(code));
      sink.PutBytes(std::string(name ? name : ""));
    }
    CPDF_FontEncoding font_encoding(encoding);
    sink.Section("unicode from code");
    for (int code = 0; code < 256; ++code) {
      sink.Put(static_cast<uint32_t>(
          font_encoding.UnicodeFromCharCode(static_cast<uint8_t>(code))));
    }
    sink.Section("code from unicode");
    for (uint32_t unicode = 0; unicode < 0x10100; ++unicode) {
      sink.Put(font_encoding.CharCodeFromUnicode(unicode));
    }
    for (uint32_t unicode : {0x7fffffffu, 0x80000000u, 0xffffffffu}) {
      sink.Put(font_encoding.CharCodeFromUnicode(unicode));
    }
  }
  sink.Section("apple roman");
  for (int code = 0; code < 256; ++code) {
    sink.Put(static_cast<uint32_t>(
        UnicodeFromAppleRomanCharCode(static_cast<uint8_t>(code))));
  }
  for (uint32_t i = 0; i <= static_cast<uint32_t>(fxge::FontEncoding::kWansung); ++i) {
    sink.Section("char map");
    for (uint32_t unicode = 0; unicode < 0x10100; ++unicode) {
      sink.Put(CharCodeFromUnicodeForEncoding(static_cast<fxge::FontEncoding>(i),
                                              static_cast<wchar_t>(unicode)));
    }
  }
}

// The input is the number of an encoding, then changes to it: a character
// code and the two bytes of a Unicode value, low byte first.
void DumpRealize(const Case& c, Sink& sink) {
  CPDF_FontEncoding encoding(static_cast<FontEncoding>(c.data[0]));
  for (size_t i = 1; i + 2 < c.data.size(); i += 3) {
    encoding.SetUnicode(c.data[i],
                        static_cast<wchar_t>(c.data[i + 1] | c.data[i + 2] << 8));
  }
  RetainPtr<CPDF_Object> object = encoding.Realize(WeakPtr<ByteStringPool>());
  std::string text = object ? object->Text() : "none";
  sink.Section(text.c_str());
  sink.PutBytes(text);
}

class Reader {
 public:
  explicit Reader(const char* path) {
    FILE* f = fopen(path, "rb");
    if (!f) {
      perror(path);
      exit(1);
    }
    uint8_t buf[65536];
    size_t n;
    while ((n = fread(buf, 1, sizeof(buf), f)) > 0) {
      bytes_.insert(bytes_.end(), buf, buf + n);
    }
    fclose(f);
  }
  uint8_t U8() { return bytes_.at(pos_++); }
  uint32_t U32() {
    uint32_t v = 0;
    for (int shift = 0; shift < 32; shift += 8) {
      v |= static_cast<uint32_t>(U8()) << shift;
    }
    return v;
  }
  std::vector<uint8_t> Bytes() {
    std::vector<uint8_t> out(U32());
    for (uint8_t& b : out) {
      b = U8();
    }
    return out;
  }

 private:
  std::vector<uint8_t> bytes_;
  size_t pos_ = 0;
};

}  // namespace

int main(int argc, char** argv) {
  if (argc != 2 && argc != 3) {
    fprintf(stderr, "usage: driver <cases> [number]\n");
    return 2;
  }
  const long only = argc == 3 ? atol(argv[2]) : -1;
  CPDF_FontGlobals::Create();
  CPDF_FontGlobals::GetInstance()->LoadEmbeddedMaps();

  Reader reader(argv[1]);
  const uint32_t count = reader.U32();
  for (uint32_t i = 0; i < count; ++i) {
    Case c;
    c.kind = reader.U8();
    c.limit = reader.U32();
    c.data = reader.Bytes();
    c.probes.resize(reader.U32());
    for (uint32_t& probe : c.probes) {
      probe = reader.U32();
    }
    c.strings.resize(reader.U32());
    for (auto& string : c.strings) {
      string = reader.Bytes();
    }
    if (only >= 0 && only != static_cast<long>(i)) {
      continue;
    }
    Sink sink(only >= 0);
    switch (c.kind) {
      case 0:
        DumpCMap(*CPDF_FontGlobals::GetInstance()->GetPredefinedCMap(
                     ByteString(View(c.data))),
                 c, sink);
        break;
      case 1:
        DumpCMap(*pdfium::MakeRetain<CPDF_CMap>(
                     pdfium::span<const uint8_t>(c.data)),
                 c, sink);
        break;
      case 2:
        DumpToUnicode(CPDF_ToUnicodeMap(pdfium::MakeRetain<CPDF_Stream>(
                          pdfium::span<const uint8_t>(c.data))),
                      c, sink);
        break;
      case 3:
        sink.Put(fxcrt::to_underlying(
            CPDF_CMapParser::CharsetFromOrdering(View(c.data))));
        break;
      case 4:
        DumpCID2Unicode(sink);
        break;
      case 5:
        DumpEncodings(sink);
        break;
      case 6:
        DumpRealize(c, sink);
        break;
      default:
        fprintf(stderr, "case %u: unknown kind\n", i);
        return 1;
    }
    if (only >= 0) {
      printf("\n");
    }
    printf("%016llx\n", static_cast<unsigned long long>(sink.hash()));
  }
  CPDF_FontGlobals::Destroy();
  return 0;
}
