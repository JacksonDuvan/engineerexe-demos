#!/bin/sh
# Builds of the same Blood server with the options of `blood guide perf`, measured with tools/bench.py.
# Run on the benchmark machine, inside the source folder of blood-v1. OUT holds the binaries and the profile.
set -e
OUT=$HOME/blood-check
blood build mini_redis.main -o $OUT/b-default
BLOOD_CPU=native blood build mini_redis.main --opt 3 -o $OUT/b-O3native
blood build mini_redis.main --opt 3 --lto thin -o $OUT/b-lto
# Profile: SET, GET and INCR, 16 at once (800,000 each) and one by one (200,000 each).
blood build mini_redis.main --opt 3 --symbols --pgo generate=$OUT/prof -o $OUT/b-pgogen
BIND=127.0.0.1:7400 AOF= LLVM_PROFILE_FILE=$OUT/prof/p-%p.profraw $OUT/b-pgogen & P=$!
sleep 1
for t in set get incr; do
  redis-benchmark -p 7400 -t $t -n 800000 -c 48 -d 64 -r 100000 -P 16 -q
  redis-benchmark -p 7400 -t $t -n 200000 -c 48 -d 64 -r 100000 -q
done
# The server has no clean exit, so a debugger asks it to write the profile.
sudo gdb -batch -p $P -ex "call (int)__llvm_profile_write_file()"; kill $P
/usr/lib/llvm-21/bin/llvm-profdata merge -o $OUT/m.profdata $OUT/prof/p-$P.profraw
blood build mini_redis.main --opt 3 --lto thin --pgo use=$OUT/m.profdata -o $OUT/b-pgo
BLOOD_CPU=native blood build mini_redis.main --opt 3 --lto thin --pgo use=$OUT/m.profdata -o $OUT/b-pgo-native
# Measured: bench.py --rounds 5 --seconds 1 --pipelines 1,16 --tests set,get,incr (append-only file off).
# Rust variant (rust-v3): RUSTFLAGS="-C target-cpu=x86-64-v3" cargo build --release
