#!/usr/bin/env python3
# Writes the cases of the reference test: ../cases.txt and ../cases_cmyk.txt.
#
# usage: gen_cases.py <dir of cases.txt>
#
# Nothing here is random: the same files come out each time.

import sys

HEADER = """\
# Cases for the colour spaces, functions, shadings and mesh streams, written
# by ref/gen_cases.py. ref/driver.cpp runs them through PDFium, tests/reference.rs
# through this crate; each prints one line for each answer.
#
# A case is a line of words separated by spaces. The first word is its kind,
# a ";" ends a part of it.
#
#   ps "program" ; inputs
#       The PostScript calculator: parses the program, pushes the inputs and
#       executes. Answer: parsed, executed, the size of the stack, the stack.
#   psgrid arity operator ; values
#       One operator on each of the values (arity 1) or on each pair of them
#       (arity 2, a line for each first value).
#   fn object ; inputs ; inputs ...
#       A function, called with each list of inputs.
#   cs object ; queries        csr object ; resources ; queries
#       A colour space, as CPDF_DocPageData::GetColorSpace loads it (csr: with
#       the resources of a page). Answer: family, components, and for each
#       component the default value and the range. Queries:
#         rgb components       the colour as RGB
#         line mask <hex>      TranslateImageLine of the bytes
#   sh object ; operations
#       A shading, as the sh operator has it: loaded, type, whether it is a
#       mesh, the family and components of the colour space, the functions,
#       loaded again. Then the mesh stream of it, with the operations:
#         v      a vertex: flag, point, colour      row n  a row of a lattice
#         f p c  a flag, a point, a colour          a      on to the next byte
#         e      whether the data is at its end     s n    skip n bits
#   pat object
#       A pattern, in something whose matrix is [2 0 0 3 10 20]: the matrix
#       of the pattern, and what it is.
#
# Objects: numbers (one with a ".", an "e" or an "n" is a real, else an
# integer), /Name, [ array ], << /Key value >>, "text and <hex> strings,
# null, true, false, and stream data << dictionary >> where the data is a
# "text or <hex> word. Text goes from a quote to the next quote.
#
# Floats in the answers are the eight hex digits of their bits.
"""

out = []
cmyk = []


def c(line):
    out.append(line)


def hx(data):
    return "<" + bytes(data).hex() + ">"


def section(title, into=None):
    (out if into is None else into).append("")
    (out if into is None else into).append("# " + title)


# --------------------------------------------------------------------------
# The PostScript calculator.

section("The PostScript calculator: every operator")
UNARY = ("0 1 -1 2 0.5 -0.5 1.5 -1.5 2.5 -2.5 3.7 -3.7 -7 100 255 30 45 60 90 "
         "180 270 360 -90 1e6 3e9 -3e9 2147483648 -2147483649 1e-10 1e38 "
         "nan inf -inf")
BINARY = ("0 1 -1 2 3 0.5 -0.5 -2.5 3.7 -7 100 31 32 -32 3e9 -3e9 1e-10 nan "
          "inf -inf")
for op in ("abs neg ceiling floor round truncate sqrt sin cos ln log cvi cvr "
           "not dup pop true false if ifelse").split():
    c(f"psgrid 1 {op} ; {UNARY}")
for op in ("add sub mul div idiv mod atan exp eq ne gt ge lt le and or xor "
           "bitshift exch copy index roll").split():
    c(f"psgrid 2 {op} ; {BINARY}")

section("The PostScript calculator: programs")
c('ps "{ 2 copy add 3 1 roll mul }" ; 3 4')
c('ps "{ dup 0 lt { neg } if }" ; -3')
c('ps "{ dup 0 lt { neg } if }" ; 3')
c('ps "{ dup 0.5 gt { 1 exch sub } { 2 mul } ifelse }" ; 0.25')
c('ps "{ dup 0.5 gt { 1 exch sub } { 2 mul } ifelse }" ; 0.75')
c('ps "{ { 1 } { 2 } ifelse }" ; 1')
c('ps "{ { 1 } { 2 } ifelse }" ; 0')
c('ps "{ { 1 } { 2 } ifelse }" ; 0.9')
c('ps "{ { { 7 } if } { 2 } ifelse }" ; 1 1')
c('ps "{ { 1 } }" ; 5')
c('ps "{ dup 0.84 mul exch 0.00 exch dup 0.44 mul exch 0.21 mul }" ; 0.5')
c('ps "{ 1 exch sub dup dup }" ; 0.3')
c('ps "{ 360 mul sin 2 div 0.5 add }" ; 0.1')
c('ps "{ 2 exp 3 1 roll 2 exp add sqrt }" ; 3 4')
for n, j in ((5, 2), (5, -2), (3, 7), (3, -7), (0, 1), (-1, 1), (6, 1), (3, 3),
             (3, 0), (1, 5), (4, 1000001), (4, -1000001), (4, 2147483647),
             (4, -2147483648), (5, 2147483647), (5, -2147483647)):
    c(f'ps "{{ {n} {j} roll }}" ; 1 2 3 4 5')
for n in (3, 0, -1, 5, 1, 100, 2147483647):
    c(f'ps "{{ {n} copy }}" ; 1 2 3')
for n in (0, 1, 2, 3, 5, -1, 100):
    c(f'ps "{{ {n} index }}" ; 1 2 3')
c('ps "{ 1.5 -2 .5 1e3 -0.25 100 0 }" ;')
c('ps "{ abc 1 Add 2 ADD }" ;')
c('ps "{ 1 2 add"')
c('ps "1 2 add" ; 1')
c('ps "" ; 1')
c('ps "{" ; 1')
c('ps "}" ; 1')
c('ps "{ } }" ; 1')
c('ps "{ } 1 2 add" ; 1')
c('ps "{ 1 } { 2 }" ;')
c('ps "{ { 1 }" ;')
c('ps "{1 2 add}" ;')
c('ps "{{1}{2}ifelse}" ; 1')
c('ps "{ 1 if }" ; 4 5')
c('ps "{ 1 { 2 } ifelse }" ; 4 5')
c('ps "{ { 9 } if }" ;')
c('ps "{ 3 { 9 } if 8 }" ; 1 2')
c('ps "{ pop pop add }" ;')
c('ps "{ pop pop add }" ; 1 2 3')
for depth in (126, 127, 128, 129):
    c('ps "{ ' + "{ " * depth + "1 " + "} " * depth + '}" ;')
hundred = " ".join(str(i) for i in range(1, 101))
c(f'ps "{{ dup }}" ; {hundred}')
c(f'ps "{{ 1 2 3 add }}" ; {hundred}')
c(f'ps "{{ pop 7 8 9 }}" ; {hundred}')
c(f'ps "{{ 100 copy }}" ; {hundred}')
c(f'ps "{{ 50 copy }}" ; {" ".join(str(i) for i in range(1, 61))}')
c(f'ps "{{ 60 copy }}" ; {" ".join(str(i) for i in range(1, 61))}')
c(f'ps "{{ 100 1 roll }}" ; {hundred}')
c(f'ps "{{ 99 index }}" ; {hundred}')
c(f'ps "{{ }}" ; {hundred} 101 102')

# --------------------------------------------------------------------------
# Functions.

section("Exponential interpolation functions")
XS = "0 ; 0.25 ; 0.5 ; 0.75 ; 1 ; -1 ; 2"
c(f"fn << /FunctionType 2 /Domain [ 0 1 ] /N 1 >> ; {XS}")
c(f"fn << /FunctionType 2 /Domain [ 0 1 ] /C0 [ 0.1 0.2 0.3 ] /C1 [ 0.9 0.5 0.1 ] /N 2.2 >> ; {XS}")
c(f"fn << /FunctionType 2 /Domain [ 0 1 ] /C0 [ 0.1 0.2 0.3 ] /C1 [ 0.9 0.5 0.1 ] /N 0.5 >> ; {XS}")
c(f"fn << /FunctionType 2 /Domain [ 0 1 ] /C0 [ -1 2 ] /C1 [ 3 -4 ] /N 3 /Range [ 0 1 -2 0 ] >> ; {XS}")
c(f"fn << /FunctionType 2 /Domain [ 0 1 ] /C0 [ 0 ] /C1 [ 1 ] /N 0 >> ; {XS}")
c(f"fn << /FunctionType 2 /Domain [ 0 1 ] /C0 [ 0 ] /C1 [ 1 ] /N -1 >> ; {XS}")
c("fn << /FunctionType 2 /Domain [ -1 1 ] /C0 [ 0 ] /C1 [ 1 ] /N 0.5 >> ; -0.5 ; 0.5 ; 0")
c("fn << /FunctionType 2 /Domain [ -1 1 ] /C0 [ 0 ] /C1 [ 1 ] /N 2 >> ; -0.5 ; 0.5")
c("fn << /FunctionType 2 /Domain [ -1 1 ] /C0 [ 0 ] /C1 [ 1 ] /N 3 >> ; -0.5 ; 0.5")
c(f"fn << /FunctionType 2 /Domain [ 0.2 0.8 ] /C0 [ 5 ] /C1 [ 10 ] /N 1 >> ; {XS}")
c(f"fn << /FunctionType 2 /Domain [ 0 1 ] /C0 [ 1 2 3 ] /C1 [ 4 5 ] /N 1 >> ; {XS}")
c(f"fn << /FunctionType 2 /Domain [ 0 1 ] /C0 [ 1 2 ] /C1 [ 4 5 6 ] /N 1 >> ; {XS}")
c(f"fn << /FunctionType 2 /Domain [ 0 1 ] /C0 [ ] /C1 [ ] /N 1 >> ; {XS}")
c(f"fn << /FunctionType 2 /Domain [ 0 1 ] /C0 [ 1 2 3 ] /C1 [ 4 5 6 ] /N 1 /Range [ 0 3 ] >> ; {XS}")
c(f"fn << /FunctionType 2 /Domain [ 0 1 ] /C1 [ 4 5 6 ] /N 1 >> ; {XS}")
c(f"fn << /FunctionType 2 /Domain [ 0 1 ] /C0 [ 4 5 6 ] /N 1 >> ; {XS}")
c(f"fn << /FunctionType 2 /Domain [ 0 1 ] /C0 /Name /N 1 >> ; {XS}")
c("fn << /FunctionType 2 /Domain [ 0 1 0 1 ] /N 1 >> ; 0.5 0.5")
c("fn << /FunctionType 2 /Domain [ 1 0 ] /N 1 >> ; 0.5")
c("fn << /FunctionType 2 /Domain [ 0 1 ] /N 1 /Range [ 1 0 ] >> ; 0.5")
c("fn << /FunctionType 2 /Domain [ 0 ] /N 1 >> ; 0.5")
c("fn << /FunctionType 2 /Domain [ 0 1 ] >> ; 0.5")
c("fn << /FunctionType 2 /Domain [ 0 1 ] /N 1 >> ; 0.5 0.5 ; ;")
c("fn << /FunctionType 2 /N 1 >> ; 0.5")
c("fn << /FunctionType 1 /Domain [ 0 1 ] /N 1 >> ; 0.5")
c("fn << /FunctionType 5 /Domain [ 0 1 ] /N 1 >> ; 0.5")
c("fn << /Domain [ 0 1 ] /N 1 >> ; 0.5")
c("fn [ 1 2 ] ; 0.5")
c("fn 5 ; 0.5")

section("Stitching functions")
E1 = "<< /FunctionType 2 /Domain [ 0 1 ] /C0 [ 0 ] /C1 [ 1 ] /N 1 >>"
E2 = "<< /FunctionType 2 /Domain [ 0 1 ] /C0 [ 10 ] /C1 [ 20 ] /N 2 >>"
E3 = "<< /FunctionType 2 /Domain [ 0 1 ] /C0 [ -5 ] /C1 [ 5 ] /N 0.5 >>"
E13 = "<< /FunctionType 2 /Domain [ 0 1 ] /C0 [ 0 0 0 ] /C1 [ 1 0.5 0.25 ] /N 1 >>"
TS = "0 ; 0.1 ; 0.25 ; 0.5 ; 0.6 ; 0.75 ; 0.9 ; 1 ; -1 ; 2"
c(f"fn << /FunctionType 3 /Domain [ 0 1 ] /Functions [ {E1} {E2} ] /Bounds [ 0.5 ] /Encode [ 0 1 0 1 ] >> ; {TS}")
c(f"fn << /FunctionType 3 /Domain [ 0 1 ] /Functions [ {E1} {E2} {E3} ] /Bounds [ 0.25 0.75 ] /Encode [ 0 1 1 0 0.2 0.8 ] >> ; {TS}")
c(f"fn << /FunctionType 3 /Domain [ 0 1 ] /Functions [ {E1} ] /Bounds [ ] /Encode [ 1 0 ] >> ; {TS}")
c(f"fn << /FunctionType 3 /Domain [ 0 1 ] /Functions [ {E1} ] /Encode [ 1 0 ] >> ; {TS}")
c(f"fn << /FunctionType 3 /Domain [ 0 1 ] /Functions [ {E1} {E2} ] /Bounds [ 0.5 ] /Encode [ 0 1 0 1 ] /Range [ 0.2 12 ] >> ; {TS}")
c(f"fn << /FunctionType 3 /Domain [ 0 1 ] /Functions [ {E1} {E2} {E3} ] /Bounds [ 0.75 0.25 ] /Encode [ 0 1 0 1 0 1 ] >> ; {TS}")
c(f"fn << /FunctionType 3 /Domain [ 0 1 ] /Functions [ {E1} {E2} {E3} ] /Bounds [ 0 1 ] /Encode [ 0 1 0 1 0 1 ] >> ; {TS}")
c(f"fn << /FunctionType 3 /Domain [ 0 1 ] /Functions [ {E1} {E2} {E3} ] /Bounds [ 0.5 0.5 ] /Encode [ 0 1 0 1 0 1 ] >> ; {TS}")
c(f"fn << /FunctionType 3 /Domain [ 0.5 0.5 ] /Functions [ {E1} {E2} ] /Bounds [ 0.5 ] /Encode [ 0 1 0 1 ] >> ; {TS}")
c(f"fn << /FunctionType 3 /Domain [ -2 2 ] /Functions [ {E13} {E13} ] /Bounds [ 0 ] /Encode [ 1 0 0 1 ] >> ; -2 ; -1 ; 0 ; 1 ; 2")
c(f"fn << /FunctionType 3 /Domain [ 0 1 ] /Functions [ {E1} {E2} ] /Bounds [ 0.5 0.6 0.7 ] /Encode [ 0 1 0 1 0 1 ] >> ; {TS}")
c(f"fn << /FunctionType 3 /Domain [ 0 1 ] /Functions [ {E1} {E2} ] /Bounds [ ] /Encode [ 0 1 0 1 ] >> ; {TS}")
c(f"fn << /FunctionType 3 /Domain [ 0 1 ] /Functions [ {E1} {E2} ] /Bounds [ 0.5 ] /Encode [ 0 1 0 ] >> ; {TS}")
c(f"fn << /FunctionType 3 /Domain [ 0 1 ] /Functions [ {E1} {E2} ] /Bounds [ 0.5 ] >> ; {TS}")
c(f"fn << /FunctionType 3 /Domain [ 0 1 ] /Functions [ ] /Bounds [ ] /Encode [ ] >> ; {TS}")
c(f"fn << /FunctionType 3 /Domain [ 0 1 ] /Bounds [ ] /Encode [ ] >> ; {TS}")
c(f"fn << /FunctionType 3 /Domain [ 0 1 ] /Functions [ {E1} {E13} ] /Bounds [ 0.5 ] /Encode [ 0 1 0 1 ] >> ; {TS}")
c(f"fn << /FunctionType 3 /Domain [ 0 1 ] /Functions [ {E1} 5 ] /Bounds [ 0.5 ] /Encode [ 0 1 0 1 ] >> ; {TS}")
c(f"fn << /FunctionType 3 /Domain [ 0 1 ] /Functions [ {E1} << /FunctionType 2 /Domain [ 0 1 0 1 ] /N 1 >> ] /Bounds [ 0.5 ] /Encode [ 0 1 0 1 ] >> ; {TS}")
c(f"fn << /FunctionType 3 /Domain [ 0 1 0 1 ] /Functions [ {E1} {E2} ] /Bounds [ 0.5 ] /Encode [ 0 1 0 1 ] >> ; 0.5 0.5")
INNER = f"<< /FunctionType 3 /Domain [ 0 1 ] /Functions [ {E1} {E2} ] /Bounds [ 0.5 ] /Encode [ 0 1 0 1 ] >>"
c(f"fn << /FunctionType 3 /Domain [ 0 1 ] /Functions [ {INNER} {E3} ] /Bounds [ 0.6 ] /Encode [ 0 1 0 1 ] >> ; {TS}")

section("Sampled functions")
c(f"fn stream <004080ff> << /FunctionType 0 /Domain [ 0 1 ] /Range [ 0 1 ] /Size [ 4 ] /BitsPerSample 8 >> ; 0 ; 0.1 ; 0.333 ; 0.5 ; 0.9 ; 1 ; 2 ; -1")
c(f"fn stream <004080ff> << /FunctionType 0 /Domain [ 0 1 ] /Range [ 0 1 ] /Size [ 4 ] /BitsPerSample 8 /Encode [ 3 0 ] >> ; 0 ; 0.1 ; 0.333 ; 0.5 ; 0.9 ; 1")
c(f"fn stream <004080ff> << /FunctionType 0 /Domain [ 0 1 ] /Range [ -1 1 ] /Size [ 4 ] /BitsPerSample 8 /Decode [ -2 2 ] >> ; 0 ; 0.1 ; 0.333 ; 0.5 ; 0.9 ; 1")
c(f"fn stream <004080ff> << /FunctionType 0 /Domain [ -1 3 ] /Range [ 0 10 ] /Size [ 4 ] /BitsPerSample 8 /Encode [ 0.5 2.5 ] /Decode [ 10 0 ] /Order 3 >> ; -1 ; 0 ; 0.7 ; 1 ; 2.2 ; 3")
c(f"fn stream <004080ff> << /FunctionType 0 /Domain [ 0 1 ] /Range [ 0 1 ] /Size [ 4 ] /BitsPerSample 8 /Encode [ -2 9 ] >> ; 0 ; 0.2 ; 0.4 ; 0.6 ; 1")
c(f"fn stream {hx([0, 10, 20, 64, 74, 84, 128, 138, 148, 255, 245, 235])} << /FunctionType 0 /Domain [ 0 1 ] /Range [ 0 1 0 1 0 1 ] /Size [ 4 ] /BitsPerSample 8 >> ; 0 ; 0.2 ; 0.5 ; 0.77 ; 1")
c(f"fn stream <00ff8040> << /FunctionType 0 /Domain [ 0 1 0 1 ] /Range [ 0 1 ] /Size [ 2 2 ] /BitsPerSample 8 >> ; 0 0 ; 1 0 ; 0 1 ; 1 1 ; 0.5 0.5 ; 0.25 0.75 ; 0.9 0.1 ; 2 -1")
grid33 = [(i * 37 + 11) % 256 for i in range(9 * 2 * 2)]
c(f"fn stream {hx(grid33)} << /FunctionType 0 /Domain [ 0 1 -1 1 ] /Range [ 0 1 0 100 ] /Size [ 3 3 ] /BitsPerSample 16 >> ; 0 0 ; 1 0 ; 0 1 ; 1 1 ; 0.5 0.5 ; 0.25 0.75 ; 0.9 -0.1 ; 0.3 -0.9")
cube = [(i * 53 + 7) % 256 for i in range(8)]
c(f"fn stream {hx(cube)} << /FunctionType 0 /Domain [ 0 1 0 1 0 1 ] /Range [ 0 1 ] /Size [ 2 2 2 ] /BitsPerSample 8 >> ; 0 0 0 ; 1 1 1 ; 0.5 0.5 0.5 ; 0.2 0.7 0.4 ; 1 0 1 ; 0 1 0.3")
cube3 = [(i * 29 + 3) % 256 for i in range(3 * 2 * 4 * 3)]
c(f"fn stream {hx(cube3)} << /FunctionType 0 /Domain [ 0 1 0 1 0 1 ] /Range [ 0 1 0 1 0 1 ] /Size [ 3 2 4 ] /BitsPerSample 8 >> ; 0 0 0 ; 1 1 1 ; 0.5 0.5 0.5 ; 0.2 0.7 0.4 ; 0.99 0.01 0.6")
bits = [0xB4, 0xE1, 0x6C, 0x93, 0x27, 0xD8, 0x5A, 0xF0]
for bps, size in ((1, 16), (2, 16), (4, 16), (12, 5), (16, 4), (24, 2), (32, 2)):
    c(f"fn stream {hx(bits)} << /FunctionType 0 /Domain [ 0 1 ] /Range [ 0 1 ] /Size [ {size} ] /BitsPerSample {bps} >> ; 0 ; 0.07 ; 0.3 ; 0.5 ; 0.81 ; 1")
c(f"fn stream {hx(bits)} << /FunctionType 0 /Domain [ 0 1 ] /Range [ 0 1 0 1 ] /Size [ 5 ] /BitsPerSample 4 >> ; 0 ; 0.07 ; 0.3 ; 0.5 ; 0.81 ; 1")
c(f"fn stream <80> << /FunctionType 0 /Domain [ 0 1 ] /Range [ 0 1 ] /Size [ 1 ] /BitsPerSample 8 >> ; 0 ; 0.5 ; 1")
c(f"fn stream <8040> << /FunctionType 0 /Domain [ 0 1 ] /Range [ 0 1 ] /Size [ 4 ] /BitsPerSample 8 >> ; 0 ; 0.5 ; 1")
c(f"fn stream <> << /FunctionType 0 /Domain [ 0 1 ] /Range [ 0 1 ] /Size [ 4 ] /BitsPerSample 8 >> ; 0 ; 0.5 ; 1")
c(f"fn stream <004080ff> << /FunctionType 0 /Domain [ 0 1 ] /Range [ 0 1 ] /Size [ 0 ] /BitsPerSample 8 >> ; 0 ; 0.5 ; 1")
c(f"fn stream <004080ff> << /FunctionType 0 /Domain [ 0 1 ] /Range [ 0 1 ] /Size [ -3 ] /BitsPerSample 8 >> ; 0 ; 0.5 ; 1")
c(f"fn stream <004080ff> << /FunctionType 0 /Domain [ 0 1 ] /Range [ 0 1 ] /Size 4 /BitsPerSample 8 >> ; 0 ; 0.5 ; 1")
c(f"fn stream <004080ff> << /FunctionType 0 /Domain [ 0 1 ] /Range [ 0 1 ] /BitsPerSample 8 >> ; 0 ; 0.5 ; 1")
c(f"fn stream <004080ff> << /FunctionType 0 /Domain [ 0 1 0 1 ] /Range [ 0 1 ] /Size [ 4 ] /BitsPerSample 8 >> ; 0 0 ; 0.5 0.5")
for bps in (0, 3, 33, -8):
    c(f"fn stream <004080ff> << /FunctionType 0 /Domain [ 0 1 ] /Range [ 0 1 ] /Size [ 4 ] /BitsPerSample {bps} >> ; 0 ; 0.5 ; 1")
c(f"fn stream <004080ff> << /FunctionType 0 /Domain [ 0 1 ] /Size [ 4 ] /BitsPerSample 8 >> ; 0 ; 0.5")
c(f"fn stream <004080ff> << /FunctionType 0 /Domain [ 0 1 ] /Range [ 1 0 ] /Size [ 4 ] /BitsPerSample 8 >> ; 0 ; 0.5")
c(f"fn stream <004080ff> << /FunctionType 0 /Domain [ 0 0 ] /Range [ 0 1 ] /Size [ 4 ] /BitsPerSample 8 >> ; 0 ; 0.5")
c(f"fn stream <004080ff> << /FunctionType 0 /Domain [ 0 1 ] /Range [ 0 1 ] /Size [ 4 ] /BitsPerSample 8 /Encode [ 1 ] /Decode [ 0 ] >> ; 0 ; 0.5")
c(f"fn stream <004080ff> << /FunctionType 0 /Domain [ 0 1 0 1 ] /Range [ 0 1 ] /Size [ 70000 70000 ] /BitsPerSample 8 >> ; 0 0 ; 0.5 0.5")
c(f"fn stream <004080ff> << /FunctionType 0 /Domain [ 0 1 0 1 ] /Range [ 0 1 ] /Size [ 2 ] /BitsPerSample 8 >> ; 0 0 ; 0.5 0.5")
c(f"fn << /FunctionType 0 /Domain [ 0 1 ] /Range [ 0 1 ] /Size [ 4 ] /BitsPerSample 8 >> ; 0 ; 0.5")

section("PostScript calculator functions")
c('fn stream "{ dup 2 mul exch 0.5 mul }" << /FunctionType 4 /Domain [ 0 1 ] /Range [ 0 1 0 1 ] >> ; 0.25 ; 0.75 ; 3 ; -1')
c('fn stream "{ add 2 div dup dup }" << /FunctionType 4 /Domain [ 0 1 0 1 ] /Range [ 0 1 0 1 0 1 ] >> ; 0.25 0.75 ; 1 1 ; 0 3')
c('fn stream "{ 360 mul sin 2 div 0.5 add }" << /FunctionType 4 /Domain [ 0 1 ] /Range [ 0 1 ] >> ; 0 ; 0.1 ; 0.25 ; 0.5 ; 0.9')
c('fn stream "{ pop }" << /FunctionType 4 /Domain [ 0 1 ] /Range [ 0 1 ] >> ; 0.25')
c('fn stream "{ dup dup }" << /FunctionType 4 /Domain [ 0 1 ] /Range [ 0 1 ] >> ; 0.25')
c('fn stream "{ 1 if }" << /FunctionType 4 /Domain [ 0 1 ] /Range [ 0 1 ] >> ; 0.25')
c('fn stream "{ dup }" << /FunctionType 4 /Domain [ 0 1 ] >> ; 0.25')
c('fn stream "dup" << /FunctionType 4 /Domain [ 0 1 ] /Range [ 0 1 ] >> ; 0.25')
c('fn stream "{ dup" << /FunctionType 4 /Domain [ 0 1 ] /Range [ 0 1 ] >> ; 0.25')
c('fn << /FunctionType 4 /Domain [ 0 1 ] /Range [ 0 1 ] >> ; 0.25')

# --------------------------------------------------------------------------
# Colour spaces.

WP = "/WhitePoint [ 0.9505 1 1.089 ]"
WP50 = "/WhitePoint [ 0.9642 1 0.8249 ]"
GRAYS = "rgb 0 ; rgb 0.2 ; rgb 0.5 ; rgb 1 ; rgb 1.5 ; rgb -1"
RGBS = ("rgb 0 0 0 ; rgb 1 1 1 ; rgb 1 0 0 ; rgb 0 1 0 ; rgb 0 0 1 ; "
        "rgb 0.2 0.4 0.6 ; rgb 0.9 0.5 0.1 ; rgb 1.5 -0.5 0.5 ; "
        "rgb 0.01 0.02 0.003")
LINE1 = "line 0 " + hx([0, 1, 64, 128, 200, 255])
LINE3 = "line 0 " + hx([255, 0, 0, 0, 255, 0, 0, 0, 255, 128, 128, 128, 10,
                        60, 200, 250, 1, 99])
LABS = ("rgb 0 0 0 ; rgb 100 0 0 ; rgb 50 0 0 ; rgb 50 50 -50 ; "
        "rgb 50 -100 100 ; rgb 120 0 0 ; rgb -10 0 0 ; rgb 7 0 0 ; "
        "rgb 8.5 3 -3 ; rgb 75 -128 127 ; rgb 30 200 -200")

section("Device colour spaces and names")
c(f"cs /DeviceGray ; {GRAYS} ; {LINE1}")
c(f"cs /DeviceRGB ; {RGBS} ; {LINE3}")
c(f"cs /G ; {GRAYS}")
c(f"cs /RGB ; {RGBS}")
c("cs /DeviceCMYK ; line 1 " + hx([0, 0, 0, 0, 255, 0, 0, 0, 0, 255, 0, 128,
                                   16, 32, 48, 64, 255, 255, 255, 255, 1, 2,
                                   3, 254]))
c("cs /CMYK ; line 1 <10203040>")
c("cs /Pattern")
for name in ("/CalRGB", "/Indexed", "/I", "/Bogus", "/DeviceN", "5", "null",
             "true", '"DeviceRGB', "[ ]", "<< >>"):
    c(f"cs {name}")
c(f"cs [ /DeviceRGB ] ; {RGBS}")
c(f"cs [ [ /DeviceGray ] ] ; {GRAYS}")
c("cs [ [ [ /Bogus ] ] ]")
c("cs [ /DeviceRGB /Extra ]")
c("cs [ /DeviceGray 1 2 ]")
c("cs [ /Bogus 1 ]")
c("cs [ 5 6 ]")
c("cs [ [ /DeviceRGB ] /DeviceRGB ]")

section("CalGray")
c(f"cs [ /CalGray << {WP} >> ] ; {GRAYS} ; {LINE1}")
c(f"cs [ /CalGray << {WP} /Gamma 2.2 /BlackPoint [ 0.01 0.02 0.03 ] >> ] ; {GRAYS} ; {LINE1}")
c(f"cs [ /CalGray << {WP} /Gamma 0 >> ] ; {GRAYS}")
c(f"cs [ /CalGray << {WP} /Gamma -1 >> ] ; {GRAYS}")
c(f"cs [ /CalGray << {WP} /BlackPoint [ -1 0 0 ] >> ] ; {GRAYS}")
c(f"cs [ /CalGray << {WP} /BlackPoint [ 0.1 0.2 ] >> ] ; {GRAYS}")
c("cs [ /CalGray << /WhitePoint [ 0.9505 0.9 1.089 ] >> ]")
c("cs [ /CalGray << /WhitePoint [ 0 1 1.089 ] >> ]")
c("cs [ /CalGray << /WhitePoint [ 0.9505 1 -1 ] >> ]")
c("cs [ /CalGray << /WhitePoint [ 0.9505 1 ] >> ]")
c("cs [ /CalGray << >> ]")
c("cs [ /CalGray 5 ]")
c("cs [ /CalGray ]")

section("CalRGB")
M = "/Matrix [ 0.4124 0.2126 0.0193 0.3576 0.7152 0.1192 0.1805 0.0722 0.9505 ]"
c(f"cs [ /CalRGB << {WP} >> ] ; {RGBS} ; {LINE3}")
c(f"cs [ /CalRGB << {WP} /Gamma [ 2.2 2.2 2.2 ] {M} >> ] ; {RGBS} ; {LINE3}")
c(f"cs [ /CalRGB << {WP} /Gamma [ 1.8 2 2.4 ] >> ] ; {RGBS} ; {LINE3}")
c(f"cs [ /CalRGB << {WP} {M} >> ] ; {RGBS} ; {LINE3}")
c(f"cs [ /CalRGB << {WP50} /Gamma [ 2.2 2.2 2.2 ] {M} /BlackPoint [ 0.01 0.01 0.01 ] >> ] ; {RGBS} ; {LINE3}")
c(f"cs [ /CalRGB << {WP} /Gamma [ 1 1 1 ] /Matrix [ 1 0 0 0 1 0 0 0 1 ] >> ] ; {RGBS}")
c(f"cs [ /CalRGB << {WP} /Gamma [ 0.5 3 0 ] /Matrix [ 0.2 0.3 0.5 0.6 0.1 0.3 0.9 0.2 0.1 ] >> ] ; {RGBS}")
c(f"cs [ /CalRGB << /WhitePoint [ 1 1 1 ] /Gamma [ 2.2 2.2 2.2 ] {M} >> ] ; {RGBS}")
c(f"cs [ /CalRGB << /WhitePoint [ 0.3 1 3 ] /Gamma [ 2.2 2.2 2.2 ] {M} >> ] ; {RGBS}")
c(f"cs [ /CalRGB << /WhitePoint [ 1e20 1 1e20 ] >> ] ; rgb 0.5 0.5 0.5 ; rgb 1 1 1")
c(f"cs [ /CalRGB << /WhitePoint [ 1e20 1 1e20 ] /Gamma [ 2.2 2.2 2.2 ] {M} >> ] ; rgb 0.5 0.5 0.5 ; rgb 1 1 1")
c(f"cs [ /CalRGB << {WP} /Gamma [ 2.2 2.2 ] >> ] ; {RGBS}")
c(f"cs [ /CalRGB << {WP} /Matrix [ 1 0 0 0 1 0 ] >> ] ; {RGBS}")
c(f"cs [ /CalRGB << {WP} /Gamma 2.2 /Matrix 5 >> ] ; {RGBS}")
c("cs [ /CalRGB << /WhitePoint [ 0.9505 2 1.089 ] >> ]")
c("cs [ /CalRGB << >> ]")
c("cs [ /CalRGB /Name ]")

section("Lab")
LABLINE = "line 0 " + hx([0, 128, 128, 255, 128, 128, 128, 0, 255, 128, 255,
                          0, 50, 100, 200, 200, 30, 90])
c(f"cs [ /Lab << {WP50} >> ] ; {LABS} ; {LABLINE}")
c(f"cs [ /Lab << {WP} /Range [ -50 50 -20 80 ] >> ] ; {LABS} ; {LABLINE}")
c(f"cs [ /Lab << {WP} /BlackPoint [ 0.1 0.1 0.1 ] /Range [ -128 127 -128 127 ] >> ] ; {LABS} ; {LABLINE}")
c(f"cs [ /Lab << {WP} /Range [ 50 -50 80 -20 ] >> ] ; {LABS}")
c(f"cs [ /Lab << {WP} /Range [ -50 50 ] >> ] ; {LABS}")
c(f"cs [ /Lab << {WP} /Range 5 >> ] ; {LABS}")
c("cs [ /Lab << /WhitePoint [ 0.9505 1.5 1.089 ] >> ]")
c("cs [ /Lab << >> ]")
c("cs [ /Lab ]")

section("ICCBased, with no colour management: the alternate or a device space")
SRGB = bytearray(3144)
SRGB[400:417] = b"sRGB IEC61966-2.1"
SRGB = hx(SRGB)
c(f"cs [ /ICCBased stream <0000> << /N 3 >> ] ; {RGBS} ; {LINE3}")
c(f"cs [ /ICCBased stream <0000> << /N 1 >> ] ; {GRAYS} ; {LINE1}")
c(f"cs [ /ICCBased stream <00> << /N 3 /Alternate /DeviceGray >> ] ; {RGBS} ; {LINE3}")
c(f"cs [ /ICCBased stream <00> << /N 1 /Alternate /DeviceRGB >> ] ; {GRAYS} ; {LINE1}")
c(f"cs [ /ICCBased stream <00> << /N 3 /Alternate /DeviceRGB >> ] ; {RGBS} ; {LINE3}")
c(f"cs [ /ICCBased stream <00> << /N 3 /Alternate [ /CalRGB << {WP} /Gamma [ 2.2 2.2 2.2 ] {M} >> ] >> ] ; {RGBS} ; {LINE3}")
c(f"cs [ /ICCBased stream <00> << /N 1 /Alternate [ /CalGray << {WP} /Gamma 2.2 >> ] >> ] ; {GRAYS} ; {LINE1}")
c(f"cs [ /ICCBased stream <00> << /N 3 /Alternate [ /Lab << {WP} >> ] >> ] ; rgb 50 10 10 ; rgb 0.5 0.1 0.1 ; {LABLINE}")
c(f"cs [ /ICCBased stream <00> << /N 3 /Alternate /Pattern >> ] ; {RGBS}")
c(f"cs [ /ICCBased stream <00> << /N 1 /Alternate /Pattern >> ] ; {GRAYS}")
c(f"cs [ /ICCBased stream <00> << /N 1 /Alternate [ /Indexed /DeviceRGB 1 <ff000000ff00> ] >> ] ; rgb 0 ; rgb 1 ; rgb 0.5")
c(f"cs [ /ICCBased stream <00> << /N 3 /Alternate [ /ICCBased stream <01> << /N 3 >> ] >> ] ; {RGBS}")
c(f"cs [ /ICCBased stream <00> << /N 3 /Alternate /Bogus >> ] ; {RGBS}")
c(f"cs [ /ICCBased stream <00> << /N 3 /Range [ 0 2 -1 1 0 0.5 ] >> ] ; {RGBS}")
c(f"cs [ /ICCBased stream <00> << /N 3 /Range [ 0 2 -1 1 ] >> ] ; {RGBS}")
c(f"cs [ /ICCBased stream <00> << /N 1 /Range [ 5 -5 ] >> ] ; {GRAYS}")
c(f"cs [ /ICCBased stream {SRGB} << /N 3 >> ] ; {RGBS} ; {LINE3}")
c(f"cs [ /ICCBased stream {SRGB} << /N 3 /Alternate /DeviceGray /Range [ 0 2 0 2 0 2 ] >> ] ; {RGBS} ; {LINE3}")
c(f"cs [ /ICCBased stream {SRGB} << /N 3 /Alternate [ /Lab << {WP} >> ] >> ] ; {RGBS} ; {LINE3}")
c(f"cs [ /ICCBased stream {SRGB} << /N 1 >> ] ; {GRAYS} ; {LINE1}")
c("cs [ /ICCBased stream <00> << /N 4 >> ]")
for n in (0, 2, 5, -1):
    c(f"cs [ /ICCBased stream <00> << /N {n} >> ]")
c("cs [ /ICCBased stream <00> << >> ]")
c("cs [ /ICCBased << /N 3 >> ]")
c("cs [ /ICCBased 5 ]")
c("cs [ /ICCBased ]")

section("Indexed")
PAL = hx([255, 0, 0, 0, 255, 0, 0, 0, 255, 128, 128, 128])
IDX = "rgb 0 ; rgb 1 ; rgb 2.9 ; rgb 3 ; rgb 4 ; rgb -1 ; rgb -0.5 ; rgb 255 ; rgb 256 ; rgb 1e10"
c(f"cs [ /Indexed /DeviceRGB 3 {PAL} ] ; {IDX} ; line 0 <0001020304ff>")
c(f"cs [ /I /RGB 3 {PAL} ] ; {IDX}")
c(f"cs [ /Indexed /DeviceRGB 3 stream {PAL} << >> ] ; {IDX}")
c(f"cs [ /Indexed /DeviceGray 300 stream {hx(range(256))} << >> ] ; {IDX} ; line 0 <0080ff>")
c(f"cs [ /Indexed /DeviceGray -5 <80> ] ; {IDX}")
c(f"cs [ /Indexed /DeviceGray 2.9 <204060> ] ; {IDX}")
c(f"cs [ /Indexed [ /Lab << {WP} /Range [ -100 100 -100 100 ] >> ] 3 {PAL} ] ; {IDX} ; line 0 <00010203>")
c(f"cs [ /Indexed [ /Lab << {WP} /Range [ 100 -100 0 50 ] >> ] 3 {PAL} ] ; {IDX}")
c(f"cs [ /Indexed [ /CalRGB << {WP} /Gamma [ 2.2 2.2 2.2 ] {M} >> ] 3 {PAL} ] ; {IDX}")
c(f"cs [ /Indexed [ /ICCBased stream <00> << /N 3 /Range [ 0 2 -1 1 0 0.5 ] >> ] 3 {PAL} ] ; {IDX}")
c(f"cs [ /Indexed [ /ICCBased stream {SRGB} << /N 3 >> ] 3 {PAL} ] ; {IDX}")
c(f"cs [ /Indexed /DeviceRGB 3 <ff000000ff> ] ; {IDX}")
c(f"cs [ /Indexed /DeviceRGB 3 <> ] ; {IDX}")
c(f"cs [ /Indexed /DeviceRGB 3 5 ] ; {IDX}")
c(f"cs [ /Indexed /DeviceRGB /Name {PAL} ] ; {IDX}")
c(f"cs [ /Indexed /DeviceRGB 3 {PAL} /Extra ] ; {IDX}")
c(f"cs [ /Indexed [ /DeviceRGB ] 3 {PAL} ] ; {IDX}")
c(f"cs [ /Indexed /DeviceRGB 3 ]")
c(f"cs [ /Indexed [ /Indexed /DeviceRGB 3 {PAL} ] 1 <0001> ]")
c(f"cs [ /Indexed /Pattern 1 <0001> ]")
c(f"cs [ /Indexed [ /Pattern /DeviceRGB ] 1 <0001> ]")
c(f"cs [ /Indexed /Bogus 1 <0001> ]")
c(f"cs [ /Indexed 5 1 <0001> ]")

section("Separation")
T3 = "<< /FunctionType 2 /Domain [ 0 1 ] /C0 [ 1 1 1 ] /C1 [ 0 0.5 1 ] /N 1 >>"
T1 = "<< /FunctionType 2 /Domain [ 0 1 ] /C0 [ 1 ] /C1 [ 0.1 ] /N 2 >>"
TLAB = "<< /FunctionType 2 /Domain [ 0 1 ] /C0 [ 100 0 0 ] /C1 [ 40 60 -70 ] /N 1 >>"
TINTS = "rgb 0 ; rgb 0.25 ; rgb 0.5 ; rgb 1 ; rgb 2 ; rgb -1"
c(f"cs [ /Separation /Spot /DeviceRGB {T3} ] ; {TINTS} ; {LINE1}")
c(f"cs [ /Separation /All /DeviceGray {T1} ] ; {TINTS} ; {LINE1}")
c(f"cs [ /Separation /None /DeviceRGB {T3} ] ; {TINTS} ; {LINE1}")
c(f"cs [ /Separation /Spot [ /Lab << {WP} /Range [ -100 100 -100 100 ] >> ] {TLAB} ] ; {TINTS} ; {LINE1}")
c(f"cs [ /Separation /Spot [ /CalRGB << {WP} /Gamma [ 2.2 2.2 2.2 ] {M} >> ] {T3} ] ; {TINTS} ; {LINE1}")
c(f"cs [ /Separation /Spot [ /ICCBased stream <00> << /N 3 >> ] {T3} ] ; {TINTS}")
c(f"cs [ /Separation /Spot /DeviceRGB {T1} ] ; {TINTS} ; {LINE1}")
c(f"cs [ /Separation /Spot /DeviceGray {T3} ] ; {TINTS} ; {LINE1}")
c(f"cs [ /Separation /Spot /DeviceRGB 5 ] ; {TINTS} ; {LINE1}")
c(f"cs [ /Separation /Spot /DeviceGray 5 ] ; {TINTS} ; {LINE1}")
c(f"cs [ /Separation /Spot [ /Lab << {WP} >> ] 5 ] ; {TINTS}")
c(f"cs [ /Separation /Spot /DeviceRGB << /FunctionType 2 /Domain [ 0 1 0 1 ] /N 1 >> ] ; {TINTS}")
c(f'cs [ /Separation /Spot /DeviceRGB stream "{{ dup dup 0.5 mul }}" << /FunctionType 4 /Domain [ 0 1 ] /Range [ 0 1 0 1 0 1 ] >> ] ; {TINTS} ; {LINE1}')
c(f'cs [ /Separation /Spot /DeviceRGB stream "{{ pop }}" << /FunctionType 4 /Domain [ 0 1 ] /Range [ 0 1 0 1 0 1 ] >> ] ; {TINTS}')
c(f"cs [ /Separation /Spot /DeviceRGB stream {hx([255, 255, 255, 200, 100, 50, 0, 0, 0])} << /FunctionType 0 /Domain [ 0 1 ] /Range [ 0 1 0 1 0 1 ] /Size [ 3 ] /BitsPerSample 8 >> ] ; {TINTS} ; {LINE1}")
c(f"cs [ /Separation /Spot [ /Separation /Other /DeviceRGB {T3} ] {T1} ] ; {TINTS}")
c(f"cs [ /Separation /Spot [ /Indexed /DeviceRGB 3 {PAL} ] << /FunctionType 2 /Domain [ 0 1 ] /C0 [ 0 ] /C1 [ 3 ] /N 1 >> ] ; {TINTS}")
c(f"cs [ /Separation 5 /DeviceRGB {T3} ] ; {TINTS}")
c(f"cs [ /Separation /Spot /Pattern {T3} ]")
c(f"cs [ /Separation /Spot [ /Pattern /DeviceRGB ] {T3} ]")
c(f"cs [ /Separation /Spot /Bogus {T3} ]")
c(f"cs [ /Separation /Spot /DeviceRGB ]")
c(f"cs [ /Separation /Spot ]")

section("DeviceN")
N2 = '<< /FunctionType 4 /Domain [ 0 1 0 1 ] /Range [ 0 1 0 1 0 1 ] >>'
PS23 = f'stream "{{ 2 copy mul 3 1 roll exch }}" {N2}'
PAIRS = "rgb 0 0 ; rgb 1 1 ; rgb 0.2 0.8 ; rgb 0.8 0.2 ; rgb 2 -1"
LINE2 = "line 0 " + hx([0, 0, 255, 255, 51, 204, 204, 51, 128, 7])
c(f"cs [ /DeviceN [ /A /B ] /DeviceRGB {PS23} ] ; {PAIRS} ; {LINE2}")
c(f"cs [ /DeviceN [ /A /B ] /DeviceRGB {PS23} << /Subtype /NChannel >> ] ; {PAIRS}")
c(f"cs [ /DeviceN [ /Only ] /DeviceRGB {T3} ] ; {TINTS} ; {LINE1}")
c(f"cs [ /DeviceN [ /Only ] /DeviceGray {T1} ] ; {TINTS}")
c(f"cs [ /DeviceN [ /A /B ] /DeviceRGB {T3} ] ; {PAIRS}")
c(f"cs [ /DeviceN [ /A /B ] /DeviceGray {PS23} ] ; {PAIRS}")
c(f"cs [ /DeviceN [ /A /B ] [ /Lab << {WP} /Range [ -100 100 -100 100 ] >> ] stream \"{{ 100 mul exch 100 mul 50 exch 3 -1 roll }}\" << /FunctionType 4 /Domain [ 0 1 0 1 ] /Range [ 0 100 -100 100 -100 100 ] >> ] ; {PAIRS} ; {LINE2}")
c(f"cs [ /DeviceN [ /A /B ] [ /CalRGB << {WP} /Gamma [ 2.2 2.2 2.2 ] {M} >> ] {PS23} ] ; {PAIRS}")
c(f"cs [ /DeviceN [ /None /None ] /DeviceRGB {PS23} ] ; {PAIRS}")
c(f"cs [ /DeviceN [ ] /DeviceRGB {T3} ]")
c(f"cs [ /DeviceN [ /A /B ] /DeviceRGB 5 ]")
c(f"cs [ /DeviceN /A /DeviceRGB {T3} ]")
c(f"cs [ /DeviceN [ /A /B ] /Pattern {PS23} ]")
c(f"cs [ /DeviceN [ /A /B ] [ /Pattern /DeviceRGB ] {PS23} ]")
c(f"cs [ /DeviceN [ /A /B ] /Bogus {PS23} ]")
c(f"cs [ /DeviceN [ /A /B ] /DeviceRGB ]")
c(f"cs [ /DeviceN [ /A /B ] [ /Indexed /DeviceRGB 3 {PAL} ] {PS23} ] ; {PAIRS}")
c(f"cs [ /DeviceRGB [ /A /B ] /DeviceRGB {PS23} ] ; {PAIRS}")
c(f"cs [ /DeviceGray [ /Only ] /DeviceGray {T1} ] ; {TINTS}")

section("Pattern")
NINE = " ".join(f"/C{i}" for i in range(9))
SEVENTEEN = " ".join(f"/C{i}" for i in range(17))
SIXTEEN = " ".join(f"/C{i}" for i in range(16))


def many_to_three(n):
    return (f'stream "{{ {"pop " * (n - 3)}}}" << /FunctionType 4 /Domain [ '
            f'{"0 1 " * n}] /Range [ 0 1 0 1 0 1 ] >>')


c("cs [ /Pattern ]")
c("cs [ /Pattern /DeviceRGB ]")
c("cs [ /Pattern /DeviceGray ]")
c(f"cs [ /Pattern [ /CalRGB << {WP} >> ] ]")
c(f"cs [ /Pattern [ /Indexed /DeviceRGB 3 {PAL} ] ]")
c(f"cs [ /Pattern [ /Separation /Spot /DeviceRGB {T3} ] ]")
c(f"cs [ /Pattern [ /DeviceN [ {SIXTEEN} ] /DeviceRGB {many_to_three(16)} ] ]")
c(f"cs [ /Pattern [ /DeviceN [ {SEVENTEEN} ] /DeviceRGB {many_to_three(17)} ] ]")
c("cs [ /Pattern /Pattern ]")
c("cs [ /Pattern [ /Pattern /DeviceRGB ] ]")
c("cs [ /Pattern /Bogus ]")
c("cs [ /Pattern 5 ]")
c("cs [ /Pattern /DeviceRGB /Extra ]")

section("Names of the resources, and the default colour spaces")
CAL = f"[ /CalRGB << {WP} /Gamma [ 2.2 2.2 2.2 ] {M} >> ]"
CALG = f"[ /CalGray << {WP} /Gamma 2.2 >> ]"
c(f"csr /CS0 ; << /ColorSpace << /CS0 {CAL} >> >> ; {RGBS}")
c(f"csr /CS0 ; << /ColorSpace << /CS0 /DeviceGray >> >> ; {GRAYS}")
c(f"csr /CS0 ; << /ColorSpace << /CS0 /CS1 /CS1 /DeviceGray >> >>")
c(f"csr /CS0 ; << /ColorSpace << /CS0 [ /CS1 ] /CS1 /DeviceGray >> >>")
c(f"csr /CS0 ; << /ColorSpace << /CS0 /DeviceRGB /DefaultRGB {CAL} >> >> ; {RGBS}")
c(f"csr /CS1 ; << /ColorSpace << /CS0 {CAL} >> >>")
c(f"csr /CS0 ; << >>")
c(f"csr /CS0 ; << /ColorSpace 5 >>")
c(f"csr /CS0 ; << /ColorSpace [ /CS0 {CAL} ] >>")
c(f"csr /DeviceRGB ; << /ColorSpace << /DefaultRGB {CAL} >> >> ; {RGBS}")
c(f"csr /RGB ; << /ColorSpace << /DefaultRGB {CAL} >> >> ; {RGBS}")
c(f"csr /DeviceGray ; << /ColorSpace << /DefaultGray {CALG} >> >> ; {GRAYS}")
c(f"csr /G ; << /ColorSpace << /DefaultGray {CALG} /DefaultRGB {CAL} >> >> ; {GRAYS}")
c(f"csr /DeviceRGB ; << /ColorSpace << /DefaultRGB /DeviceGray >> >> ; {GRAYS}")
c(f"csr /DeviceRGB ; << /ColorSpace << /DefaultRGB /DefaultGray /DefaultGray {CALG} >> >>")
c(f"csr /DeviceRGB ; << /ColorSpace << /DefaultRGB 5 >> >>")
c(f"csr /DeviceRGB ; << /ColorSpace << /DefaultGray {CALG} >> >> ; {RGBS}")
c(f"csr /DeviceRGB ; << /ColorSpace << /DefaultRGB [ /Indexed /DeviceRGB 3 {PAL} ] >> >> ; rgb 0 ; rgb 1")
c(f"csr /DeviceRGB ; << >> ; {RGBS}")
c(f"csr /Pattern ; << /ColorSpace << /DefaultRGB {CAL} /Pattern /DeviceGray >> >>")
c(f"csr /DeviceRGB ; << /ColorSpace << /DeviceRGB /DeviceGray >> >> ; {RGBS}")
c(f"csr [ /DeviceRGB ] ; << /ColorSpace << /DefaultRGB {CAL} >> >> ; {RGBS}")
c(f"csr [ /CS0 ] ; << /ColorSpace << /CS0 {CAL} >> >> ; {RGBS}")
c(f"csr [ /Indexed /DeviceRGB 3 {PAL} ] ; << /ColorSpace << /DefaultRGB {CALG} >> >> ; rgb 0 ; rgb 1")
c(f"csr [ /Indexed /CS0 3 {PAL} ] ; << /ColorSpace << /CS0 {CAL} >> >>")
c(f"csr [ /Pattern /DeviceRGB ] ; << /ColorSpace << /DefaultRGB {CALG} >> >>")

# --------------------------------------------------------------------------
# Shadings and patterns.

section("Shadings: the type, the colour space and the functions")
F13 = "<< /FunctionType 2 /Domain [ 0 1 ] /C0 [ 0 0 0 ] /C1 [ 1 1 1 ] /N 1 >>"
F11 = "<< /FunctionType 2 /Domain [ 0 1 ] /N 1 >>"
F14 = "<< /FunctionType 2 /Domain [ 0 1 ] /C0 [ 0 0 0 0 ] /C1 [ 1 1 1 1 ] /N 1 >>"
F23 = 'stream "{ add 2 div dup dup }" << /FunctionType 4 /Domain [ 0 1 0 1 ] /Range [ 0 1 0 1 0 1 ] >>'
F21 = 'stream "{ add 2 div }" << /FunctionType 4 /Domain [ 0 1 0 1 ] /Range [ 0 1 ] >>'
for kind in (1, 2, 3, 4, 5, 6, 7, 0, 8, -1):
    for function in (None, F13, F11, f"[ {F11} {F11} {F11} ]", F23,
                     f"[ {F21} {F21} {F21} ]"):
        entry = "" if function is None else f"/Function {function} "
        c(f"sh << /ShadingType {kind} /ColorSpace /DeviceRGB {entry}>>")
        c(f"sh stream <00> << /ShadingType {kind} /ColorSpace /DeviceRGB {entry}>>")
c(f"sh << /ColorSpace /DeviceRGB /Function {F13} >>")
c(f"sh << /ShadingType 2.9 /ColorSpace /DeviceRGB /Function {F13} >>")
c(f"sh << /ShadingType 2 /ColorSpace /DeviceGray /Function {F11} >>")
c(f"sh << /ShadingType 2 /ColorSpace /DeviceGray /Function {F13} >>")
c(f"sh << /ShadingType 2 /ColorSpace /DeviceGray /Function [ {F11} ] >>")
c(f"sh << /ShadingType 2 /ColorSpace /DeviceCMYK /Function {F14} >>")
c(f"sh << /ShadingType 2 /ColorSpace /DeviceCMYK /Function [ {F11} {F11} {F11} {F11} ] >>")
c(f"sh << /ShadingType 2 /ColorSpace /DeviceCMYK /Function [ {F11} {F11} {F11} {F11} {F11} ] >>")
c(f"sh << /ShadingType 2 /ColorSpace /DeviceRGB /Function [ {F11} {F11} {F11} {F11} ] >>")
c(f"sh << /ShadingType 2 /ColorSpace /DeviceRGB /Function [ {F11} {F11} ] >>")
c(f"sh << /ShadingType 2 /ColorSpace /DeviceRGB /Function [ {F11} 5 {F11} ] >>")
c(f"sh << /ShadingType 2 /ColorSpace /DeviceRGB /Function [ {F11} {F13} {F11} ] >>")
c(f"sh << /ShadingType 2 /ColorSpace /DeviceRGB /Function [ ] >>")
c(f"sh << /ShadingType 2 /ColorSpace /DeviceRGB /Function 5 >>")
c(f"sh << /ShadingType 2 /Function {F13} >>")
c(f"sh << /ShadingType 2 /ColorSpace /Pattern /Function {F13} >>")
c(f"sh << /ShadingType 2 /ColorSpace [ /Pattern /DeviceRGB ] /Function {F13} >>")
c(f"sh << /ShadingType 2 /ColorSpace /Bogus /Function {F13} >>")
c(f"sh << /ShadingType 2 /ColorSpace [ /Indexed /DeviceRGB 3 {PAL} ] /Function {F11} >>")
c(f"sh << /ShadingType 2 /ColorSpace {CAL} /Function {F13} >>")
c(f"sh << /ShadingType 2 /ColorSpace [ /Lab << {WP} >> ] /Function {F13} >>")
c(f"sh << /ShadingType 2 /ColorSpace [ /Separation /Spot /DeviceRGB {T3} ] /Function {F11} >>")
c(f"sh << /ShadingType 2 /ColorSpace [ /Separation /Spot /DeviceRGB {T3} ] /Function {F13} >>")
c(f"sh << /ShadingType 2 /ColorSpace [ /ICCBased stream <00> << /N 3 >> ] /Function {F13} >>")
c(f"sh << /ShadingType 2 /ColorSpace [ /ICCBased stream <00> << /N 1 >> ] /Function {F13} >>")
c(f"sh << /ShadingType 3 /ColorSpace [ /DeviceN [ /A /B ] /DeviceRGB {PS23} ] /Function [ {F11} {F11} ] >>")

section("Mesh shadings")
D3 = "/Decode [ 0 100 0 200 0 1 0 1 0 1 ]"


def mesh(kind, data, cs, bpc, bpcomp, bpf, decode, extra=""):
    return (f"sh stream {hx(data)} << /ShadingType {kind} /ColorSpace {cs} "
            f"/BitsPerCoordinate {bpc} /BitsPerComponent {bpcomp} "
            f"/BitsPerFlag {bpf} {decode} {extra}>>")


V8 = [0, 0, 0, 255, 0, 0, 1, 128, 128, 0, 255, 0, 2, 255, 255, 0, 0, 255, 3,
      16, 32, 64, 128, 192, 0, 16]
c(mesh(4, V8, "/DeviceRGB", 8, 8, 8, D3) + " ; v v v v v v e")
c(mesh(4, V8, "/DeviceRGB", 8, 8, 8, D3) + " ; f p c a e f p c a e s 8 e s 1000 e v")
c(mesh(4, V8, "/DeviceRGB", 8, 8, 8, "/Decode [ 100 0 -50 50 1 0 0.2 0.4 -1 2 ]") + " ; v v v v v")
c(mesh(4, V8, "/DeviceGray", 8, 8, 8, "/Decode [ 0 1 0 1 0 1 ]") + " ; v v v v v v v")
c(mesh(4, V8, "/DeviceRGB", 8, 8, 8, "/Decode [ 0 1 0 1 0 1 ]", f"/Function {F13} ") + " ; v v v v v v v")
c(mesh(4, V8, "/DeviceRGB", 8, 8, 8, "/Decode [ 0 1 0 1 5 10 ]", f"/Function [ {F11} {F11} {F11} ] ") + " ; v v v v v v v")
c(mesh(4, V8, f"[ /Indexed /DeviceRGB 3 {PAL} ]", 8, 8, 8, "/Decode [ 0 1 0 1 0 255 ]") + " ; v v v v v v v")
c(mesh(4, V8, f"[ /Indexed /DeviceRGB 3 {PAL} ]", 8, 8, 8, "/Decode [ 0 1 0 1 0 1 ]", f"/Function {F13} ") + " ; v v")
c(mesh(4, V8, f"[ /Lab << {WP} >> ]", 8, 8, 8, "/Decode [ 0 1 0 1 0 100 -100 100 -100 100 ]") + " ; v v v v")
c(mesh(4, V8, CAL, 8, 8, 8, D3) + " ; v v v v")
c(mesh(4, V8, f"[ /Separation /Spot /DeviceRGB {T3} ]", 8, 8, 8, "/Decode [ 0 1 0 1 0 1 ]") + " ; v v v v v v v")
DATA = [(i * 73 + 41) % 256 for i in range(64)]
for bpc in (1, 2, 4, 8, 12, 16, 24, 32):
    c(mesh(4, DATA, "/DeviceRGB", bpc, 8, 8, "/Decode [ -10 10 0 1000 0 1 0 1 0 1 ]") + " ; v v v v v v e")
for bpcomp in (1, 2, 4, 8, 12, 16):
    c(mesh(4, DATA, "/DeviceRGB", 16, bpcomp, 2, "/Decode [ 0 1 0 1 0 1 0 2 -1 1 ]") + " ; v v v v v v e")
for bpf in (2, 4, 8):
    c(mesh(4, DATA, "/DeviceGray", 12, 4, bpf, "/Decode [ 0 1 0 1 0 1 ]") + " ; v v v v v v e")
c(mesh(4, DATA, "/DeviceRGB", 32, 16, 8, "/Decode [ 0 4294967295.0 -1e9 1e9 0 1 0 1 0 1 ]") + " ; v v v v v v")
c(mesh(4, [255] * 40, "/DeviceRGB", 32, 16, 8, "/Decode [ 0 1 0 1 0 1 0 1 0 1 ]") + " ; v v v v")
c(mesh(5, DATA, "/DeviceRGB", 8, 8, 0, D3, "/VerticesPerRow 3 ") + " ; row 3 e row 3 row 3 row 3 row 3 e")
c(mesh(5, DATA, "/DeviceRGB", 16, 4, 8, D3, "/VerticesPerRow 2 ") + " ; row 2 row 0 row -1 row 2 row 100")
c(mesh(5, DATA, "/DeviceGray", 12, 12, 0, "/Decode [ 0 1 0 1 0 1 ]") + " ; row 4 row 4 row 4 row 4")
c(mesh(6, DATA, "/DeviceRGB", 8, 8, 8, D3) + " ; f p p p p p p p p p p p p c c c c a e f p p p p p p p p c c a e f p c")
c(mesh(7, DATA, "/DeviceRGB", 8, 8, 2, D3) + " ; f p p p p p p p p p p p p p p p p c c c c a e f p p p p p p p p p p p p c c a e")
c(mesh(6, DATA, "/DeviceRGB", 12, 4, 4, D3, f"/Function {F13} ") + " ; f p p p p p p p p p p p p c c c c a e f")
c(mesh(4, V8, "/DeviceRGB", 3, 8, 8, D3) + " ; v")
c(mesh(4, V8, "/DeviceRGB", 8, 3, 8, D3) + " ; v")
c(mesh(4, V8, "/DeviceRGB", 8, 8, 3, D3) + " ; v")
c(mesh(4, V8, "/DeviceRGB", 8, 8, 0, D3) + " ; v")
c(mesh(4, V8, "/DeviceRGB", 0, 8, 8, D3) + " ; v")
c(mesh(4, V8, "/DeviceRGB", 8, 0, 8, D3) + " ; v")
c(mesh(4, V8, "/DeviceRGB", 64, 8, 8, D3) + " ; v")
c(mesh(4, V8, "/DeviceRGB", -8, 8, 8, D3) + " ; v")
c(mesh(5, V8, "/DeviceRGB", 8, 8, 3, D3) + " ; row 2")
c(mesh(4, V8, "/DeviceRGB", 8, 8, 8, "/Decode [ 0 1 0 1 0 1 0 1 ]") + " ; v")
c(mesh(4, V8, "/DeviceRGB", 8, 8, 8, "/Decode [ 0 1 0 1 0 1 0 1 0 1 0 1 ]") + " ; v")
c(mesh(4, V8, "/DeviceRGB", 8, 8, 8, "") + " ; v")
c(mesh(4, V8, "/DeviceRGB", 8, 8, 8, "/Decode 5") + " ; v")
c(mesh(4, V8, "/DeviceRGB", 8, 8, 8, "/Decode [ 0 1 0 1 0 1 ]", f"/Function {F11} ") + " ; v")
c(mesh(4, [], "/DeviceRGB", 8, 8, 8, D3) + " ; v e f p c row 2")
c(mesh(4, [1, 2, 3], "/DeviceRGB", 8, 8, 8, D3) + " ; v e")
c(mesh(4, V8, f"[ /DeviceN [ {NINE} ] /DeviceRGB {many_to_three(9)} ]", 8, 8, 8, "/Decode [ 0 1 0 1 " + "0 1 " * 9 + "]") + " ; v")
EIGHT = " ".join(f"/C{i}" for i in range(8))
c(mesh(4, DATA, f"[ /DeviceN [ {EIGHT} ] /DeviceRGB {many_to_three(8)} ]", 8, 4, 8, "/Decode [ 0 1 0 1 " + "0 1 " * 8 + "]") + " ; v v v v")

section("Patterns")
c("pat << /PatternType 1 /PaintType 1 /Matrix [ 1 0 0 1 5 5 ] >>")
c("pat << /PatternType 1 /PaintType 2 /Matrix [ 0.5 0.1 -0.1 0.5 3 4 ] >>")
c('pat stream "0 0 1 1 re f" << /PatternType 1 /PaintType 2 /BBox [ 0 0 1 1 ] /XStep 1 /YStep 1 >>')
c('pat stream "0 0 1 1 re f" << /PatternType 1 /PaintType 1.5 /Matrix [ 1 2 3 ] >>')
c("pat << /PatternType 1 >>")
c(f"pat << /PatternType 2 /Matrix [ 0.5 0 0 0.5 1 2 ] /Shading << /ShadingType 2 /ColorSpace /DeviceRGB /Function {F13} >> >>")
c(f"pat << /PatternType 2 /Shading << /ShadingType 2 /ColorSpace /DeviceRGB /Function {F11} >> >>")
c(f"pat << /PatternType 2 /Matrix [ 1 0 0 -1 0 100 ] /Shading stream {hx(V8)} << /ShadingType 4 /ColorSpace /DeviceRGB /BitsPerCoordinate 8 /BitsPerComponent 8 /BitsPerFlag 8 {D3} >> >> ; v v v v v e")
c(f"pat stream {hx(V8)} << /PatternType 2 /Shading << /ShadingType 2 /ColorSpace /DeviceRGB /Function {F13} >> >>")
c("pat << /PatternType 2 >>")
c("pat << /PatternType 2 /Shading 5 >>")
c("pat << /PatternType 2 /Shading [ 1 2 ] >>")
c("pat << /PatternType 3 >>")
c("pat << /PatternType 0 >>")
c("pat << /PatternType 1.9 /PaintType 1 >>")
c("pat << >>")

# --------------------------------------------------------------------------
# What goes through Adobe's CMYK table.

section("DeviceCMYK through the CMYK table", cmyk)
CMYKS = ("rgb 0 0 0 0 ; rgb 0 0 0 1 ; rgb 1 0 0 0 ; rgb 0 1 0 0 ; rgb 0 0 1 0 ; "
         "rgb 1 1 1 1 ; rgb 0.6 0.5 0.3 0.9 ; rgb 0.15 0.5 0 0.9 ; "
         "rgb 0.15 0.5 1 0 ; rgb 0.15 0.5 1.5 -0.6 ; rgb 0.33 0.66 0.99 0.11")
LINE4 = "line 0 " + hx([0, 0, 0, 0, 0, 0, 0, 255, 255, 0, 0, 0, 0, 255, 0, 0,
                        0, 0, 255, 0, 153, 128, 77, 230, 16, 32, 48, 64, 255,
                        255, 255, 255])
T4 = "<< /FunctionType 2 /Domain [ 0 1 ] /C0 [ 0 0 0 0 ] /C1 [ 0.2 0.9 0.4 0.1 ] /N 1 >>"
cmyk.append(f"cs /DeviceCMYK ; {CMYKS} ; {LINE4}")
cmyk.append(f"cs /CMYK ; {CMYKS}")
cmyk.append(f"cs [ /ICCBased stream <00> << /N 4 >> ] ; {CMYKS} ; {LINE4}")
cmyk.append(f"cs [ /ICCBased stream <00> << /N 3 /Alternate /DeviceCMYK >> ] ; {RGBS}")
cmyk.append(f"cs [ /ICCBased stream <00> << /N 4 /Alternate /DeviceRGB >> ] ; {CMYKS} ; {LINE4}")
cmyk.append(f"cs [ /Separation /Spot /DeviceCMYK {T4} ] ; {TINTS} ; {LINE1}")
cmyk.append(f"cs [ /Separation /Spot /DeviceCMYK 5 ] ; {TINTS}")
cmyk.append(f"cs [ /DeviceN [ /Only ] /DeviceCMYK {T4} ] ; {TINTS}")
cmyk.append(f"cs [ /Indexed /DeviceCMYK 2 {PAL} ] ; rgb 0 ; rgb 1 ; rgb 2 ; rgb 3 ; line 0 <000102>")
cmyk.append(f"csr /DeviceCMYK ; << /ColorSpace << /DefaultCMYK /DeviceRGB >> >> ; {RGBS}")
cmyk.append(f"csr /DeviceGray ; << /ColorSpace << /DefaultGray /DeviceCMYK >> >> ; {CMYKS}")
cmyk.append(mesh(4, DATA, "/DeviceCMYK", 8, 8, 8, "/Decode [ 0 1 0 1 0 1 0 1 0 1 0 1 ]") + " ; v v v v v v v e")

directory = sys.argv[1]
with open(directory + "/cases.txt", "w") as f:
    f.write(HEADER + "\n".join(out) + "\n")
with open(directory + "/cases_cmyk.txt", "w") as f:
    f.write("# Cases whose answers come from Adobe's CMYK table. See cases.txt.\n"
            + "\n".join(cmyk) + "\n")
