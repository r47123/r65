#!/bin/sh
# Fetch test data that is not kept in this repo, each at a pinned revision, and check
# its SHA-256 before use. Everything lands in testdata/ (git-ignored).
#
#   tools/fetch-testdata.sh          both
#   tools/fetch-testdata.sh klaus    Klaus Dormann's 6502 functional test (GPL-3.0)
#   tools/fetch-testdata.sh lorenz   Wolfgang Lorenz's C64 emulator test suite (public
#                                    domain; VICE's maintained copy, 262 programs);
#                                    needs VICE's c1541 to unpack the disk images
#
# Without the data the tests that need it pass with a "SKIPPED: ..." line in the
# `cargo test` output; R65_REQUIRE_KLAUS=1 / R65_REQUIRE_LORENZ=1 make them fail instead.
set -eu
cd "$(dirname "$0")/.."
what=${1:-all}
case "$what" in
  all|klaus|lorenz) ;;
  *) sed -n '2,/^set -eu/p' "$0" | sed '$d' >&2; exit 2 ;;
esac
mkdir -p testdata
# a download, check or unpacking that fails leaves nothing half done behind
trap 'rm -rf testdata/6502_functional_test.bin.part testdata/lorenz.part' EXIT

if [ "$what" = all ] || [ "$what" = klaus ]; then
  COMMIT=7954e2dbb49c469ea286070bf46cdd71aeb29e4b
  SHA=fa12bfc761e6f9057e4cc01a665a7b800ff01ae91f598af1e39a1201d01953fd
  curl -fsSL -o testdata/6502_functional_test.bin.part \
    "https://raw.githubusercontent.com/Klaus2m5/6502_65C02_functional_tests/$COMMIT/bin_files/6502_functional_test.bin"
  echo "$SHA  testdata/6502_functional_test.bin.part" | shasum -a 256 -c -
  mv testdata/6502_functional_test.bin.part testdata/6502_functional_test.bin
fi

if [ "$what" = all ] || [ "$what" = lorenz ]; then
  # two disk images: nine programs come in a version for the CIA of the C64C (8521, "new")
  # and one for the older 6526 ("old")
  REV=46550
  command -v c1541 >/dev/null || { echo "c1541 (VICE) is needed to unpack the disk images" >&2; exit 1; }
  rm -rf testdata/lorenz.part
  for pair in "new Lorenznew.d81 0827dc6909b5f781892933bfb059f631993007caf4ee05a78d4b3b81cd9000bd" \
              "old Lorenz.d81 4e6085bf8990914e8cc7dddbde612cac1e0c00d56b4837ffd3b93819dc5b76e0"; do
    set -- $pair
    mkdir -p "testdata/lorenz.part/$1"
    curl -fsSL -A curl -o "testdata/lorenz.part/$2" \
      "https://sourceforge.net/p/vice-emu/code/$REV/tree/testprogs/general/Lorenz-2.15/$2?format=raw"
    echo "$3  testdata/lorenz.part/$2" | shasum -a 256 -c -
    (cd "testdata/lorenz.part/$1" && c1541 -attach "../$2" -extract >/dev/null 2>&1)
    n=$(ls "testdata/lorenz.part/$1" | wc -l | tr -d ' ')
    [ "$n" = 262 ] || { echo "expected 262 programs on $2, found $n" >&2; exit 1; }
  done
  rm -rf testdata/lorenz
  mv testdata/lorenz.part testdata/lorenz
  echo "testdata/lorenz/new, testdata/lorenz/old: 262 programs each"
fi
