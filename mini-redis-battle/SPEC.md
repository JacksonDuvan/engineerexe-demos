# Mini Redis: the spec shared by the three versions

A small in-memory database that speaks the Redis protocol (RESP2) and keeps an append-only file.
Where this spec is silent, do what **Redis 8.0** does, including the exact bytes of replies and errors.

## Commands (19)
PING [msg] · SET key value [NX|XX] [EX s|PX ms|PXAT ms] · GET · DEL key... · EXISTS key... · INCR · INCRBY · EXPIRE key s ·
PEXPIREAT key ms · TTL · PERSIST · LPUSH key v... · RPUSH key v... · LPOP key [count] · RPOP key [count] · LRANGE · LLEN ·
DBSIZE · FLUSHALL

Command names and options ignore case. Other options of these commands (GET, KEEPTTL, EXPIRE's NX/XX/GT/LT, ASYNC...) are out
of scope. Any other command gets Redis's `ERR unknown command ...` error. Keys and values are any bytes. Expired keys may be
removed when they are next touched; DBSIZE may still count them until then.

## Protocol
RESP arrays of bulk strings; inline commands and RESP3 are out of scope. Requests can arrive split at any byte, or many at once
(pipelining). Replies keep the order of the requests. One command can be up to 64 MiB. After malformed RESP, close the connection.

## Design (the same in all three, so that the comparison is about languages)
- ONE thread. A level-triggered epoll loop with non-blocking sockets and TCP_NODELAY. No other threads or processes.
- Per connection: a growable input buffer (read up to 64 KiB per ready event) and a growable output buffer. Run every complete
  command in the buffer, then write. If the socket is full, keep the rest and wait until it is writable.
- Data: ONE hash map, the standard library's usual one with its default hash, from key to value. A value is a byte string or a
  double-ended queue of byte strings, plus an optional expiry time in Unix milliseconds. Integers are stored as strings.
- No tricks aimed at a benchmark: no canned replies per request pattern, no custom allocator, hash map or assembly/SIMD.

## The append-only file
- The file is a sequence of commands as RESP arrays, which a real Redis can replay. Log only commands that changed data.
  Expiry times are written as absolute times (PXAT, PEXPIREAT).
- In each turn of the loop, append the commands of that turn with one write **before** sending any of their replies.
- `FSYNC=always`: also fdatasync before those replies. `FSYNC=everysec`: fdatasync about once a second while there is new data.
  `FSYNC=no`: never.
- At start, replay the file. If its last command is incomplete, drop it, cut the file there and go on. After recovery, clients must
  see the data that they would have seen if the server had never stopped.

## Process
Environment: `BIND` (default 127.0.0.1:7001), `AOF` (path; if unset or empty, no file is kept), `FSYNC` (default everysec).
Print `ready` and a newline to stdout once it accepts connections. It must hold 1,000 connections. It has to survive clients that
disconnect at any moment.
