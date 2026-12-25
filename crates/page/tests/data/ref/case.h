// The cases of the reference drivers: lines of words, from which objects are
// made. ../cases.txt says how they are written. Also here is what the port
// has of core/fxcodec/icc for the time being. For one source file of each
// driver.

#ifndef TESTS_DATA_REF_CASE_H_
#define TESTS_DATA_REF_CASE_H_

#include <stdint.h>
#include <stdlib.h>

#include <memory>
#include <string>
#include <utility>
#include <vector>

#include "core/fpdfapi/page/cpdf_docpagedata.h"
#include "core/fpdfapi/parser/cpdf_array.h"
#include "core/fpdfapi/parser/cpdf_boolean.h"
#include "core/fpdfapi/parser/cpdf_dictionary.h"
#include "core/fpdfapi/parser/cpdf_document.h"
#include "core/fpdfapi/parser/cpdf_name.h"
#include "core/fpdfapi/parser/cpdf_null.h"
#include "core/fpdfapi/parser/cpdf_number.h"
#include "core/fpdfapi/parser/cpdf_reference.h"
#include "core/fpdfapi/parser/cpdf_stream.h"
#include "core/fpdfapi/parser/cpdf_string.h"
#include "core/fxcodec/icc/icc_transform.h"
#include "core/fxcrt/data_vector.h"
#include "core/fxcrt/retain_ptr.h"
#include "core/fxcrt/span.h"

// What the port has of core/fxcodec/icc/icc_transform.cpp for the time being:
// no colour management engine, so no profile gets a transform. The colour
// spaces then take the paths that PDFium takes for a profile it cannot use.
namespace fxcodec {

IccTransform::~IccTransform() = default;

// static
std::unique_ptr<IccTransform> IccTransform::CreateTransformSRGB(
    pdfium::span<const uint8_t> span) {
  return nullptr;
}

// static
bool IccTransform::IsValidIccComponents(int components) {
  return components == 1 || components == 3 || components == 4;
}

}  // namespace fxcodec

namespace {

class RenderData final : public CPDF_Document::RenderDataIface {};

std::vector<uint8_t> FromHex(const std::string& word) {
  // `word` is "<" hex digits ">".
  std::vector<uint8_t> bytes;
  for (size_t i = 1; i + 2 < word.size(); i += 2) {
    bytes.push_back(
        static_cast<uint8_t>(strtol(word.substr(i, 2).c_str(), nullptr, 16)));
  }
  return bytes;
}

// The bytes of a `"text"` or `<hex>` word.
std::vector<uint8_t> DataOf(const std::string& word) {
  if (!word.empty() && word[0] == '"') {
    return std::vector<uint8_t>(word.begin() + 1, word.end());
  }
  return FromHex(word);
}

bool IsFloatWord(const std::string& word) {
  return word.find_first_of(".eEnN") != std::string::npos;
}

// The words of a line: separated by spaces; a word that starts with a quote
// goes on to the next quote, which is left out.
std::vector<std::string> Words(const std::string& line) {
  std::vector<std::string> words;
  size_t i = 0;
  while (i < line.size()) {
    if (line[i] == ' ') {
      ++i;
      continue;
    }
    size_t start = i;
    if (line[i] == '"') {
      i = line.find('"', i + 1);
      if (i == std::string::npos) {
        i = line.size();
      }
      words.push_back(line.substr(start, i - start));
      ++i;
      continue;
    }
    while (i < line.size() && line[i] != ' ') {
      ++i;
    }
    words.push_back(line.substr(start, i - start));
  }
  return words;
}

class Case {
 public:
  explicit Case(std::vector<std::string> words)
      : words_(std::move(words)),
        doc_(std::make_unique<CPDF_Document>(
            std::make_unique<RenderData>(),
            std::make_unique<CPDF_DocPageData>())) {}

  // The document is left alone: to end it PDFium clears the stock fonts,
  // and there are no fonts in this build.
  ~Case() { (void)doc_.release(); }

  bool AtEnd() const { return pos_ >= words_.size(); }
  const std::string& Peek() const { return words_[pos_]; }
  std::string Next() { return words_[pos_++]; }

  // Skips the ";" that ends a part, if the case is there.
  void SkipSeparator() {
    if (!AtEnd() && Peek() == ";") {
      ++pos_;
    }
  }

  // The floats up to the next ";".
  std::vector<float> Floats() {
    std::vector<float> values;
    while (!AtEnd() && Peek() != ";") {
      values.push_back(strtof(Next().c_str(), nullptr));
    }
    SkipSeparator();
    return values;
  }

  // An object. PDFium has no stream inside an array or a dictionary: one
  // that is written there becomes an object of the document, and a reference
  // to it takes its place.
  RetainPtr<CPDF_Object> Object(bool top_level) {
    std::string word = Next();
    if (word == "[") {
      auto array = pdfium::MakeRetain<CPDF_Array>();
      while (Peek() != "]") {
        array->Append(Object(false));
      }
      Next();
      return array;
    }
    if (word == "<<") {
      return Dictionary();
    }
    if (word == "stream") {
      std::vector<uint8_t> data = DataOf(Next());
      Next();  // "<<"
      auto stream = pdfium::MakeRetain<CPDF_Stream>(
          DataVector<uint8_t>(data.begin(), data.end()), Dictionary());
      if (top_level) {
        return stream;
      }
      uint32_t objnum = doc_->AddIndirectObject(stream);
      return pdfium::MakeRetain<CPDF_Reference>(doc_.get(), objnum);
    }
    if (word == "null") {
      return pdfium::MakeRetain<CPDF_Null>();
    }
    if (word == "true" || word == "false") {
      return pdfium::MakeRetain<CPDF_Boolean>(word == "true");
    }
    if (word[0] == '/') {
      return pdfium::MakeRetain<CPDF_Name>(nullptr,
                                           ByteString(word.c_str() + 1));
    }
    if (word[0] == '"' || word[0] == '<') {
      std::vector<uint8_t> data = DataOf(word);
      return pdfium::MakeRetain<CPDF_String>(
          ByteString(ByteStringView(pdfium::span<const uint8_t>(data))));
    }
    if (IsFloatWord(word)) {
      return pdfium::MakeRetain<CPDF_Number>(strtof(word.c_str(), nullptr));
    }
    return pdfium::MakeRetain<CPDF_Number>(
        static_cast<int>(strtol(word.c_str(), nullptr, 10)));
  }

  // The rest of a dictionary whose "<<" was read.
  RetainPtr<CPDF_Dictionary> Dictionary() {
    auto dict = pdfium::MakeRetain<CPDF_Dictionary>();
    while (Peek() != ">>") {
      std::string key = Next();
      dict->SetFor(ByteString(key.c_str() + 1), Object(false));
    }
    Next();
    return dict;
  }

  CPDF_Document* doc() { return doc_.get(); }

  CPDF_DocPageData* page_data() {
    return CPDF_DocPageData::FromDocument(doc_.get());
  }

 private:
  std::vector<std::string> words_;
  size_t pos_ = 0;
  std::unique_ptr<CPDF_Document> doc_;
};

}  // namespace

#endif  // TESTS_DATA_REF_CASE_H_
