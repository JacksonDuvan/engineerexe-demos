#!/bin/bash
port=${BIND##*:}
if [ -z "$AOF" ]; then exec redis-server --port $port --save "" --dir /tmp; fi
d=$(dirname $AOF)
exec redis-server --port $port --save "" --appendonly yes --dir $d --appendfilename $(basename $AOF) --appendfsync $FSYNC --aof-use-rdb-preamble no
