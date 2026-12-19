#!/bin/sh
# Build r65py and put it where Python can import it: r65/python/target/py/r65py.so.
# Use it with PYTHONPATH=<that dir>; nothing is installed. The build is --locked: the
# dependencies are exactly those in Cargo.lock.
set -e
cd "$(dirname "$0")"
PYO3_PYTHON="${PYO3_PYTHON:-$(command -v python3)}" cargo build --release --locked
mkdir -p target/py
cp target/release/libr65py.dylib target/py/r65py.so 2>/dev/null || cp target/release/libr65py.so target/py/r65py.so
echo "PYTHONPATH=$(pwd)/target/py"
