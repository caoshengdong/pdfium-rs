#!/bin/sh
# Loads images put together at random with PDFium and with this crate.
#
# usage: compare_random.sh <out-dir of build.sh> <number> <seed>
#
# Prints the cases whose answers differ, up to ten, and the number of answers.
set -eu
OUT="$1"
HERE="$(cd "$(dirname "$0")" && pwd)"
CASES="$OUT/random-$3.txt"
python3 "$HERE/gen_images.py" --random "$2" "$3" > "$CASES"
"$OUT/driver_images" < "$CASES" > "$CASES.cxx" || echo "driver: status $?"
IMAGE_CASES="$CASES" IMAGE_ANSWERS="$CASES.rust" cargo test --offline -q \
  -p pdfium-rs-page --test images other_cases > "$CASES.log" 2>&1 ||
  tail -20 "$CASES.log"
python3 - "$CASES" <<'EOF'
import sys
name = sys.argv[1]
cases, cxx, rust = (open(name + end).read().split("\n")[:-1]
                    for end in ("", ".cxx", ".rust"))
differ = [i for i, (a, b) in enumerate(zip(cxx, rust)) if a != b]
for i in differ[:10]:
    print(f"{cases[i][:3000]}\n  PDFium {cxx[i][:700]}\n  port   {rust[i][:700]}")
print(f"{len(cases)} cases, {len(cxx)} and {len(rust)} answers, {len(differ)} differ,"
      f" {sum(line != 'img 0' for line in cxx)} loaded")
EOF
