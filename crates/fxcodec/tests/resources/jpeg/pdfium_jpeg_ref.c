// What PDFium's LibjpegScanlineDecoder does, call for call, on the libjpeg
// of this machine: a reference for the Rust port's tests.
//
//   pdfium_jpeg_ref info FILE
//   pdfium_jpeg_ref decode FILE WIDTH HEIGHT NCOMPS COLORTRANSFORM SCALE BGR OUT
#include <setjmp.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <jpeglib.h>
// After jpeglib.h: the numbers of the messages depend on its configuration.
#include <jerror.h>

static jmp_buf jmpbuf;
static struct jpeg_decompress_struct cinfo;
static struct jpeg_error_mgr error_mgr;
static struct jpeg_source_mgr source_mgr;

static int last_error = -1;
static void error_fatal(j_common_ptr c) { last_error = c->err ? c->err->msg_code : -2; longjmp(jmpbuf, -1); }
static void do_nothing(j_common_ptr c) {}
static void do_nothing_int(j_common_ptr c, int a) {}
static void do_nothing_char(j_common_ptr c, char* a) {}
static void src_do_nothing(j_decompress_ptr c) {}
static boolean src_fill_buffer(j_decompress_ptr c) { return FALSE; }
static boolean src_resync(j_decompress_ptr c, int desired) { return FALSE; }
static void src_skip_data_or_trap(j_decompress_ptr c, long num) {
  if (num > (long)c->src->bytes_in_buffer) error_fatal((j_common_ptr)c);
  c->src->next_input_byte += num;
  c->src->bytes_in_buffer -= num;
}

static boolean create_decompress(void) {
  if (setjmp(jmpbuf) == -1) return FALSE;
  jpeg_create_decompress(&cinfo);
  return TRUE;
}
static void destroy_decompress(void) { jpeg_destroy_decompress(&cinfo); }
static int read_header(boolean flag) {
  if (setjmp(jmpbuf) == -1) return -1;
  return jpeg_read_header(&cinfo, flag);
}
static boolean start_decompress(void) {
  if (setjmp(jmpbuf) == -1) return FALSE;
  return jpeg_start_decompress(&cinfo);
}
static int read_scanlines(void* buf, unsigned int max) {
  if (setjmp(jmpbuf) == -1) return -1;
  return jpeg_read_scanlines(&cinfo, buf, max);
}

static uint8_t* src;
static size_t src_size;
static int orig_width, orig_height, output_width, output_height, comps;
static unsigned scale_denom, pitch;
static boolean jpeg_transform, prefer_bgr, scanlines_are_bgr, decompress_created,
    started, failed;

static void set_callbacks(void) {
  error_mgr.error_exit = error_fatal;
  error_mgr.emit_message = do_nothing_int;
  error_mgr.output_message = do_nothing;
  error_mgr.format_message = do_nothing_char;
  error_mgr.reset_error_mgr = do_nothing;
  source_mgr.init_source = src_do_nothing;
  source_mgr.term_source = src_do_nothing;
  source_mgr.skip_input_data = src_skip_data_or_trap;
  source_mgr.fill_input_buffer = src_fill_buffer;
  source_mgr.resync_to_restart = src_resync;
}

static void scan_soi(void) {
  if (src_size < 2) return;
  for (size_t offset = 0; offset + 1 < src_size; ++offset) {
    if (src[offset] == 0xff && src[offset + 1] == 0xd8) {
      src += offset;
      src_size -= offset;
      return;
    }
  }
}

static void init_src(void) {
  cinfo.src = &source_mgr;
  source_mgr.bytes_in_buffer = src_size;
  source_mgr.next_input_byte = src;
}

static boolean known_bad_header(size_t dimension_offset) {
  boolean checks = cinfo.err->msg_code == JERR_IMAGE_TOO_BIG &&
                   cinfo.image_width < JPEG_MAX_DIMENSION &&
                   cinfo.image_height == 0xffff && orig_width > 0 &&
                   orig_width <= JPEG_MAX_DIMENSION && orig_height > 0 &&
                   orig_height <= JPEG_MAX_DIMENSION;
  if (!checks) return FALSE;
  if (src_size <= dimension_offset + 3u) return FALSE;
  const uint8_t* m = src + dimension_offset - 5;
  if (!(m[0] == 0xff && m[1] >= 0xc0 && m[1] <= 0xcf)) return FALSE;
  const uint8_t* d = src + dimension_offset;
  return d[0] == 0xff && d[1] == 0xff && d[2] == ((orig_width >> 8) & 0xff) &&
         d[3] == (orig_width & 0xff);
}

static boolean init_decode(boolean accept_known_bad_header) {
  cinfo.err = &error_mgr;
  if (!create_decompress()) return FALSE;
  decompress_created = TRUE;
  cinfo.image_width = orig_width;
  cinfo.image_height = orig_height;
  init_src();
  if (read_header(TRUE) != JPEG_HEADER_OK) {
    long known = -1;
    if (accept_known_bad_header) {
      if (known_bad_header(94)) known = 94;
      else if (known_bad_header(163)) known = 163;
    }
    destroy_decompress();
    decompress_created = FALSE;
    if (known < 0) return FALSE;
    src[known] = (orig_height >> 8) & 0xff;
    src[known + 1] = orig_height & 0xff;
    if (!create_decompress()) return FALSE;
    decompress_created = TRUE;
    cinfo.image_width = orig_width;
    cinfo.image_height = orig_height;
    init_src();
    if (read_header(TRUE) != JPEG_HEADER_OK) {
      destroy_decompress();
      decompress_created = FALSE;
      return FALSE;
    }
  }
  if (cinfo.saw_Adobe_marker) jpeg_transform = TRUE;
  if (cinfo.num_components == 3 && !jpeg_transform)
    cinfo.out_color_space = cinfo.jpeg_color_space;
  scanlines_are_bgr = prefer_bgr && cinfo.num_components == 3 &&
                      cinfo.out_color_space == JCS_RGB;
  if (scanlines_are_bgr) cinfo.out_color_space = JCS_EXT_BGR;
  orig_width = cinfo.image_width;
  orig_height = cinfo.image_height;
  int max_h = 1, max_v = 1;
  for (int i = 0; i < cinfo.num_components; i++) {
    if (cinfo.comp_info[i].h_samp_factor > max_h) max_h = cinfo.comp_info[i].h_samp_factor;
    if (cinfo.comp_info[i].v_samp_factor > max_v) max_v = cinfo.comp_info[i].v_samp_factor;
  }
  if (orig_width % (max_h * DCTSIZE) != 0 || orig_height % (max_v * DCTSIZE) != 0)
    scale_denom = 1;
  output_width = (orig_width + scale_denom - 1) / scale_denom;
  output_height = (orig_height + scale_denom - 1) / scale_denom;
  return TRUE;
}

static boolean rewind_decoder(void) {
  if (failed) return FALSE;
  if (started || !decompress_created) {
    // Not needed by this program: it rewinds once.
    return FALSE;
  }
  cinfo.scale_denom = scale_denom;
  if (!start_decompress()) {
    destroy_decompress();
    decompress_created = FALSE;
    started = FALSE;
    failed = TRUE;
    return FALSE;
  }
  size_t scanline_bytes = (size_t)cinfo.output_width * cinfo.out_color_components;
  if (scanline_bytes > pitch || (int)cinfo.output_width > output_width) {
    destroy_decompress();
    decompress_created = FALSE;
    started = FALSE;
    failed = TRUE;
    return FALSE;
  }
  started = TRUE;
  return TRUE;
}

int main(int argc, char** argv) {
  if (argc < 3) return 2;
  FILE* f = fopen(argv[2], "rb");
  if (!f) return 2;
  fseek(f, 0, SEEK_END);
  src_size = ftell(f);
  fseek(f, 0, SEEK_SET);
  src = malloc(src_size + 1);
  if (fread(src, 1, src_size, f) != src_size) return 2;
  fclose(f);
  set_callbacks();

  if (!strcmp(argv[1], "info")) {
    scan_soi();
    error_mgr.trace_level = 0;
    cinfo.err = &error_mgr;
    if (!create_decompress()) { printf("info none\n"); return 0; }
    source_mgr.bytes_in_buffer = src_size;
    source_mgr.next_input_byte = src;
    cinfo.src = &source_mgr;
    if (read_header(TRUE) != JPEG_HEADER_OK) { printf("info none\n"); return 0; }
    printf("info %u %u %d %d %d\n", cinfo.image_width, cinfo.image_height,
           cinfo.num_components,
           cinfo.jpeg_color_space == JCS_YCbCr || cinfo.jpeg_color_space == JCS_YCCK,
           cinfo.data_precision);
    return 0;
  }

  if (argc < 10) return 2;
  int width = atoi(argv[3]), height = atoi(argv[4]), n_comps = atoi(argv[5]);
  jpeg_transform = atoi(argv[6]);
  scale_denom = atoi(argv[7]);
  prefer_bgr = atoi(argv[8]);
  scan_soi();
  if (src_size < 2) { printf("create fail\n"); return 0; }
  // PatchUpTrailer
  if (!(src[src_size - 2] == 0xff && src[src_size - 1] == 0xd9)) {
    src[src_size - 2] = 0xff;
    src[src_size - 1] = 0xd9;
  }
  output_width = orig_width = width;
  output_height = orig_height = height;
  if (!init_decode(TRUE)) { printf("create fail\n"); return 0; }
  if (cinfo.num_components < n_comps) { printf("create fail\n"); return 0; }
  if (cinfo.image_width < (unsigned)width) { printf("create fail\n"); return 0; }
  pitch = (unsigned)output_width * cinfo.num_components;
  pitch = (pitch + 3) / 4 * 4;
  comps = cinfo.num_components;
  uint8_t* scanline = calloc(pitch, 1);
  printf("create ok width %d height %d comps %d bpc 8 pitch %u bgr %d offset %zu\n",
         output_width, output_height, comps, pitch, scanlines_are_bgr,
         src_size - source_mgr.bytes_in_buffer);
  // ScanlineDecoder::GetScanline for each line in turn.
  FILE* out = fopen(argv[9], "wb");
  int rows = 0;
  uint64_t hash = 0xcbf29ce484222325ull;
  if (!rewind_decoder()) {
    printf("rewind fail error %d\n", last_error);
  } else {
    for (int line = 0; line < output_height; line++) {
      uint8_t* row_array[] = {scanline};
      int nlines = read_scanlines(row_array, 1);
      if (nlines <= 0) break;
      fwrite(scanline, 1, pitch, out);
      for (unsigned i = 0; i < pitch; i++) hash = (hash ^ scanline[i]) * 0x100000001b3ull;
      rows++;
    }
    printf("rows %d offset %zu hash %016llx error %d warnings %ld\n", rows, src_size - source_mgr.bytes_in_buffer, (unsigned long long)hash, last_error, error_mgr.num_warnings);
  }
  fclose(out);
  return 0;
}
