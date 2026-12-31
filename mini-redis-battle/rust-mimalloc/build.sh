#!/bin/sh
# Builds ./mini-redis (optimized), or ./mini-redis-dev when DEV=1.
set -e
cd "$(dirname "$0")"
if [ -f "$HOME/.cargo/env" ]; then . "$HOME/.cargo/env"; fi

if [ "${DEV:-0}" = 1 ]; then
    cargo build
    cp --remove-destination target/debug/mini-redis mini-redis-dev
else
    cargo build --release
    cp --remove-destination target/release/mini-redis mini-redis
fi
