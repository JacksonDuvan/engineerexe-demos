# Notes: mini Redis in Rust

- Start: Wed Dec 30 15:47:38 UTC 2026. End: Wed Dec 30 15:57:22 UTC 2026
- Status: the visible tests pass in full, 43/43, with the kit as corrected at 15:55:42 UTC. With the original kit it was
  41/43 (see below). Everything in the spec is implemented; nothing is known to be missing.

## Lines (wc -l)
1311 of code: aof, command, db, epoll, main, resp and server in src/. Tests apart: src/tests.rs 213, tests/edge.py 172.

## Failed compilations
- Of the project: 0. The first build gave one lint warning (mismatched_lifetime_syntaxes), fixed.
- Of a throwaway probe file, before writing the project: 2. One missing lifetime (E0106, my slip), then E0499, which was
  the question: the borrow checker rejects "look up, return it if alive, otherwise remove it" in one function.

## Test runs
1. run_tests, release: 41/43. dev: 40/42, not valid: edge.py had crashed and left a server on the port.
   edge.py, release: crashed in its own 1,500 connections test because the Python client ran out of descriptors.
2. The same again, with the same results (my fix to edge.py had not been copied, see "Mistakes").
3. run_tests: release 41/43, dev 41/43. edge.py: all pass on both. 11 unit tests pass (also in the runs before).
4. After a clean rebuild with the same sources, and with the corrected kit: release 43/43.
5. Once more: release 43/43, dev 43/43, edge.py and the 11 unit tests all pass.

The two failures, the same in every valid run up to 3. I reported them to the team lead as faults of the tests, and the kit
was corrected (not by me) while I was finishing. The server was not changed between runs 3 and 4:
- `random-1-4`: expects TTL 2303799201 for a key with the absolute expiry 4102444800000. That is only right within a second
  of 15:46:39 UTC on Dec 30 2026, when it was recorded.
- `persistence: last command cut short`: `after-cut` is in `keys`, and torn() takes `seen` before it writes `after-cut` but
  compares it with a dump taken after. They always differ. With the keys a, l, b the same check passes, also with the file
  cut at every one of its bytes.
I did not change the kit, and the server has nothing special for these cases.

Also checked by hand with strace: one write per turn before the replies; fdatasync before them with `always`, about once a
second with `everysec` and only if there is new data, never with `no`.

## Guesses
- Error texts and argument check order come from my knowledge of the Redis source, where the visible tests do not show them.
- Malformed RESP gets Redis's `-ERR Protocol error: ...` and then the connection closes. Data not followed by CRLF counts as
  malformed (Redis does not check it), and so do inline commands, which are out of scope.
- Options out of scope: SET and FLUSHALL answer a syntax error; EXPIRE and PEXPIREAT answer `Unsupported option`.
- A key found expired is removed and logged as DEL. Nothing expires during the replay, so its result does not depend on when
  it happens.
- If the file cannot be written or synced, the server exits instead of sending replies that it cannot honour. A file that
  is corrupt, not just cut short, stops the start with an error.
- A client that closes only its sending side still gets its replies.

## Language and library
- Because of E0499, `Db::find` looks a live key up twice (hashes it twice).
- The standard library has no epoll, no way to choose the listen backlog and none to raise the open files limit: libc.
- rustfmt and clippy are not installed on the machine, so neither was run.

## Unsafe
Only in src/epoll.rs: 5 blocks around epoll_create1, epoll_ctl, epoll_wait, listen, getrlimit/setrlimit.

## Mistakes
- The local temporary folder was shared with the other agents. The Blood agent replaced my `sync.sh` with its own and I ran it
  twice, which copied its local sources to ~/battle/blood/ again.
- I ran `pkill -f "^./mini-redis( |$)"` once, which could have matched a server of another agent. Unknown if it did.
