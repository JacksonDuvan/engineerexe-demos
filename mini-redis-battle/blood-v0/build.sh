#!/bin/sh
# Builds ./mini-redis (optimized), or ./mini-redis-dev with DEV=1.
set -eu
cd "$(dirname "$0")"
PATH="$HOME/.blood/bin:$PATH"
if [ "${DEV:-}" = 1 ]; then
    exec blood build mini_redis.main --dev -o mini-redis-dev
fi
exec blood build mini_redis.main -o mini-redis
