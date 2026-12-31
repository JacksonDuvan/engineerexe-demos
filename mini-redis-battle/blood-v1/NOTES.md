# Notes: mini Redis in Blood 0.0.28

- Start: Wed Dec 30 15:47:36 UTC 2026. End: Wed Dec 30 15:58:06 UTC 2026
- Lines (`wc -l`): 1175 in six source files (commands 481, server 263, resp 195, journal 99, database 95, main 42).
  Tests apart: 285 (mini_redis_tests.blood 55, tests/edge.py 195, tests/torn.py 35).
- Result: `run_tests.py` 43/43 with the kit as it is now.

## Failed compile attempts: 4
1. Scratch: `match mut value { .. }`, syntax error. A payload of an enum can't be changed in place.
2. Scratch: a test and a function with the same name, `duplicate_definition`.
3. Scratch: `f(mut m.values_view_mut()[i])`, `invalid_place`. The slice must go in a `let` first.
4. The server's first check, three errors at once: `type_mismatch` (`view Vec<u8>` where `[u8]` was expected; `.view_of()`),
   `view_escapes` (a returned view needed `from { db }` and a `let`), `use_after_move` (`errdefer close(move fd)` and a later
   `into_raw(move fd)`; the `errdefer` was removed).
The second check passed. Later edits compiled at once.

## Test runs, in order
1. run_tests.py: 41/43. Failed: random-1-4 (TTL) and "last command cut short".
2. run_tests.py, a private copy without "after-cut" in `keys`: 42/43. Failed: random-1-4.
3. tests/edge.py: 132/132, with the optimized and the development build.
4. tests/torn.py: 96 of 270 cuts "bad". That was my test: it compared TTLs without a tolerance. Fixed: 0 of 270.
5. blood test: 4/4.
6. Final build: run_tests.py 43/43, edge.py 132/132, torn.py 0 bad of 270.

Both failures of run 1 were in the kit, not in the server. `torn()` read `seen` before it wrote "after-cut" and compared it
with a later state that has it. random-1-4 sets PXAT 4102444800000 and expected the TTL of the moment of recording
(15:46:39 UTC). I reported both and did not touch the kit. It passed in full later, with the server's behaviour unchanged, so
the kit seems to have been changed in between (I did not compare the versions).

Checked with strace: one write per turn, then fdatasync (always), then the replies; everysec syncs about 1 s after the write.
Also checked: one thread, 1,000 clients at once, no idle CPU, descriptors released after abrupt disconnects.
Not tested: a full disk (the server is written to exit without replying), and a real Redis reading the file.

## Guesses and choices
- Bad RESP gets Redis's `-ERR Protocol error: ...` and then the close. A first byte other than `*` does too (inline is out of scope).
- As in Redis, the two bytes after a bulk string are not checked.
- An expired key is deleted when touched, even by a read, and logs a `DEL`. During replay nothing expires. So a replay
  gives the same state at any later time, also in Redis, which doesn't expire keys while loading.
- `FLUSHALL` on an empty database isn't logged. Any option of `EXPIRE`/`PEXPIREAT` gets `Unsupported option`.
- A corrupt file (not just cut short) or a failed write stops the server with a message.
- A client that half-closes still gets its replies. One with more than 1 GiB of unfinished input is closed, like in Redis.

## Language and library problems
- No in-place change of an enum payload: lists are taken out with `std.mem.replace` and put back on each push or pop.
- `std.os.Fd` is linear, so the client table and the journal hold raw `i32` descriptors and wrap them for each call with
  `std.os.from_raw`/`into_raw`. The official server example does the same.
- `Map.remove` needs an owned `Vec<u8>` key, so each deletion copies the key.
- `std.num.parse_i64_bytes` takes `+1` and `01`, which Redis refuses: a check goes before it.
- The default `Map` hash has no seed (its docs say it isn't safe against chosen keys). The spec asks for the default one.
- The std has a getter but no setter for the descriptor limit, so it stays at the shell's 1024: enough for 1,000 clients, not many more.
- `blood lint` has one open advice, on the loop that grows the client table.

## Unsafe code
No `std.Unsafe`, `extern` or `std.os.Libc`. The raw descriptors above are the one place where the compiler doesn't check ownership.

## Mistake
To stop my own server under strace I ran `pkill -f "^./mini-redis"` twice, shortly before 15:57 UTC. It could have stopped a
server of the other two agents started with that same command line. I told both.
