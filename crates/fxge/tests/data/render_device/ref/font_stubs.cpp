// What cfx_renderdevice.cpp asks of the fonts, to link.
//
// DrawNormalText() and DrawTextPath() of CFX_RenderDevice are compiled with
// the rest of the file but never called here: the fonts are not part of
// this reference. What the two call is defined here, and stops the process
// if it is ever reached.

#include <stdlib.h>

#include <optional>
#include <vector>

#include "core/fxcrt/fx_coordinates.h"
#include "core/fxcrt/retain_ptr.h"
#include "core/fxge/cfx_font.h"
#include "core/fxge/cfx_glyphbitmap.h"
#include "core/fxge/cfx_path.h"
#include "core/fxge/dib/cfx_dibitmap.h"
#include "core/fxge/fx_font.h"
#include "core/fxge/text_char_pos.h"
#include "core/fxge/text_glyph_pos.h"

FX_RECT GetGlyphsBBox(const std::vector<TextGlyphPos>& glyphs,
                      bool anti_alias_is_lcd) {
  abort();
}

TextGlyphPos::TextGlyphPos() = default;

TextGlyphPos::TextGlyphPos(const TextGlyphPos&) = default;

TextGlyphPos::~TextGlyphPos() = default;

std::optional<CFX_Point> TextGlyphPos::GetOrigin(const CFX_Point& offset) const {
  abort();
}

CFX_Matrix TextCharPos::GetEffectiveMatrix(const CFX_Matrix& matrix) const {
  abort();
}

RetainPtr<const CFX_DIBitmap> CFX_GlyphBitmap::GetBitmap() const {
  abort();
}

const CFX_GlyphBitmap* CFX_Font::LoadGlyphBitmap(
    uint32_t glyph_index,
    bool is_cid_font,
    const CFX_Matrix& matrix,
    int dest_width,
    FontAntiAliasingMode anti_alias,
    CFX_TextRenderOptions* text_options) const {
  abort();
}

const CFX_Path* CFX_Font::LoadGlyphPath(uint32_t glyph_index,
                                        int dest_width) const {
  abort();
}
