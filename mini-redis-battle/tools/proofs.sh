#!/bin/bash
# What does verified Rattle say about our own code? Three small crates with the default tactic and no handwritten proofs:
#   plus     the INCR mistake (a plain +)       checked  the correct INCR addition       integer  integer.rt, exactly as in our server
W=~/proof-lab; mkdir -p $W; cd $W; cp ~/proof-demo/MODULE.bazel ~/proof-demo/.bazelrc ~/proof-demo/.bazelversion .
crate() { mkdir -p $1/src $1/proofs; printf 'load("@rattle//bazel:rules.bzl", "rattle_library")\nrattle_library(name = "%s", deps = ["@rattle//library/std"])\n' $1 > $1/BUILD.bazel
printf 'from RattleGenerated.Prelude use ThisTarget\nmod proofs ⦃this_target : ThisTarget⦄ where\n\npub from Rattle.core.specs.Lemmas.Auto use auto as default_tactic\n' > $1/proofs/Lib.antt; { printf '#![targets("x86_64-linux")]\n\n'; cat; } > $1/src/lib.rt; }
crate plus <<< 'pub fn add(old: i64, amount: i64) -> i64 {
    old + amount
}'
crate checked <<< 'pub fn add(old: i64, amount: i64) -> Option<i64> {
    old.checked_add(amount)
}'
grep -v '^//!' ~/battle-judge/rattle-v0/src/integer.rt | crate integer
for c in ${@:-checked plus integer}; do s=$(date +%s.%N); bazel build --color=no --curses=no --noshow_progress //$c > $c.log 2>&1; code=$?; echo "=== $c: exit $code, $(echo "$(date +%s.%N)-$s" | bc) s"; grep -v "^INFO\|^Loading\|^Analyz" $c.log | head -${LINES_MAX:-60}; done
