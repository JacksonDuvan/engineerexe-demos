package main

import (
	"bytes"
	"context"
	"net"
	"net/http"
	"sync"
)

// net/http keeps request headers in a map, so their order is lost. httpbin's
// /stream echo keeps the order the client sent (a dict built from the WSGI
// environ), so the server records the bytes each connection reads and each
// request recovers the header names from its own request head.

type recordingListener struct{ net.Listener }

func (l recordingListener) Accept() (net.Conn, error) {
	c, err := l.Listener.Accept()
	if err != nil {
		return nil, err
	}
	return &recordingConn{Conn: c}, nil
}

// recordingConn keeps what was read and not yet matched to a request head.
type recordingConn struct {
	net.Conn
	mu  sync.Mutex
	buf []byte
}

func (c *recordingConn) Read(p []byte) (int, error) {
	n, err := c.Conn.Read(p)
	if n > 0 {
		c.mu.Lock()
		c.buf = append(c.buf, p[:n]...)
		c.mu.Unlock()
	}
	return n, err
}

type connKey struct{}

func connContext(ctx context.Context, c net.Conn) context.Context {
	if rc, ok := c.(*recordingConn); ok {
		return context.WithValue(ctx, connKey{}, rc)
	}
	return ctx
}

// rawHeaderOrder finds this request's head in what the connection read and
// returns its header names in order. Requests on one connection are served
// one at a time, so the first matching request line is this request's;
// everything before the end of its head is then dropped.
func rawHeaderOrder(r *http.Request) []string {
	rc, ok := r.Context().Value(connKey{}).(*recordingConn)
	if !ok || r.ProtoMajor != 1 {
		return nil
	}
	rc.mu.Lock()
	defer rc.mu.Unlock()
	line := []byte(r.Method + " " + r.RequestURI + " ")
	start := bytes.Index(rc.buf, line)
	if start < 0 {
		return nil
	}
	var names []string
	pos := start
	first := true
	for {
		nl := bytes.IndexByte(rc.buf[pos:], '\n')
		if nl < 0 {
			return nil
		}
		text := bytes.TrimRight(rc.buf[pos:pos+nl], "\r")
		pos += nl + 1
		if first {
			first = false
			continue
		}
		if len(text) == 0 {
			break
		}
		if name, _, found := bytes.Cut(text, []byte(":")); found {
			names = append(names, string(name))
		}
	}
	rc.buf = append(rc.buf[:0], rc.buf[pos:]...)
	return names
}
