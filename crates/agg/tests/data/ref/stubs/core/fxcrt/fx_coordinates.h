// Stub of core/fxcrt/fx_coordinates.h for the reference build of
// third_party/agg23: what rasterizer_scanline_aa::add_path_transformed uses.
#ifndef CORE_FXCRT_FX_COORDINATES_H_
#define CORE_FXCRT_FX_COORDINATES_H_
struct CFX_PointF {
  CFX_PointF() = default;
  CFX_PointF(float new_x, float new_y) : x(new_x), y(new_y) {}
  float x = 0.0f;
  float y = 0.0f;
};
class CFX_Matrix {
 public:
  CFX_Matrix() = default;
  CFX_Matrix(float a1, float b1, float c1, float d1, float e1, float f1)
      : a(a1), b(b1), c(c1), d(d1), e(e1), f(f1) {}
  // core/fxcrt/fx_coordinates.cpp
  CFX_PointF Transform(const CFX_PointF& point) const {
    return CFX_PointF(a * point.x + c * point.y + e,
                      b * point.x + d * point.y + f);
  }
  float a = 1.0f;
  float b = 0.0f;
  float c = 0.0f;
  float d = 1.0f;
  float e = 0.0f;
  float f = 0.0f;
};
#endif
