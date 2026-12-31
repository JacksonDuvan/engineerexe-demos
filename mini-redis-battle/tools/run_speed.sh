#!/bin/bash
# Runs the speed test once the machine is quiet. Usage: run_speed.sh OUT ROUNDS [extra bench.py options]
cd "$(dirname "$0")" || exit 1
out=$1; rounds=$2; shift 2
for i in $(seq 60); do pgrep -x "mini-redis|mini-redis-dev|redis-server" >/dev/null || break; sleep 1; done
uptime
python3 bench.py --out "$out" --rounds "$rounds" --server redis="$PWD/redis-server.sh" --server rust="$PWD/rust-v0/mini-redis" \
    --server blood="$PWD/blood-v1/mini-redis" --server rattle="$PWD/rattle-v0/mini-redis" "$@"
echo "exit $?" ; touch "$out.end"
