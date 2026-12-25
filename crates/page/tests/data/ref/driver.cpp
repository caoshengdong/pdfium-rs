// Reference driver for the colour part of core/fpdfapi/page: runs the cases
// of ../cases.txt through PDFium's own colour spaces, functions, shadings and
// mesh streams and prints what they give, one line for each answer. The
// output is ../expected.txt, which tests/reference.rs compares the port with.
//
// usage: driver < cases.txt > expected.txt
//
// The cases are lines of words; see ../cases.txt for what they mean. Floats
// are printed as the eight hex digits of their bits.

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <initializer_list>
#include <iostream>
#include <memory>
#include <optional>
#include <set>
#include <string>
#include <utility>
#include <vector>

#include "core/fpdfapi/page/cpdf_colorspace.h"
#include "core/fpdfapi/page/cpdf_docpagedata.h"
#include "core/fpdfapi/page/cpdf_function.h"
#include "core/fpdfapi/page/cpdf_meshstream.h"
#include "core/fpdfapi/page/cpdf_pattern.h"
#include "core/fpdfapi/page/cpdf_psengine.h"
#include "core/fpdfapi/page/cpdf_shadingpattern.h"
#include "core/fpdfapi/page/cpdf_tilingpattern.h"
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
#include "core/fxcrt/fx_coordinates.h"
#include "core/fxcrt/retain_ptr.h"
#include "core/fxcrt/span.h"

#include "case.h"

namespace {

uint32_t Bits(float value) {
  uint32_t bits;
  memcpy(&bits, &value, sizeof(bits));
  return bits;
}

// A float, with `separator` before it. Every NaN is written the same way:
// which one an operation gives is the processor's business.
void PrintFloat(float value, char separator = ' ') {
  if (value != value) {
    printf("%cnan", separator);
    return;
  }
  printf("%c%08x", separator, Bits(value));
}

void PrintHex(pdfium::span<const uint8_t> bytes) {
  printf(" x");
  for (uint8_t byte : bytes) {
    printf("%02x", byte);
  }
}

// ps "program" ; inputs
void RunPs(Case& c) {
  std::vector<uint8_t> program = DataOf(c.Next());
  c.SkipSeparator();
  std::vector<float> inputs = c.Floats();
  CPDF_PSEngine engine;
  if (!engine.Parse(program)) {
    printf("ps 0\n");
    return;
  }
  for (float input : inputs) {
    engine.Push(input);
  }
  bool executed = engine.Execute();
  uint32_t size = engine.GetStackSize();
  std::vector<float> stack(size);
  for (uint32_t i = size; i > 0; --i) {
    stack[i - 1] = engine.Pop();
  }
  printf("ps 1 %d %u", executed ? 1 : 0, size);
  for (float value : stack) {
    PrintFloat(value);
  }
  printf("\n");
}

// psgrid arity operator ; values: the operator on each value, or on each
// pair of values. One line for each first operand; a result is
// executed/size of the stack/its values from the bottom.
void RunPsGrid(Case& c) {
  int arity = atoi(c.Next().c_str());
  std::string program = "\"{ " + c.Next() + " }";
  std::vector<uint8_t> bytes = DataOf(program);
  c.SkipSeparator();
  std::vector<float> values = c.Floats();
  auto run = [&bytes](std::initializer_list<float> inputs) {
    CPDF_PSEngine engine;
    if (!engine.Parse(bytes)) {
      printf(" -");
      return;
    }
    for (float input : inputs) {
      engine.Push(input);
    }
    bool executed = engine.Execute();
    uint32_t size = engine.GetStackSize();
    std::vector<float> stack(size);
    for (uint32_t i = size; i > 0; --i) {
      stack[i - 1] = engine.Pop();
    }
    printf(" %d/%u", executed ? 1 : 0, size);
    for (float value : stack) {
      PrintFloat(value, '/');
    }
  };
  if (arity == 1) {
    printf("psgrid");
    for (float a : values) {
      run({a});
    }
    printf("\n");
    return;
  }
  for (float a : values) {
    printf("psgrid");
    for (float b : values) {
      run({a, b});
    }
    printf("\n");
  }
}

// fn object ; inputs ; inputs ...
void RunFn(Case& c) {
  RetainPtr<CPDF_Object> object = c.Object(true);
  c.SkipSeparator();
  std::unique_ptr<CPDF_Function> function = CPDF_Function::Load(object);
  if (!function) {
    printf("fn load 0\n");
    return;
  }
  printf("fn load 1 %u %u\n", function->InputCount(),
         function->OutputCount());
  while (!c.AtEnd()) {
    std::vector<float> inputs = c.Floats();
    std::vector<float> results(function->OutputCount());
    std::optional<uint32_t> count = function->Call(inputs, results);
    if (!count.has_value()) {
      printf("fn call 0\n");
      continue;
    }
    printf("fn call 1");
    for (uint32_t i = 0; i < count.value(); ++i) {
      PrintFloat(results[i]);
    }
    printf("\n");
  }
}

void PrintColorSpace(const CPDF_ColorSpace& cs) {
  printf(" %d %u", static_cast<int>(cs.GetFamily()), cs.ComponentCount());
  for (uint32_t i = 0; i < cs.ComponentCount(); ++i) {
    float value;
    float min;
    float max;
    cs.GetDefaultValue(i, &value, &min, &max);
    PrintFloat(value);
    PrintFloat(min);
    PrintFloat(max);
  }
}

// cs object ; queries, or csr object ; resources ; queries. The queries:
// rgb components ; line mask <hex>
void RunCs(Case& c, bool with_resources) {
  RetainPtr<CPDF_Object> object = c.Object(true);
  c.SkipSeparator();
  RetainPtr<CPDF_Object> resources;
  if (with_resources) {
    resources = c.Object(true);
    c.SkipSeparator();
  }
  RetainPtr<CPDF_ColorSpace> cs = c.page_data()->GetColorSpace(
      object.Get(), resources ? resources->AsDictionary() : nullptr);
  if (!cs) {
    printf("cs load 0\n");
    return;
  }
  printf("cs load 1");
  PrintColorSpace(*cs);
  printf("\n");
  while (!c.AtEnd()) {
    std::string query = c.Next();
    if (query == "rgb") {
      std::vector<float> comps = c.Floats();
      std::optional<FX_RGB_STRUCT<float>> rgb = cs->GetRGB(comps);
      if (!rgb.has_value()) {
        printf("cs rgb 0\n");
        continue;
      }
      printf("cs rgb 1");
      PrintFloat(rgb.value().red);
      PrintFloat(rgb.value().green);
      PrintFloat(rgb.value().blue);
      printf("\n");
    } else if (query == "line") {
      bool mask = c.Next() == "1";
      std::vector<uint8_t> src = FromHex(c.Next());
      c.SkipSeparator();
      size_t pixels = src.size() / cs->ComponentCount();
      std::vector<uint8_t> dest(pixels * 3, 0xbd);
      cs->TranslateImageLine(dest, src, pixels, mask);
      printf("cs line");
      PrintHex(dest);
      printf("\n");
    } else {
      fprintf(stderr, "unknown query %s\n", query.c_str());
      exit(1);
    }
  }
}

void PrintVertex(const CPDF_MeshVertex& vertex) {
  PrintFloat(vertex.position.x);
  PrintFloat(vertex.position.y);
  PrintFloat(vertex.rgb.red);
  PrintFloat(vertex.rgb.green);
  PrintFloat(vertex.rgb.blue);
}

// The reading of a mesh: v ; row n ; f ; p ; c ; a ; e ; s n
void RunMesh(Case& c, const CPDF_ShadingPattern& shading) {
  RetainPtr<const CPDF_Stream> stream =
      ToStream(shading.GetShadingObject());
  if (!stream) {
    printf("mesh load 0\n");
    return;
  }
  CPDF_MeshStream mesh(shading.GetShadingType(), shading.GetFuncs(),
                       std::move(stream), shading.GetCS());
  if (!mesh.Load()) {
    printf("mesh load 0\n");
    return;
  }
  printf("mesh load 1 %u %u\n", mesh.ComponentBits(), mesh.Components());
  const CFX_Matrix identity;
  while (!c.AtEnd()) {
    std::string op = c.Next();
    if (op == "v") {
      CPDF_MeshVertex vertex;
      uint32_t flag = 0;
      if (mesh.ReadVertex(identity, &vertex, &flag)) {
        printf("mesh v 1 %u", flag);
        PrintVertex(vertex);
        printf("\n");
      } else {
        printf("mesh v 0\n");
      }
    } else if (op == "row") {
      int count = atoi(c.Next().c_str());
      std::vector<CPDF_MeshVertex> row = mesh.ReadVertexRow(identity, count);
      printf("mesh row %zu", row.size());
      for (const CPDF_MeshVertex& vertex : row) {
        PrintVertex(vertex);
      }
      printf("\n");
    } else if (op == "f") {
      if (mesh.CanReadFlag()) {
        printf("mesh f 1 %u\n", mesh.ReadFlag());
      } else {
        printf("mesh f 0\n");
      }
    } else if (op == "p") {
      if (mesh.CanReadCoords()) {
        CFX_PointF point = mesh.ReadCoords();
        printf("mesh p 1");
        PrintFloat(point.x);
        PrintFloat(point.y);
        printf("\n");
      } else {
        printf("mesh p 0\n");
      }
    } else if (op == "c") {
      if (mesh.CanReadColor()) {
        FX_RGB_STRUCT<float> rgb = mesh.ReadColor();
        printf("mesh c 1");
        PrintFloat(rgb.red);
        PrintFloat(rgb.green);
        PrintFloat(rgb.blue);
        printf("\n");
      } else {
        printf("mesh c 0\n");
      }
    } else if (op == "a") {
      mesh.ByteAlign();
      printf("mesh a\n");
    } else if (op == "e") {
      printf("mesh e %d\n", mesh.IsEOF() ? 1 : 0);
    } else if (op == "s") {
      mesh.SkipBits(static_cast<uint32_t>(atoi(c.Next().c_str())));
      printf("mesh s\n");
    } else {
      fprintf(stderr, "unknown mesh operation %s\n", op.c_str());
      exit(1);
    }
  }
}

void PrintShading(Case& c, CPDF_ShadingPattern& shading) {
  bool loaded = shading.Load();
  printf(" %d %d %d", loaded ? 1 : 0,
         static_cast<int>(shading.GetShadingType()),
         shading.IsMeshShading() ? 1 : 0);
  RetainPtr<CPDF_ColorSpace> cs = shading.GetCS();
  if (cs) {
    printf(" %d %u", static_cast<int>(cs->GetFamily()), cs->ComponentCount());
  } else {
    printf(" -");
  }
  printf(" %zu", shading.GetFuncs().size());
  for (const auto& function : shading.GetFuncs()) {
    printf(" %d", function ? 1 : 0);
  }
  // A second time: a shading that has a type is taken for loaded.
  printf(" %d\n", shading.Load() ? 1 : 0);
  if (loaded && !c.AtEnd()) {
    RunMesh(c, shading);
  }
}

// sh object ; operations of the mesh
void RunSh(Case& c) {
  RetainPtr<CPDF_Object> object = c.Object(true);
  c.SkipSeparator();
  RetainPtr<CPDF_ShadingPattern> shading =
      c.page_data()->GetShading(object, CFX_Matrix());
  printf("sh");
  PrintShading(c, *shading);
}

// pat object
void RunPat(Case& c) {
  RetainPtr<CPDF_Object> object = c.Object(true);
  c.SkipSeparator();
  const CFX_Matrix parent(2, 0, 0, 3, 10, 20);
  RetainPtr<CPDF_Pattern> pattern = c.page_data()->GetPattern(object, parent);
  if (!pattern) {
    printf("pat 0\n");
    return;
  }
  const CFX_Matrix& matrix = pattern->pattern_to_form();
  printf("pat 1");
  PrintFloat(matrix.a);
  PrintFloat(matrix.b);
  PrintFloat(matrix.c);
  PrintFloat(matrix.d);
  PrintFloat(matrix.e);
  PrintFloat(matrix.f);
  printf("\n");
  if (CPDF_TilingPattern* tiling = pattern->AsTilingPattern()) {
    printf("pat tiling %d\n", tiling->colored() ? 1 : 0);
    return;
  }
  printf("pat shading");
  PrintShading(c, *pattern->AsShadingPattern());
}

}  // namespace

int main() {
  CPDF_ColorSpace::InitializeGlobals();
  std::string line;
  while (std::getline(std::cin, line)) {
    if (line.empty() || line[0] == '#') {
      continue;
    }
    Case c(Words(line));
    std::string kind = c.Next();
    if (kind == "ps") {
      RunPs(c);
    } else if (kind == "psgrid") {
      RunPsGrid(c);
    } else if (kind == "fn") {
      RunFn(c);
    } else if (kind == "cs") {
      RunCs(c, false);
    } else if (kind == "csr") {
      RunCs(c, true);
    } else if (kind == "sh") {
      RunSh(c);
    } else if (kind == "pat") {
      RunPat(c);
    } else {
      fprintf(stderr, "unknown case %s\n", kind.c_str());
      return 1;
    }
    fflush(stdout);
  }
  return 0;
}
