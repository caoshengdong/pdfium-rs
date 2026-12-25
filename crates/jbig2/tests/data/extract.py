#!/usr/bin/env python3
"""Pulls raw JBIG2 image streams (and their JBIG2Globals) out of PDFium's
testing/resources PDFs and .in templates. Usage: extract.py RESOURCES_DIR OUT_DIR"""
import os, re, sys, zlib, binascii, base64

def find_objects(data):
    objs = {}
    for m in re.finditer(rb'(?:\{\{object (\d+) (\d+)\}\}|(?<![\d.])(\d+) (\d+) obj)', data):
        num = int(m.group(1) or m.group(3))
        end = data.find(b'endobj', m.end())
        if end < 0:
            end = len(data)
        objs.setdefault(num, data[m.end():end])
    return objs

def split_stream(body):
    m = re.search(rb'stream\r?\n', body)
    if not m:
        return body, None
    head = body[:m.start()]
    rest = body[m.end():]
    lm = re.search(rb'/Length\s+(\d+)(?!\s+\d+\s+R)', head)
    if lm and int(lm.group(1)) <= len(rest) and rest[int(lm.group(1)):].lstrip().startswith(b'endstream'):
        return head, rest[:int(lm.group(1))]
    e = rest.rfind(b'endstream')
    s = rest[:e]
    if s.endswith(b'\r\n'):
        s = s[:-2]
    elif s.endswith(b'\n'):
        s = s[:-1]
    return head, s

def filters(head):
    m = re.search(rb'/Filter\s*\[([^\]]*)\]', head)
    if m:
        return re.findall(rb'/(\w+)', m.group(1))
    m = re.search(rb'/Filter\s*/(\w+)', head)
    return [m.group(1)] if m else []

def unfilter(name, s):
    if name == b'ASCIIHexDecode':
        s = re.sub(rb'\s', b'', s.split(b'>')[0])
        if len(s) % 2:
            s += b'0'
        return binascii.unhexlify(s)
    if name == b'FlateDecode':
        return zlib.decompress(s)
    if name == b'ASCII85Decode':
        return base64.a85decode(s.strip(), adobe=s.strip().startswith(b'<~'))
    raise ValueError('filter ' + name.decode())

def main(res, out):
    names = []
    for root, _, files in os.walk(res):
        for f in sorted(files):
            if not (f.endswith('.pdf') or f.endswith('.in')):
                continue
            path = os.path.join(root, f)
            data = open(path, 'rb').read()
            if b'JBIG2Decode' not in data:
                continue
            objs = find_objects(data)
            n = 0
            for num, body in sorted(objs.items()):
                head, s = split_stream(body)
                if s is None or b'JBIG2Decode' not in head:
                    continue
                fl = filters(head)
                if not fl or fl[-1] != b'JBIG2Decode':
                    print('skip', path, num, fl); continue
                try:
                    for name in fl[:-1]:
                        s = unfilter(name, s)
                except Exception as e:
                    print('skip', path, num, e); continue
                w = re.search(rb'/Width\s+(\d+)', head); h = re.search(rb'/Height\s+(\d+)', head)
                g = re.search(rb'/JBIG2Globals\s+(\d+)\s+\d+\s+R', head)
                base = os.path.splitext(f)[0] + ('' if n == 0 else '_%d' % n)
                n += 1
                gdata = None
                if g and int(g.group(1)) in objs:
                    gh, gs = split_stream(objs[int(g.group(1))])
                    if gs is not None:
                        for name in filters(gh):
                            gs = unfilter(name, gs)
                        gdata = gs
                open(os.path.join(out, base + '.jb2'), 'wb').write(s)
                if gdata is not None:
                    open(os.path.join(out, base + '.globals.jb2'), 'wb').write(gdata)
                names.append((base, int(w.group(1)), int(h.group(1)), len(s), None if gdata is None else len(gdata), os.path.relpath(path, res)))
    for n in names:
        print(n)

main(sys.argv[1], sys.argv[2])
