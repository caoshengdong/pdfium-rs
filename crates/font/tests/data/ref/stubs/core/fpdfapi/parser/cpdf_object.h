// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

// Stub: objects that can only be made and written out.
#ifndef CORE_FPDFAPI_PARSER_CPDF_OBJECT_H_
#define CORE_FPDFAPI_PARSER_CPDF_OBJECT_H_
#include <string>
#include <utility>
#include <vector>

#include "core/fxcrt/bytestring.h"
#include "core/fxcrt/bytestring_pool.h"
#include "core/fxcrt/retain_ptr.h"
#include "core/fxcrt/weak_ptr.h"
class CPDF_Object : public Retainable {
 public:
  virtual std::string Text() const = 0;
};
class CPDF_Name final : public CPDF_Object {
 public:
  CONSTRUCT_VIA_MAKE_RETAIN;
  std::string Text() const override { return "/" + text_; }

 private:
  explicit CPDF_Name(const ByteString& name) : text_(name.c_str()) {}
  CPDF_Name(WeakPtr<ByteStringPool>, const char* name) : text_(name) {}
  std::string text_;
};
class CPDF_Number final : public CPDF_Object {
 public:
  CONSTRUCT_VIA_MAKE_RETAIN;
  std::string Text() const override { return std::to_string(value_); }

 private:
  explicit CPDF_Number(int value) : value_(value) {}
  int value_;
};
class CPDF_Array final : public CPDF_Object {
 public:
  CONSTRUCT_VIA_MAKE_RETAIN;
  template <typename T, typename... Args>
  void AppendNew(Args&&... args) {
    items_.push_back(pdfium::MakeRetain<T>(std::forward<Args>(args)...));
  }
  std::string Text() const override {
    std::string text = "[";
    for (const auto& item : items_) {
      text += " " + item->Text();
    }
    return text + " ]";
  }

 private:
  CPDF_Array() = default;
  std::vector<RetainPtr<CPDF_Object>> items_;
};
class CPDF_Dictionary final : public CPDF_Object {
 public:
  CONSTRUCT_VIA_MAKE_RETAIN;
  template <typename T, typename... Args>
  void SetNewFor(const char* key, Args&&... args) {
    SetFor(key, pdfium::MakeRetain<T>(std::forward<Args>(args)...));
  }
  void SetFor(const char* key, RetainPtr<CPDF_Object> object) {
    text_ += std::string(" /") + key + " " + object->Text();
  }
  std::string Text() const override { return "<<" + text_ + " >>"; }

 private:
  explicit CPDF_Dictionary(WeakPtr<ByteStringPool>) {}
  std::string text_;
};
#endif  // CORE_FPDFAPI_PARSER_CPDF_OBJECT_H_
