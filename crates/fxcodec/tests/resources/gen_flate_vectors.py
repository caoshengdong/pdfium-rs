#!/usr/bin/env python3
"""Makes flate_zlib_vectors.txt: what PDFium's FlateUncompress() and
FlateScanlineDecoder give with the real zlib, for whole, cut off and damaged
streams. The C++ loops are reproduced here on top of the system's libz.

Each line: kind, parameter, source (hex), total_in, output length, FNV-1a 64
of the output.
  U <orig_size>  FlateUncompress(src, orig_size)
  S <pitch>      20 rows of FlateOutput() into a buffer of <pitch> bytes
"""
import ctypes, ctypes.util, random, sys, zlib

libz = ctypes.CDLL(ctypes.util.find_library('z'))

class ZStream(ctypes.Structure):
    _fields_ = [("next_in", ctypes.c_void_p), ("avail_in", ctypes.c_uint),
                ("total_in", ctypes.c_ulong), ("next_out", ctypes.c_void_p),
                ("avail_out", ctypes.c_uint), ("total_out", ctypes.c_ulong),
                ("msg", ctypes.c_char_p), ("state", ctypes.c_void_p),
                ("zalloc", ctypes.c_void_p), ("zfree", ctypes.c_void_p),
                ("opaque", ctypes.c_void_p), ("data_type", ctypes.c_int),
                ("adler", ctypes.c_ulong), ("reserved", ctypes.c_ulong)]

libz.zlibVersion.restype = ctypes.c_char_p
Z_SYNC_FLUSH = 2
MAX_TOTAL_OUT = 1 << 30

def flate_init(src):
    strm = ZStream()
    assert libz.inflateInit_(ctypes.byref(strm), libz.zlibVersion(), ctypes.sizeof(ZStream)) == 0
    inbuf = ctypes.create_string_buffer(src, len(src)) if src else None
    strm.next_in = ctypes.cast(inbuf, ctypes.c_void_p) if src else None
    strm.avail_in = len(src)
    return strm, inbuf

def flate_output(strm, size):
    """FlateOutput(): returns (ret == Z_OK, bytes with the zero fill)."""
    buf = ctypes.create_string_buffer(size) if size else None
    strm.next_out = ctypes.cast(buf, ctypes.c_void_p) if size else None
    strm.avail_out = size
    pre = min(strm.total_out, MAX_TOTAL_OUT)
    ret = libz.inflate(ctypes.byref(strm), Z_SYNC_FLUSH)
    post = min(strm.total_out, MAX_TOTAL_OUT)
    data = buf.raw if size else b''
    data = data[:post - pre] + bytes(size - (post - pre))
    return ret == 0, data

def flate_uncompress(src, orig_size):
    strm, keep = flate_init(src)
    buf_size = min(orig_size if orig_size else len(src) * 2, 10000000)
    bufs = []
    while True:
        ok, data = flate_output(strm, buf_size)
        avail = strm.avail_out
        bufs.append(data)
        if not ok or avail != 0:
            break
    dest_size = min(strm.total_out, MAX_TOTAL_OUT)
    total_in = strm.total_in
    libz.inflateEnd(ctypes.byref(strm))
    return b''.join(bufs)[:dest_size], total_in

def flate_scanlines(src, pitch, rows):
    strm, keep = flate_init(src)
    out = b''
    for _ in range(rows):
        ok, data = flate_output(strm, pitch)
        out += data
    total_in = strm.total_in
    libz.inflateEnd(ctypes.byref(strm))
    return out, total_in

def fnv(data):
    h = 0xcbf29ce484222325
    for b in data:
        h = ((h ^ b) * 0x100000001b3) & 0xffffffffffffffff
    return h

def main():
    rnd = random.Random(20261225)
    plain = []
    plain.append(b'')
    plain.append(b'a')
    plain.append(b'hello, hello, hello, hello world')
    plain.append(bytes(rnd.randrange(256) for _ in range(150)))
    text = b''.join(b'%d 0 obj << /Type /Page /Parent %d 0 R >> endobj\n' % (i, i * 7 % 13) for i in range(40))
    plain.append(text)
    plain.append(bytes(rnd.choice(b'abcdef') for _ in range(700)))
    big = bytearray(bytes(1000) + text * 60)
    for _ in range(150):
        big[rnd.randrange(len(big))] = rnd.randrange(256)
    plain.append(bytes(big))

    lines = []
    def emit_u(src, orig_size):
        out, total_in = flate_uncompress(src, orig_size)
        lines.append('U %d %s %d %d %016x' % (orig_size, src.hex() or '-', total_in, len(out), fnv(out)))
    def emit_s(src, pitch):
        out, total_in = flate_scanlines(src, pitch, 20)
        lines.append('S %d %s %d %d %016x' % (pitch, src.hex() or '-', total_in, len(out), fnv(out)))

    for index, data in enumerate(plain):
        for level in (0, 1, 6, 9):
            if index == 6 and level in (0, 1):
                continue
            src = zlib.compress(data, level)
            # Whole, with the three kinds of size estimate.
            emit_u(src, 0)
            emit_u(src, len(data))
            emit_u(src, 7)
            # Something after the stream.
            emit_u(src + b'\nendstream', 0)
            if index == 6:
                emit_s(src, 2500)
                continue
            # Cut off.
            cuts = sorted(set([1, 2, 3, len(src) - 5, len(src) - 4, len(src) - 1] +
                              [rnd.randrange(len(src)) for _ in range(6)]))
            for cut in cuts:
                if 0 <= cut < len(src):
                    emit_u(src[:cut], 0)
                    emit_u(src[:cut], 16)
            # Damaged.
            for _ in range(12):
                damaged = bytearray(src)
                pos = rnd.randrange(len(src))
                damaged[pos] ^= 1 << rnd.randrange(8)
                emit_u(bytes(damaged), 0)
            emit_s(src, 1)
            emit_s(src, 13)
            emit_s(src + b'tail', 64)
            emit_s(src[:len(src) * 2 // 3], 9)
    # Not zlib at all, and raw deflate without the wrapper.
    emit_u(b'preposterous nonsense', 0)
    emit_u(zlib.compress(text)[2:-4], 0)
    emit_u(b'\x78', 0)
    emit_u(b'\x78\xbb\x01\x02\x03\x04\x05\x06', 0)
    emit_u(b'\x78\xbb\x01\x02', 0)
    sys.stdout.write('\n'.join(lines) + '\n')

main()
