# Makes the JPEG test files and what libjpeg-turbo decodes them to.
import sys, io, struct, subprocess
from PIL import Image
out = sys.argv[1]

def picture(w, h, mode):
    n = {'RGB': 3, 'L': 1, 'CMYK': 4}[mode]
    data = bytearray()
    s = 12345
    for y in range(h):
        for x in range(w):
            for c in range(n):
                s = (s * 1103515245 + 12345) & 0xffffffff
                v = (x * (7 + 3 * c) + y * (5 + 2 * c) + c * 60) % 256
                # smooth with a little noise and an edge
                if (x // 9 + y // 7) % 2:
                    v = 255 - v
                v = (v * 3 + ((s >> 16) & 0xff)) // 4
                data.append(v)
    return Image.frombytes(mode, (w, h), bytes(data))

def save(name, im, **kw):
    im.save(f'{out}/{name}', 'JPEG', **kw)

save('rgb420.jpg', picture(40, 24, 'RGB'), quality=85, subsampling=2)
save('rgb422.jpg', picture(37, 19, 'RGB'), quality=85, subsampling=1)
save('rgb444.jpg', picture(32, 16, 'RGB'), quality=90, subsampling=0)
save('prog420.jpg', picture(40, 24, 'RGB'), quality=85, subsampling=2, progressive=True)
save('gray.jpg', picture(33, 17, 'L'), quality=85)
save('cmyk.jpg', picture(32, 16, 'CMYK'), quality=85)
save('adobe_rgb.jpg', picture(32, 16, 'RGB'), quality=90, keep_rgb=True)
save('rgb420_64.jpg', picture(64, 48, 'RGB'), quality=85, subsampling=2)
save('restart.jpg', picture(40, 24, 'RGB'), quality=85, subsampling=2, restart_marker_blocks=1)
# YCCK: the CMYK file with the transform byte of its Adobe marker set to 2.
# (The colours mean nothing then, but the decoder has to convert them.)
d = bytearray(open(f'{out}/cmyk.jpg', 'rb').read())
i = d.find(b'Adobe')
assert i > 0 and d[i + 11] == 0, d[i:i+12]
d[i + 11] = 2
open(f'{out}/ycck.jpg', 'wb').write(d)
for name in ['rgb420', 'rgb422', 'rgb444', 'prog420', 'gray', 'ycck', 'adobe_rgb', 'rgb420_64', 'restart', 'cmyk']:
    d = open(f'{out}/{name}.jpg', 'rb').read()
    im = Image.open(io.BytesIO(d))
    print(name, len(d), im.size, im.mode, im.info.get('adobe'), im.info.get('adobe_transform'), getattr(im, 'layer', None))
