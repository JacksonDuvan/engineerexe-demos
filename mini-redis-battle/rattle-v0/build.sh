#!/bin/sh
# Builds ./mini-redis (optimized), or ./mini-redis-dev with DEV=1.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
source=${SOURCE:-$here/src/main.rt}
if [ "${DEV:-0}" = 1 ]; then
    optimize='' output=${OUTPUT:-$here/mini-redis-dev}
else
    optimize=-O3 output=${OUTPUT:-$here/mini-redis}
fi

cd "${RATTLE:-$HOME/rattle/rattle}"
libraries=$(for c in core os access heap global alloc std; do echo "$c=bazel-bin/library/$c/$c.rti"; done)
# $optimize and $libraries are lists of words, so they are not quoted.
exec build/rattle build --unproved $optimize --crate-name mini_redis --output "$output" \
    --library-crates core,os,access,heap,global,alloc,std $libraries \
    "mini_redis=$source,core,std"
