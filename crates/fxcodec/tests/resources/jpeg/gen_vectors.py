# Writes libjpeg_vectors.txt: what PDFium's LibjpegScanlineDecoder gives for
# the test files, whole and cut off, as found out with pdfium_jpeg_ref.c:
#
#   cc -O1 -o pdfium_jpeg_ref pdfium_jpeg_ref.c -ljpeg
#   python3 gen_vectors.py ./pdfium_jpeg_ref . ../mona_lisa.jpg > libjpeg_vectors.txt
#
# (libjpeg-turbo 3.2.2 was used.) A line is
#
#   KIND FILE CUT BEFORE AFTER WIDTH HEIGHT NCOMPS TRANSFORM SCALE BGR = RESULT
#
# The data is FILE, cut off after CUT bytes if CUT is not 0, with junk before
# it if BEFORE is 1 and after it if AFTER is 1. RESULT is "fail" if the
# decoder cannot be created, else
#
#   ok WIDTH HEIGHT COMPS PITCH BGR OFFSET rewindfail
#   ok WIDTH HEIGHT COMPS PITCH BGR OFFSET rows ROWS OFFSET HASH
#
# with the source offset after creation and after the rows, and the FNV-1a
# hash (64 bits) of the rows that were given, each PITCH bytes.
import subprocess, sys, os, tempfile
ref, folder, mona = sys.argv[1:4]
files = {'mona_lisa': (mona, 120, 120, 3)}
for name, w, h, n in [('rgb420', 40, 24, 3), ('rgb422', 37, 19, 3), ('rgb444', 32, 16, 3),
                      ('prog420', 40, 24, 3), ('gray', 33, 17, 1), ('cmyk', 32, 16, 4),
                      ('ycck', 32, 16, 4), ('adobe_rgb', 32, 16, 3), ('rgb420_64', 64, 48, 3),
                      ('restart', 40, 24, 3)]:
    files[name] = (f'{folder}/{name}.jpg', w, h, n)
BEFORE = b'ID \x00\xff\x00'
AFTER = b'\x00\x01EI Q\nmore'
tmp = tempfile.mkdtemp()

def run(kind, name, cut, before, after, w, h, n, t, s, bgr):
    data = open(files[name][0], 'rb').read()
    if cut:
        data = data[:cut]
    data = (BEFORE if before else b'') + data + (AFTER if after else b'')
    path = f'{tmp}/case.jpg'
    open(path, 'wb').write(data)
    o = subprocess.run([ref, 'decode', path, str(w), str(h), str(n), str(t), str(s), str(bgr), f'{tmp}/out.raw'],
                       capture_output=True, text=True).stdout.strip().split('\n')
    if o[0] == 'create fail':
        result = 'fail'
    else:
        f = o[0].split()
        result = f'ok {f[3]} {f[5]} {f[7]} {f[11]} {f[13]} {f[15]} '
        if o[1].startswith('rewind fail'):
            result += 'rewindfail'
        else:
            g = o[1].split()
            result += f'rows {g[1]} {g[3]} {g[5]}'
    print(f'{kind} {name} {cut} {before} {after} {w} {h} {n} {t} {s} {bgr} = {result}')

for name, (path, w, h, n) in files.items():
    size = os.path.getsize(path)
    for t in (0, 1):
        for s in (1, 2, 4, 8):
            for bgr in (0, 1):
                run('W', name, 0, 0, 0, w, h, n, t, s, bgr)
    run('W', name, 0, 0, 1, w, h, n, 1, 1, 0)
    run('W', name, 0, 1, 0, w, h, n, 1, 1, 0)
    run('W', name, 0, 1, 1, w, h, n, 0, 2, 1)
    run('P', name, 0, 0, 0, w + 1, h, n, 1, 1, 0)
    run('P', name, 0, 0, 0, w - 1, h + 5, n, 1, 1, 0)
    run('P', name, 0, 0, 0, w, h, n + 1, 1, 1, 0)
    run('P', name, 0, 0, 0, w, h, 0, 1, 1, 0)
    step = 7 if size < 3000 else 31
    for cut in range(2, size, step):
        run('C', name, cut, 0, 0, w, h, n, 1, 1, 0)
    for cut in range(size // 2, size, step * 5):
        run('C', name, cut, 1, 0, w, h, n, 0, 2, 1)
