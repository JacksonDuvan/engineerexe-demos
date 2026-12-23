#!/bin/sh
# Builds httpbin-rattle: optimized (O3), without proofs. DEV=1 leaves out -O3.
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
OPT=-O3
[ -n "$DEV" ] && OPT=
cd "${RATTLE:-$HOME/rattle/rattle}"
L=$(for c in core os access heap global alloc std; do echo $c=bazel-bin/library/$c/$c.rti; done)
build/rattle build --unproved $OPT --crate-name httpbin --output "${OUT:-$HERE/httpbin-rattle}" \
    --library-crates core,os,access,heap,global,alloc,std $L httpbin="$HERE/src/main.rt",core,std
