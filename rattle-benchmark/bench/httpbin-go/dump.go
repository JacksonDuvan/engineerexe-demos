package main

import (
	"fmt"
	"sort"
	"strings"
)

// canonicalHeaderName turns x-custom-thing into X-Custom-Thing.
func canonicalHeaderName(name string) string {
	parts := strings.Split(name, "-")
	for i, p := range parts {
		if p != "" {
			parts[i] = strings.ToUpper(p[:1]) + strings.ToLower(p[1:])
		}
	}
	return strings.Join(parts, "-")
}

// dumpSeparateHeaders are written on their own lines, or left out.
var dumpSeparateHeaders = setOf("Host", "Transfer-Encoding", "Trailer")

// dumpRequest returns the request in its HTTP/1.x form: the request line,
// Host, then the other headers sorted by name, and the body. Repeated
// headers are merged, as a WSGI server merges them.
func dumpRequest(ri *reqInfo) *response {
	r := ri.r
	lines := []string{
		fmt.Sprintf("%s %s %s", r.Method, r.RequestURI, r.Proto),
		"Host: " + r.Host,
	}
	chunked := false
	for _, te := range r.TransferEncoding {
		if strings.EqualFold(te, "chunked") {
			chunked = true
		}
	}
	if chunked {
		lines = append(lines, "Transfer-Encoding: chunked")
	}
	var headers []pair
	for k, vals := range r.Header {
		name := canonicalHeaderName(strings.ReplaceAll(k, "_", "-"))
		value := strings.Join(vals, ",")
		if (name == "Content-Type" || name == "Content-Length") && value == "" {
			continue
		}
		if !dumpSeparateHeaders[name] {
			headers = append(headers, pair{name, value})
		}
	}
	sort.SliceStable(headers, func(i, j int) bool { return headers[i].Key < headers[j].Key })
	for _, h := range headers {
		lines = append(lines, h.Key+": "+h.Value)
	}
	head := strings.Join(lines, "\r\n") + "\r\n\r\n"
	body := ri.body
	if chunked {
		var chunk []byte
		if len(body) > 0 {
			chunk = append([]byte(fmt.Sprintf("%x\r\n", len(body))), body...)
			chunk = append(chunk, "\r\n"...)
		}
		body = append(chunk, "0\r\n\r\n"...)
	}
	return newResponse(200, "text/plain; charset=utf-8", append([]byte(head), body...))
}
