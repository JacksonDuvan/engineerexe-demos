#!/bin/bash
# Second EC2 session: everything the video quotes, with the current stable Rust (1.100.1). Run in tmux on the EC2, after
# rebuilding rust-axum and the rustc build of the Rattle source with 1.100.1 and judging both.
source ~/.profile; source ~/.cargo/env
cd ~/lab; PY=bench/httpbin-py/.venv/bin/python; OUT=assets/data/ec2/r2; mkdir -p $OUT
rm -f ~/measure2-end; date -u
bash tools/proofs.sh | tee $OUT/proofs.jsonl; echo "PROOFS ${PIPESTATUS[0]}"
python3 tools/builds.py --rounds 5 --slow-rounds 3 --out $OUT/builds.json; echo "BUILDS $?"
sleep 60
$PY tools/bench.py --rounds 5 --duration 15 --rate 400 --max-load 8 --out $OUT/bench.json \
  --variants py-original py-tuned go go-gogc rust-axum rust-axum-mi rattle rattle-src-rustc rattle-src-rustc-mi; echo "BENCH $?"
$PY tools/tail.py --rounds 3 --duration 60 --rate 1000 --out $OUT/tail.json \
  --variants go go-gogc rust-axum rattle rattle-src-rustc rattle-src-rustc-mi; echo "TAIL $?"
date -u | tee ~/measure2-end
