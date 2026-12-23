package main

import (
	"fmt"
	"net/http"
	"strings"
	"unicode"
)

// What gunicorn does with the headers a WSGI app returns, for the one
// route where a caller picks them (/response-headers).

const gunicornTokenChars = "!#$%&'*+-.^_`|~0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"

// gunicornHeaderCheck returns gunicorn's answer when it refuses a header
// (InvalidHeaderName / InvalidHeader become a 400 page), or nil.
func gunicornHeaderCheck(name, value string) *response {
	validName := name != ""
	for _, c := range name {
		if c >= 0x80 || !strings.ContainsRune(gunicornTokenChars, c) {
			validName = false
		}
	}
	if !validName {
		return gunicornErrorResponse(400, "Bad Request", "Invalid HTTP header name: "+pyRepr(pyRepr(name)))
	}
	for _, c := range value {
		if !(c == ' ' || c == '\t' || (c >= 0x21 && c <= 0x7e) || (c >= 0x80 && c <= 0xff)) {
			return gunicornErrorResponse(400, "Bad Request", "Invalid HTTP Header: "+pyRepr(pyRepr(value)))
		}
	}
	return nil
}

// gunicornErrorResponse is gunicorn's util.write_error, sent raw on the
// socket before the connection closes. When the message cannot be encoded
// as latin-1, gunicorn fails to send anything and just closes.
func gunicornErrorResponse(status int, reason, mesg string) *response {
	return &response{status: status, raw: func(w http.ResponseWriter) {
		conn, buf, err := http.NewResponseController(w).Hijack()
		if err != nil {
			return
		}
		defer conn.Close()
		page := fmt.Sprintf("<html>\n  <head>\n    <title>%s</title>\n  </head>\n  <body>\n    <h1><p>%s</p></h1>\n    %s\n  </body>\n</html>\n",
			reason, reason, pyHTMLEscape(mesg))
		for _, c := range page {
			if c > 0xff {
				return
			}
		}
		body := latin1Bytes(page)
		fmt.Fprintf(buf, "HTTP/1.1 %d %s\r\nConnection: close\r\nContent-Type: text/html\r\nContent-Length: %d\r\n\r\n%s",
			status, reason, len(body), body)
		buf.Flush()
	}}
}

// latin1Bytes encodes text whose characters are all below U+0100 as
// latin-1 bytes; other text is returned unchanged.
func latin1Bytes(s string) string {
	b := make([]byte, 0, len(s))
	for _, c := range s {
		if c > 0xff {
			return s
		}
		b = append(b, byte(c))
	}
	return string(b)
}

// pyRepr is Python's repr() of a str.
func pyRepr(s string) string {
	quote := '\''
	if strings.ContainsRune(s, '\'') && !strings.ContainsRune(s, '"') {
		quote = '"'
	}
	var b strings.Builder
	b.WriteRune(quote)
	for _, c := range s {
		switch {
		case c == quote || c == '\\':
			b.WriteRune('\\')
			b.WriteRune(c)
		case c == '\t':
			b.WriteString(`\t`)
		case c == '\n':
			b.WriteString(`\n`)
		case c == '\r':
			b.WriteString(`\r`)
		case !unicode.IsPrint(c):
			switch {
			case c < 0x100:
				fmt.Fprintf(&b, `\x%02x`, c)
			case c < 0x10000:
				fmt.Fprintf(&b, `\u%04x`, c)
			default:
				fmt.Fprintf(&b, `\U%08x`, c)
			}
		default:
			b.WriteRune(c)
		}
	}
	b.WriteRune(quote)
	return b.String()
}

// pyHTMLEscape is Python's html.escape with quote=True.
func pyHTMLEscape(s string) string {
	return strings.NewReplacer("&", "&amp;", "<", "&lt;", ">", "&gt;", "\"", "&quot;", "'", "&#x27;").Replace(s)
}
