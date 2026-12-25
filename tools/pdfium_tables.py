# Copyright 2014 The PDFium Authors
# Use of this source code is governed by a BSD-style license that can be
# found in the LICENSE file.
"""Helpers shared by the data generators: reading number tables out of
PDFium's C++ sources, and the checksum the Rust tests recompute.

Nothing here is specific to one table. The readers are strict: whatever is
left of an initializer after the numbers, braces and commas are taken out
must be empty, so that a construct this parser does not understand stops the
generator instead of yielding wrong data.
"""

import re
import struct
import sys

FNV_OFFSET = 0xCBF29CE484222325
FNV_PRIME = 0x100000001B3
MASK64 = 0xFFFFFFFFFFFFFFFF

_NUMBER = re.compile(r"0[xX][0-9a-fA-F]+|\d+")


def fail(message):
    sys.exit("error: " + message)


def fnv1a64(data):
    """FNV-1a, 64 bit, over bytes. The Rust tests implement the same."""
    h = FNV_OFFSET
    for b in data:
        h = ((h ^ b) * FNV_PRIME) & MASK64
    return h


def words_le(values):
    """u16 values as little-endian bytes."""
    for v in values:
        if not 0 <= v <= 0xFFFF:
            fail("value %#x does not fit 16 bits" % v)
    return struct.pack("<%dH" % len(values), *values)


def strip_comments(text):
    text = re.sub(r"/\*.*?\*/", " ", text, flags=re.S)
    return re.sub(r"//[^\n]*", " ", text)


def matching_brace(text, open_pos):
    """Index of the `}` that closes the `{` at open_pos."""
    if text[open_pos] != "{":
        fail("expected '{'")
    depth = 0
    for i in range(open_pos, len(text)):
        c = text[i]
        if c == "{":
            depth += 1
        elif c == "}":
            depth -= 1
            if depth == 0:
                return i
    fail("unbalanced braces")


def numbers(body, what):
    """All integer literals of an initializer body, in order."""
    rest = _NUMBER.sub("", body)
    rest = re.sub(r"[{},\s]", "", rest)
    if rest:
        fail("%s: unexpected text in initializer: %r" % (what, rest[:40]))
    return [int(tok, 0) for tok in _NUMBER.findall(body)]


def size_expr(expr, what):
    """Value of an array bound such as `4071 * 3`, `1017` or `55997L`."""
    expr = expr.strip()
    m = re.fullmatch(r"(\d+)\s*\*\s*(\d+)", expr)
    if m:
        return int(m.group(1)) * int(m.group(2))
    m = re.fullmatch(r"(\d+)L?", expr)
    if m:
        return int(m.group(1))
    fail("%s: array bound %r not understood" % (what, expr))


def initializer_after(text, match, what):
    """The initializer body whose `{` is the last character of `match`."""
    open_pos = match.end() - 1
    close_pos = matching_brace(text, open_pos)
    return text[open_pos + 1:close_pos]


def read(path):
    with open(path, "r", encoding="utf-8") as f:
        return f.read()


def write_if_changed(path, data):
    mode = "wb" if isinstance(data, bytes) else "w"
    try:
        with open(path, "rb") as f:
            old = f.read()
        new = data if isinstance(data, bytes) else data.encode("utf-8")
        if old == new:
            return False
    except FileNotFoundError:
        pass
    kwargs = {} if isinstance(data, bytes) else {"encoding": "utf-8", "newline": "\n"}
    with open(path, mode, **kwargs) as f:
        f.write(data)
    return True
