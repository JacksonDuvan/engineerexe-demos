# Notes: mini Redis in Rattle

- Compiler: ~/rattle at 3237c149, built with `--unproved`, so nothing here is proved, and plain Rattle checks no index and no overflow at run time.
- Start: Wed Dec 30 15:47:40 UTC 2026. End: see the last line.

## Size
```
  256 src/command.rt
  145 src/connection.rt
   83 src/epoll.rt
   50 src/integer.rt
  122 src/journal.rt
   49 src/log.rt
   63 src/main.rt
  147 src/reply.rt
  233 src/resp.rt
  175 src/server.rt
  430 src/store.rt
   17 build.sh
 1770 total

Tests:
  341 tests/extra.py
   27 tests/garbage.py
  368 total
```

## Compile attempts
6 runs of the compiler (3 dev, 2 optimized, 1 of the Rust-dialect copy), of which 1 failed, the first. The failed one had 7 errors, all the same kind and in `resp.rt`: a private struct (`Line`) without `Drop` or `Copy` went out of scope. Deriving `Copy` for it fixed them all. An earlier command that should have built hung in the upload (macOS `rsync`) and never reached the compiler; it cost about 2 minutes. `tar` over ssh replaced it.

## Test runs, in order
1. `run_tests.py`, first build that compiled: dev 43/43, optimized 43/43.
2. `tests/extra.py`: stopped by an error in the test itself (it ran out of file descriptors).
3. `tests/extra.py`: 141/147. The 6 failures were a mistake in the test's model (a marker for "any TTL" was the same as the real reply `:-3`), not in the server.
4. `tests/extra.py`: 171/171.
5. The same source with `#![dialect(Rust)]` added to every file, where a bad index or an overflow panics: `extra.py` 171/171, `garbage.py` alive after 4,000 damaged inputs, `run_tests.py` 43/43.
6. `garbage.py` on the optimized build: alive.
7. After this file was drafted, the final build again: see the end.

The server's source was not changed after its first successful compile.

`tests/extra.py` has edge cases of replies and errors, malformed RESP, a 63 MiB value, an RPUSH of 4 million values, a slow reader, 1,000 connections and their resets, running out of descriptors, a file cut at every byte, replay after an expiry, the order of write, fdatasync and send (with strace), and random commands compared with a model in Python, with kill -9 and restart. Its expected replies come from the author's knowledge of Redis, not from a real one.

## Speed, informal
One pipelining client in Python, optimized build, no file, other agents on the machine: about 110 ns of server CPU per SET, 80 to 115 per GET, 105 per INCR, 40 per PING. Not a careful benchmark.

## Guesses
- A bulk string that doesn't end in CRLF, or a count line whose CR has no LF, is malformed and closes the connection. Redis doesn't check either.
- The connection gets Redis's `-ERR Protocol error: ...` before it is closed. For a request that doesn't start with `*`, which Redis would read as an inline command, the text is made up. So is "expected CRLF".
- A client that shuts down its sending side still gets the replies that are left.
- `FLUSHALL` with any argument is a syntax error, and an extra argument of EXPIRE or PEXPIREAT is `Unsupported option`, even for real options that the spec leaves out.
- All commands of one turn of the loop see the same time.
- An expired key that is found gets a `DEL` in the file, as in Redis, and replay expires nothing. INCR is logged as INCRBY.
- FLUSHALL on an empty database isn't logged.
- If the file can't be written or synced, the server prints the error and exits, with no replies for that turn. If the file is damaged anywhere but in an incomplete last command, it refuses to start.
- Without room for more descriptors (limit 1,024 here), it stops accepting until a client leaves.

## Language and library
- `TcpListener::bind` has a fixed backlog of 128, so `linux::listen` is called again with 1,024.
- `os::linux`'s calls take raw bytes, so `epoll.rt` encodes `epoll_event` by hand.
- A type with a socket can't derive `Drop` if dropping it does IO in a confined crate, so `Connection` and `Server` have `fn drop(&mut self);` marked `#[unconfined]`. This was copied from the library; whether the unproved build needs it wasn't tested.
- Returning a borrow from one branch and removing the key in the other (`Store::find`) compiles as written.

## Unsafe code
None.

## Other
One cleanup command was `pkill -f "^./mini-redis"`, which was too broad: it could have hit another agent's server if that had been started as `./mini-redis`. The two other agents' work was not checked for this.

## Final build
run_tests.py: optimized 43/43 passed, dev 43/43 passed. extra.py, optimized: 171/171 passed.
End: Wed Dec 30 15:59:57 UTC 2026
